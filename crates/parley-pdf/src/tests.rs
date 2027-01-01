use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use lopdf::{Document, Object};
use parley_core::domain::{AttachmentKind, Message, MessagePart, MessageStatus, Role};
use parley_core::export::{Paper, Scope, SessionExport, pdf_document, samples};
use parley_core::samples::png;

use super::*;

/// Never those of the system.
fn fonts() -> Fonts {
    let cjk = include_bytes!("../tests/fonts/NotoSansSC-subset.ttf");
    Fonts::embedded().with_file(cjk.to_vec())
}

/// With a thought.
fn message(role: Role, text: &str) -> Message {
    let mut message = samples::message(role, text);
    let thinking = MessagePart::Thinking {
        text: "Secretthought".into(),
        signature: None,
        redacted: false,
    };
    message.parts.insert(0, thinking);
    message
}

fn image(name: &str) -> Attachment {
    samples::attachment(name, name, AttachmentKind::Image)
}

fn export(title: &str, messages: Vec<Message>, files: Vec<Attachment>) -> SessionExport {
    let mut export = samples::export(messages, files);
    export.session.title = Some(title.into());
    export
}

/// A chat with one reply.
fn reply(text: &str) -> PdfDocument {
    let export = export("Title", vec![message(Role::Assistant, text)], vec![]);
    pdf_document(&export, Scope::Session, Paper::A4)
}

fn render_with(document: PdfDocument, image: Option<Vec<u8>>) -> (Pdf, Document) {
    let read = move |_: &Attachment| image.clone();
    let pdf = render(document, read, fonts(), &AtomicBool::new(false), |_| {}).unwrap();
    let read = Document::load_mem(&pdf.bytes).unwrap();
    (pdf, read)
}

fn render_reply(text: &str) -> (Pdf, Document) {
    render_with(reply(text), None)
}

/// All text without any whitespace: where lines break does not matter.
fn text(document: &Document) -> String {
    let pages: Vec<u32> = document.get_pages().into_keys().collect();
    squeeze(&document.extract_text(&pages).unwrap())
}

fn squeeze(text: &str) -> String {
    let is_kept = |c: &char| !c.is_whitespace() && *c != '\u{200B}';
    text.chars().filter(is_kept).collect()
}

fn count_images(document: &Document) -> usize {
    let is_image = |object: &&Object| {
        let kind = object
            .as_stream()
            .and_then(|image| image.dict.get(b"Subtype"));
        kind.is_ok_and(|kind| kind.as_name().is_ok_and(|name| name == b"Image"))
    };
    document.objects.values().filter(is_image).count()
}

#[test]
fn everything_is_in_the_pdf() {
    let mut question = message(Role::User, "What is\n  *this*?");
    let mut report = image("report.pdf");
    report.kind = AttachmentKind::Pdf;
    report.media_type = "application/pdf".into();
    let files = vec![image("shot.png"), report];
    question.attachments = files.iter().map(|file| file.id).collect();
    let answer = "\
# Heading\n\n**bold** *emph* ~~gone~~ `code` [docs](https://a.example/docs)\n\n\
- one\n- two\n  1. three\n\n> quote\n\n```rust\nfn main() {}\n```\n\n\
|left|right|\n|-|-:|\n|cell1|cell2|\n\n---\n\n速度是距离除以时间";
    let mut stopped = message(Role::Assistant, "Half");
    stopped.status = MessageStatus::Stopped;
    let messages = vec![question, message(Role::Assistant, answer), stopped];
    let export = export("Parser ideas", messages, files);
    let document = pdf_document(&export, Scope::Session, Paper::UsLetter);
    let (pdf, read) = render_with(document, Some(png(40, 30)));

    let text = text(&read);
    for part in [
        "Parser ideas",
        "Exported from Parley on 2026-12-01 11:02",
        "You · 2026-12-01 10:02",
        "Assistant · llama3.2 · 2026-12-01 10:02",
        "What is*this*?",
        "shot.png",
        "Attachment: report.pdf (1.2 kB)",
        "Heading",
        "bold emph gone code docs",
        "one",
        "1. three",
        "quote",
        "fn main() {}",
        "left right",
        "cell1 cell2",
        "速度是距离除以时间",
        "Half",
        "Stopped",
        "1 / 1",
    ] {
        assert!(text.contains(&squeeze(part)), "{part} in {text}");
    }
    assert!(!text.contains("Secretthought"));
    assert!(!pdf.has_missing_characters);
    assert_eq!(count_images(&read), 1);
    assert!(format!("{:?}", read.objects).contains("https://a.example/docs"));

    let info = read.trailer.get(b"Info").and_then(Object::as_reference);
    let info = read.get_dictionary(info.unwrap()).unwrap();
    let entry = |name: &[u8]| lopdf::decode_text_string(info.get(name).unwrap()).unwrap();
    assert_eq!(entry(b"Title"), "Parser ideas");
    assert_eq!(entry(b"Creator"), "Parley");
    assert!(entry(b"CreationDate").starts_with("D:20261201100200"));
}

#[test]
fn a_reply_comes_with_its_prompt() {
    let messages = vec![
        message(Role::User, "Before"),
        message(Role::User, "Prompt"),
        message(Role::Assistant, "Answer"),
        message(Role::User, "After"),
    ];
    let scope = Scope::Reply(messages[2].id);
    let export = export("Title", messages, vec![]);
    let (_, read) = render_with(pdf_document(&export, scope, Paper::A4), None);
    let text = text(&read);
    assert!(text.contains("Prompt") && text.contains("Answer"), "{text}");
    assert!(
        !text.contains("Before") && !text.contains("After"),
        "{text}"
    );
}

#[test]
fn long_chats_have_pages() {
    let (_, read) = render_reply(&"A paragraph of text.\n\n".repeat(200));
    let pages = read.get_pages().len();
    assert!(pages > 2);
    let text = text(&read);
    assert!(text.contains(&format!("1/{pages}")) && text.contains(&format!("{pages}/{pages}")));
}

#[test]
fn formulas_are_typeset() {
    let (_, read) = render_reply("$$\\frac{a}{b} + \\sqrt{x^2}$$ and $\\alpha$");
    let text = text(&read);
    assert!(
        !text.contains("frac") && !text.contains("sqrt") && !text.contains('$'),
        "{text}"
    );
    assert!(text.contains('𝑎') && text.contains('𝛼'), "{text}");
}

#[test]
fn bad_formulas_are_shown_as_source() {
    for source in [
        "$\\nosuch{x}$",
        "$$\\iftypst #read(\"/etc/passwd\") \\fi$$",
        "$\\textwidth$",
    ] {
        let (_, read) = render_reply(&format!("Before {source} after"));
        let text = text(&read);
        let expected = squeeze(&format!("Before {source} after"));
        assert!(text.contains(&expected), "{expected} in {text}");
    }
}

#[test]
fn wide_and_deep_content_is_typeset() {
    let deep_list = (0..40).fold(String::new(), |list, level| {
        format!("{list}{}- {level}\n", "  ".repeat(level))
    });
    for content in [
        format!("{} a **b *c***", ">".repeat(3000)),
        deep_list,
        format!("`{}`", "x".repeat(5000)),
        format!("$${}$$", "x + ".repeat(200) + "x"),
        format!(
            "|{}\n|{}\n|{}",
            "a|".repeat(40),
            "-|".repeat(40),
            "b|".repeat(40)
        ),
        format!("[a](https://a.example/{})", "x".repeat(9000)),
        "```\n\n```\n\n#\n\n-\n\n>\n\n1000000000. a\n\n999999999. b".into(),
        "**".repeat(3000),
    ] {
        render_reply(&content);
    }
}

#[test]
fn a_formula_that_is_too_deep_does_not_fail_the_export() {
    let mut is_source = Vec::new();
    for depth in (5..60).step_by(3) {
        let (start, end) = ("\\boxed{".repeat(depth), "}".repeat(depth));
        let (_, document) = render_reply(&format!("> - > - $${start}x{end}$$"));
        is_source.push(text(&document).contains("boxed"));
    }
    assert!(is_source.contains(&true) && is_source.contains(&false));
}

#[test]
fn a_high_formula_stays_on_the_page() {
    let rows = r"a &= b \\ ".repeat(200);
    let (_, document) = render_reply(&format!("Before\n\n$${rows}$$\n\nAfter"));
    assert!(document.get_pages().len() <= 3);
    let content = text(&document);
    assert!(content.contains("Before") && content.contains("After"));
}

#[test]
fn formulas_fit_in_their_cells() {
    let row = |formula: &str| {
        let head = "|a|b|c|d|e|f|\n|-|-|-|-|-|-|\n";
        let words = "some words to fill the cell";
        render_reply(&format!(
            "{head}|{words}|{formula}|{words}|{words}|{words}|{words}|"
        ))
        .1
    };
    // Broken at operators.
    let broken = text(&row("$a + b + c + d + e + f + g + h + i + j + k + l$"));
    assert!(!broken.contains('$'), "{broken}");
    // Too wide even so.
    for formula in [
        r"$\text{incompressible, Newtonian fluids}$",
        r"$\sqrt{a + b + c + d + e + f + g + h + i}$",
        r"$\{1, 2, 3, 4, 5, 6, 7, 8, 9, 10\}$",
        "$123456789012345678901234$",
        r"$\begin{array}{rcl} \text{Revenue} & = & \text{Price} \times \text{Quantity} \end{array}$",
        r"$\begin{aligned} x + y + z &= 1000 + 2000 \\ 2x - y &= 5 \end{aligned}$",
    ] {
        let source = text(&row(formula));
        assert!(source.contains('$'), "{source}");
    }
    let long = format!("Primes ${}$ end", "101, ".repeat(60));
    assert!(text(&render_reply(&long).1).contains('$'));
    // Its columns measure a rounding error less than the line.
    let words = r"\text{a rather long text in a column} & ".repeat(3);
    let array =
        format!(r"In $\begin{{array}}{{llll}} {words} \text{{and one more}} \end{{array}}$");
    assert!(text(&render_reply(&array).1).contains('$'));
}

#[test]
fn a_link_in_a_link_is_typeset() {
    render_reply(r"****$$\frac{a}{b}$$[![a](https://b.c/d)](https://e.f)****$5");
}

#[test]
fn empty_elements_are_typeset() {
    let (_, document) = render_reply(
        "| | a |\n|-|-|\n| | b |\n| |\n\n- \n- x\n\n1.\n\n>\n\n[](https://a.example)\n\n#\n\n\
         $$ $$\n\n```\n```\n\n****\n\n![](https://a.example)\n\nlast",
    );
    assert!(text(&document).contains("last"));
}

#[test]
fn text_is_not_code() {
    let nasty = "#read(\"/etc/passwd\") #import \"@preview/x:1.0.0\" #let x = 1 $ [ ] \\ \
                 <label> @ref = heading * _ ` #panic() /* a */ // b";
    for role in [Role::User, Role::Assistant] {
        let mut message = message(role, nasty);
        if role == Role::Assistant {
            // Markdown for the same text. An escaped bracket would start a formula.
            let is_special =
                |c: char| c.is_ascii_punctuation() && !matches!(c, '(' | ')' | '[' | ']');
            let escape = |c: char| {
                if is_special(c) {
                    format!("\\{c}")
                } else {
                    c.into()
                }
            };
            message.parts = vec![MessagePart::text(
                nasty.chars().map(escape).collect::<String>(),
            )];
            message.model = Some(nasty.into());
        }
        let mut file = image(nasty);
        file.kind = AttachmentKind::Text;
        message.attachments = vec![file.id];
        let export = export(nasty, vec![message], vec![file]);
        let document = pdf_document(&export, Scope::Session, Paper::A4);
        let not_cancelled = AtomicBool::new(false);
        let prepared = prepare(document, |_| None, fonts(), &not_cancelled, |_| {}).unwrap();
        let pdf = prepared.typeset().unwrap();
        assert_eq!(prepared.world.refused(), [""; 0]);
        let text = text(&Document::load_mem(&pdf.bytes).unwrap());
        let times = text.matches(&squeeze(nasty)).count();
        // The title, the text and the model.
        assert!(times >= if role == Role::User { 2 } else { 3 }, "{text}");
        assert!(text.contains("#panic()"));
    }
}

#[test]
fn images_that_cannot_be_shown_are_named() {
    let mut question = message(Role::User, "a");
    let file = image("shot.png");
    question.attachments = vec![file.id];
    let export = export("Title", vec![question], vec![file]);
    let mut cut = png(40, 30);
    cut.truncate(50);
    for contents in [None, Some(b"no image".to_vec()), Some(cut)] {
        let document = pdf_document(&export, Scope::Session, Paper::A4);
        let (_, read) = render_with(document, contents);
        assert_eq!(count_images(&read), 0);
        assert!(text(&read).contains("shot.png(1.2kB)"));
    }
}

#[test]
fn missing_characters_are_noticed() {
    let (pdf, _) = render_reply("ก");
    assert!(pdf.has_missing_characters);
}

#[test]
fn progress_and_cancel() {
    let messages = vec![message(Role::Assistant, "a"); 3];
    let document = || {
        let export = export("Title", messages.clone(), vec![]);
        pdf_document(&export, Scope::Session, Paper::A4)
    };
    let seen = Mutex::new(vec![]);
    let cancelled = AtomicBool::new(false);
    let note = |progress| seen.lock().unwrap().push(progress);
    render(document(), |_| None, fonts(), &cancelled, note).unwrap();
    let step = |done| Progress::Messages { done, total: 3 };
    let expected = [step(0), step(1), step(2), Progress::Typesetting];
    assert_eq!(*seen.lock().unwrap(), expected);

    // While messages are prepared, and while Typst runs.
    for stop_at in [step(1), Progress::Typesetting] {
        let cancelled = AtomicBool::new(false);
        let note = |progress| {
            assert!(
                !cancelled.load(Ordering::Relaxed),
                "goes on after {stop_at:?}"
            );
            cancelled.store(progress == stop_at, Ordering::Relaxed);
        };
        let result = render(document(), |_| None, fonts(), &cancelled, note);
        assert_eq!(result, Err(PdfError::Cancelled));
    }
}

#[test]
fn the_same_chat_gives_the_same_pdf() {
    let (first, _) = render_reply("a $x$");
    let (second, _) = render_reply("a $x$");
    assert_eq!(first, second);
}
