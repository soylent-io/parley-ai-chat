//! What a PDF shows, as data for the Typst template in `parley-pdf`.
//!
//! All text stays text: nothing here is Typst code.

use std::fmt::Write as _;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde::Serialize;

use super::{SessionExport, attachment_name, called_tools, ending, is_shown, role_name};
use crate::domain::{Attachment, AttachmentKind, Message, MessageId, Role};
use crate::format;
use crate::markdown::{code_language, is_allowed_link};
use crate::math::{self, Segment};

/// Lists, quotes and formatting inside each other. Typst limits how deep it goes;
/// what is deeper is shown at this level.
const MAX_DEPTH: usize = 10;
/// Longer words get places to break, or they would run off the page.
const MAX_WORD: usize = 60;
/// Longer ones are not clickable. Typst refuses them from 8000 on.
const MAX_URL: usize = 2000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PdfDocument {
    pub title: String,
    /// "2026-12-01 10:02"
    pub exported_at: String,
    /// Seconds since the Unix epoch, for the metadata.
    #[serde(skip)]
    pub timestamp: i64,
    pub paper: Paper,
    pub entries: Vec<Entry>,
    /// [`Block::Image`] has the index.
    #[serde(skip)]
    pub images: Vec<Attachment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Paper {
    A4,
    UsLetter,
}

/// One message.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub role: &'static str,
    pub model: Option<String>,
    pub time: String,
    /// The prompt above a single reply.
    pub is_prompt: bool,
    pub blocks: Vec<Block>,
    /// How it ended, if not normally.
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    /// As typed, with its line breaks.
    Plain {
        lines: Vec<String>,
    },
    Paragraph {
        content: Vec<Inline>,
    },
    Heading {
        level: u8,
        content: Vec<Inline>,
    },
    Quote {
        blocks: Vec<Block>,
    },
    List {
        /// The first number, if it is ordered.
        start: Option<u64>,
        tight: bool,
        items: Vec<Vec<Block>>,
    },
    Code {
        language: Option<String>,
        text: String,
    },
    Table {
        align: Vec<&'static str>,
        header: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Rule,
    Image {
        /// In [`PdfDocument::images`].
        index: usize,
        name: String,
    },
    File {
        name: String,
        /// "1.2 kB"
        size: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Inline {
    Text {
        text: String,
    },
    Strong {
        content: Vec<Inline>,
    },
    Emphasis {
        content: Vec<Inline>,
    },
    Strikethrough {
        content: Vec<Inline>,
    },
    Code {
        text: String,
    },
    Link {
        url: String,
        content: Vec<Inline>,
    },
    Math {
        display: bool,
        /// Without delimiters.
        latex: String,
        /// Checked Typst math; without it the source is shown.
        typst: Option<String>,
    },
    Break,
}

/// What of a chat is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Session,
    /// This reply and the prompt before it.
    Reply(MessageId),
}

/// Letter in regions that use it. `locale` is like "en-US" or `en_US.UTF-8`.
pub fn paper_for_locale(locale: &str) -> Paper {
    let mut tags = locale.split(['-', '_', '.', '@']).skip(1);
    let region = tags.find(|tag| tag.len() == 2 && tag.chars().all(|c| c.is_ascii_alphabetic()));
    match region.map(str::to_ascii_uppercase).as_deref() {
        Some("US" | "CA" | "MX" | "PH") => Paper::UsLetter,
        _ => Paper::A4,
    }
}

pub fn pdf_document(export: &SessionExport, scope: Scope, paper: Paper) -> PdfDocument {
    let mut images = Vec::new();
    let messages = &export.messages;
    let mut entry = |message: &Message, is_prompt| entry(export, message, is_prompt, &mut images);
    let entries = match scope {
        Scope::Session => {
            let messages = messages.iter().filter(|m| is_shown(m));
            messages.map(|m| entry(m, false)).collect()
        }
        Scope::Reply(id) => {
            let reply = messages.iter().position(|m| m.id == id);
            let before = &messages[..reply.unwrap_or(0)];
            let prompt = before.iter().rfind(|m| m.role == Role::User);
            let prompt = prompt.map(|m| entry(m, true));
            let reply = reply.map(|index| entry(&messages[index], false));
            prompt.into_iter().chain(reply).collect()
        }
    };
    PdfDocument {
        title: plain(export.title()),
        exported_at: export.time(export.exported_at),
        timestamp: export.exported_at.div_euclid(1000),
        paper,
        entries,
        images,
    }
}

fn entry(
    export: &SessionExport,
    message: &Message,
    is_prompt: bool,
    images: &mut Vec<Attachment>,
) -> Entry {
    let files = export.attachments_of(message).map(|file| {
        let name = attachment_name(file);
        if file.kind != AttachmentKind::Image {
            return Block::File {
                name,
                size: format::size(file.byte_size),
            };
        }
        let known = images.iter().position(|image| image.sha256 == file.sha256);
        let index = known.unwrap_or_else(|| {
            images.push(file.clone());
            images.len() - 1
        });
        Block::Image { index, name }
    });
    let mut blocks: Vec<_> = files.collect();
    let text = message.text();
    if !text.trim().is_empty() {
        match message.role {
            Role::Assistant => blocks.extend(markdown(&text)),
            // As in the chat.
            Role::User | Role::Tool => blocks.push(Block::Plain {
                lines: text.trim_end().lines().map(plain).collect(),
            }),
        }
    }
    let calls = called_tools(message).map(|name| plain(&format!("Tool call: {name}")));
    let calls: Vec<_> = calls.collect();
    if !calls.is_empty() {
        blocks.push(Block::Plain { lines: calls });
    }
    let model = message.model.clone();
    Entry {
        role: role_name(message.role),
        model: model.filter(|_| message.role == Role::Assistant),
        time: export.time(message.created_at),
        is_prompt,
        blocks,
        note: ending(&message.status),
    }
}

/// An element whose end has not come yet.
struct Open {
    kind: Kind,
    blocks: Vec<Block>,
    inlines: Vec<Inline>,
}

enum Kind {
    Root,
    Quote,
    /// A list, a table or code; what is in it is added to it.
    Block(Block),
    Item,
    Paragraph,
    Heading(u8),
    Cell,
    Strong,
    Emphasis,
    Strikethrough,
    Link(String),
    Image(String),
}

impl Open {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            blocks: Vec::new(),
            inlines: Vec::new(),
        }
    }

    /// Text of a tight list item, or beside blocks.
    fn end_paragraph(&mut self) {
        if !self.inlines.is_empty() {
            let content = std::mem::take(&mut self.inlines);
            self.blocks.push(Block::Paragraph { content });
        }
    }
}

struct Builder {
    /// Never empty; not recursive, so depth costs no stack.
    open: Vec<Open>,
    /// Elements beyond [`MAX_DEPTH`] that are open.
    skipped: usize,
    /// By the number in their placeholder.
    formulas: Vec<Formula>,
}

/// Around the number of a formula that was taken out of the Markdown. Noncharacters:
/// no text has them.
const FORMULA_START: char = '\u{FDD0}';
const FORMULA_END: char = '\u{FDD1}';

fn markdown(text: &str) -> Vec<Block> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let text = text.replace([FORMULA_START, FORMULA_END], "");
    let (text, formulas) = without_formulas(&text, options);
    let mut builder = Builder {
        open: vec![Open::new(Kind::Root)],
        skipped: 0,
        formulas,
    };
    for event in Parser::new_ext(&text, options) {
        builder.add(event);
    }
    let mut root = builder.open.swap_remove(0);
    root.end_paragraph();
    root.blocks
}

struct Formula {
    latex: String,
    is_display: bool,
    /// With delimiters.
    raw: String,
}

/// The Markdown with a placeholder for each formula.
fn without_formulas(text: &str, options: Options) -> (String, Vec<Formula>) {
    let mut markdown = String::with_capacity(text.len());
    let mut formulas = Vec::new();
    if !math::may_have_formulas(text) {
        return (text.to_owned(), formulas);
    }
    for segment in math::scan(text, true, options).segments {
        match segment {
            Segment::Text(range) => markdown.push_str(&text[range]),
            Segment::Unclosed(formula) => markdown.push_str(&text[formula.range]),
            Segment::Formula(formula) => {
                let index = formulas.len();
                let _ = write!(markdown, "{FORMULA_START}{index}{FORMULA_END}");
                formulas.push(Formula {
                    latex: formula.source.into_owned(),
                    is_display: formula.is_display,
                    raw: text[formula.range].to_owned(),
                });
            }
        }
    }
    (markdown, formulas)
}

/// Text before a placeholder, its number and the rest.
fn split_formula(text: &str) -> Option<(&str, usize, &str)> {
    let (before, rest) = text.split_once(FORMULA_START)?;
    let (index, after) = rest.split_once(FORMULA_END)?;
    Some((before, index.parse().ok()?, after))
}

/// These can be inside each other without limit.
fn nests(tag: TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::BlockQuote(_)
            | TagEnd::List(_)
            | TagEnd::Item
            | TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image
    )
}

impl Builder {
    fn top(&mut self) -> &mut Open {
        self.open.last_mut().expect("the root stays open")
    }

    fn inline(&mut self, inline: Inline) {
        self.top().inlines.push(inline);
    }

    fn block(&mut self, block: Block) {
        let top = self.top();
        top.end_paragraph();
        top.blocks.push(block);
    }

    fn add(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) | Event::Html(text) => {
                let restored = self.restored(&text);
                if let Kind::Block(Block::Code { text: code, .. }) = &mut self.top().kind {
                    code.push_str(&restored);
                } else {
                    self.text(&text);
                }
            }
            Event::Code(text) => self.inline(Inline::Code {
                text: breakable(&self.restored(&text)),
            }),
            // Models use it in table cells.
            Event::InlineHtml(html)
                if matches!(&*html.to_ascii_lowercase(), "<br>" | "<br/>" | "<br />") =>
            {
                self.inline(Inline::Break);
            }
            Event::InlineHtml(html) => self.inline(Inline::Code {
                text: breakable(&self.restored(&html)),
            }),
            Event::FootnoteReference(label) => self.text(&format!("[{label}]")),
            Event::SoftBreak => self.text(" "),
            Event::HardBreak => self.inline(Inline::Break),
            Event::Rule => self.block(Block::Rule),
            // Not enabled.
            Event::InlineMath(text) | Event::DisplayMath(text) => self.text(&text),
            Event::TaskListMarker(done) => self.text(if done { "☑ " } else { "☐ " }),
        }
    }

    fn text(&mut self, text: &str) {
        let mut text = text;
        while let Some((before, index, after)) = split_formula(text) {
            if !before.is_empty() {
                self.inline(Inline::Text {
                    text: plain(before),
                });
            }
            if let Some(formula) = self.formulas.get(index) {
                let (display, latex) = (formula.is_display, formula.latex.clone());
                self.inline(Inline::Math {
                    display,
                    latex,
                    typst: None,
                });
            }
            text = after;
        }
        if !text.is_empty() {
            self.inline(Inline::Text { text: plain(text) });
        }
    }

    /// Where no formula can be, as in code: without one, other characters may have
    /// become part of it.
    fn restored(&self, text: &str) -> String {
        let (mut text, mut restored) = (text, String::with_capacity(text.len()));
        while let Some((before, index, after)) = split_formula(text) {
            restored.push_str(before);
            restored.push_str(self.formulas.get(index).map_or("", |formula| &formula.raw));
            text = after;
        }
        restored + text
    }

    fn start(&mut self, tag: Tag<'_>) {
        // A list with its items: what is between them is not shown.
        let is_too_deep = match tag {
            Tag::List(_) => self.open.len() >= MAX_DEPTH,
            Tag::Item => false,
            _ => self.open.len() > MAX_DEPTH,
        };
        if nests(tag.to_end()) && (self.skipped > 0 || is_too_deep) {
            self.skipped += 1;
            // Or the text of all items would run together.
            if matches!(tag, Tag::List(_) | Tag::Item | Tag::BlockQuote(_)) {
                self.top().end_paragraph();
            }
            return;
        }
        let kind = match tag {
            Tag::BlockQuote(_) => Kind::Quote,
            Tag::List(start) => Kind::Block(Block::List {
                start,
                tight: true,
                items: Vec::new(),
            }),
            Tag::Item => Kind::Item,
            Tag::Heading { level, .. } => Kind::Heading(level as u8),
            Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
                let language = code_language(&info);
                code((!language.is_empty()).then_some(language))
            }
            Tag::CodeBlock(CodeBlockKind::Indented) => code(None),
            Tag::HtmlBlock => code(Some("html")),
            Tag::Table(align) => {
                let name = |align| match align {
                    Alignment::None | Alignment::Left => "left",
                    Alignment::Center => "center",
                    Alignment::Right => "right",
                };
                Kind::Block(Block::Table {
                    align: align.into_iter().map(name).collect(),
                    header: Vec::new(),
                    rows: Vec::new(),
                })
            }
            Tag::TableHead => return,
            Tag::TableRow => {
                if let Kind::Block(Block::Table { rows, .. }) = &mut self.top().kind {
                    rows.push(Vec::new());
                }
                return;
            }
            Tag::TableCell => Kind::Cell,
            Tag::Emphasis => Kind::Emphasis,
            Tag::Strong => Kind::Strong,
            Tag::Strikethrough => Kind::Strikethrough,
            Tag::Link { dest_url, .. } => Kind::Link(self.restored(&dest_url)),
            Tag::Image { dest_url, .. } => Kind::Image(self.restored(&dest_url)),
            // The others are not enabled.
            _ => Kind::Paragraph,
        };
        if let Kind::Paragraph = kind
            && let [.., list, item] = &mut self.open[..]
            && let (Kind::Block(Block::List { tight, .. }), Kind::Item) =
                (&mut list.kind, &item.kind)
        {
            *tight = false;
        }
        self.open.push(Open::new(kind));
    }

    fn end(&mut self, tag: TagEnd) {
        if nests(tag) && self.skipped > 0 {
            self.skipped -= 1;
            if matches!(tag, TagEnd::Item | TagEnd::BlockQuote(_)) {
                self.top().end_paragraph();
            }
            return;
        }
        if matches!(tag, TagEnd::TableHead | TagEnd::TableRow) {
            return;
        }
        let Some(mut ended) = self.open.pop_if(|open| !matches!(open.kind, Kind::Root)) else {
            return;
        };
        let content = match ended.kind {
            Kind::Quote | Kind::Item => {
                ended.end_paragraph();
                Vec::new()
            }
            _ => std::mem::take(&mut ended.inlines),
        };
        let blocks = ended.blocks;
        match ended.kind {
            Kind::Root => {}
            Kind::Quote => self.block(Block::Quote { blocks }),
            Kind::Block(mut block) => {
                if let Block::Code { text, .. } = &mut block {
                    *text = breakable(text.strip_suffix('\n').unwrap_or(text));
                }
                self.block(block);
            }
            Kind::Item => {
                if let Kind::Block(Block::List { items, .. }) = &mut self.top().kind {
                    items.push(blocks);
                }
            }
            Kind::Paragraph => self.block(Block::Paragraph { content }),
            Kind::Heading(level) => self.block(Block::Heading { level, content }),
            Kind::Cell => {
                if let Kind::Block(Block::Table {
                    align,
                    header,
                    rows,
                }) = &mut self.top().kind
                {
                    let mut content = content;
                    fit_in_cell(&mut content, (70 / align.len().max(1)).max(6) - 2);
                    rows.last_mut().unwrap_or(header).push(content);
                }
            }
            Kind::Strong => self.inline(Inline::Strong { content }),
            Kind::Emphasis => self.inline(Inline::Emphasis { content }),
            Kind::Strikethrough => self.inline(Inline::Strikethrough { content }),
            Kind::Link(url) => self.link(url, content),
            // Not loaded: the PDF is made without network.
            Kind::Image(url) => {
                self.top().inlines.extend(content);
                if !url.starts_with("data:") {
                    self.text(" (");
                    let text = breakable(&url);
                    self.link(url, vec![Inline::Text { text }]);
                    self.text(")");
                }
            }
        }
    }

    /// Only what the chat would open, too, can be clicked.
    fn link(&mut self, url: String, content: Vec<Inline>) {
        if is_allowed_link(&url) && url.len() <= MAX_URL {
            self.inline(Inline::Link { url, content });
        } else {
            self.top().inlines.extend(content);
        }
    }
}

fn code(language: Option<&str>) -> Kind {
    Kind::Block(Block::Code {
        language: language.map(str::to_owned),
        text: String::new(),
    })
}

/// As it is shown outside code: tabs have no glyph.
fn plain(text: &str) -> String {
    breakable(&text.replace('\t', "    "))
}

/// With zero-width spaces in long words of code, addresses and the like. Other
/// scripts have places to break.
fn breakable(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let text = text.replace(|c: char| c.is_control() && !matches!(c, '\n' | '\t'), "");
    for word in text.split_inclusive(|c: char| !c.is_ascii_graphic()) {
        if word.len() <= MAX_WORD {
            result.push_str(word);
            continue;
        }
        for (index, c) in word.chars().enumerate() {
            if index > 0 && index % 20 == 0 {
                result.push('\u{200B}');
            }
            result.push(c);
        }
    }
    result
}

/// Adds places to break to words over `max`: cells are narrow, and what is too
/// wide would be hidden by the next cell.
fn fit_in_cell(content: &mut [Inline], max: usize) {
    for inline in content {
        match inline {
            Inline::Text { text } | Inline::Code { text } => {
                let is_break = |c: char| c.is_whitespace() || c == '\u{200B}';
                let words = text.split_inclusive(is_break);
                *text = words.map(|word| with_breaks(word, max)).collect();
            }
            Inline::Strong { content }
            | Inline::Emphasis { content }
            | Inline::Strikethrough { content }
            | Inline::Link { content, .. } => fit_in_cell(content, max),
            Inline::Math { .. } | Inline::Break => {}
        }
    }
}

/// After `_`, `.` and the like, and else after `max` characters.
fn with_breaks(word: &str, max: usize) -> String {
    if word.chars().count() <= max {
        return word.to_owned();
    }
    let mut result = String::with_capacity(word.len());
    for part in word.split_inclusive(|c: char| c.is_ascii_punctuation()) {
        for (index, c) in part.chars().enumerate() {
            let is_start = index % max == 0;
            if is_start && !result.is_empty() && !c.is_ascii_punctuation() {
                result.push('\u{200B}');
            }
            result.push(c);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::samples::{self, attachment, message};

    fn text(text: &str) -> Inline {
        Inline::Text { text: text.into() }
    }

    fn paragraph(content: &str) -> Block {
        Block::Paragraph {
            content: vec![text(content)],
        }
    }

    fn formula(latex: &str, display: bool) -> Inline {
        Inline::Math {
            display,
            latex: latex.into(),
            typst: None,
        }
    }

    #[test]
    fn inline_markdown() {
        let content = |source: &str| match &markdown(source)[..] {
            [Block::Paragraph { content }] => content.clone(),
            blocks => panic!("{blocks:?}"),
        };
        let strong = |t| Inline::Strong {
            content: vec![text(t)],
        };
        let code = |t: &str| Inline::Code { text: t.into() };
        for (source, expected) in [
            ("a\nb", vec![text("a"), text(" "), text("b")]),
            ("a  \nb", vec![text("a"), Inline::Break, text("b")]),
            ("**a** `b`", vec![strong("a"), text(" "), code("b")]),
            (
                "*a* ~~b~~",
                vec![
                    Inline::Emphasis {
                        content: vec![text("a")],
                    },
                    text(" "),
                    Inline::Strikethrough {
                        content: vec![text("b")],
                    },
                ],
            ),
            (
                "[docs](https://a.example)",
                vec![Inline::Link {
                    url: "https://a.example".into(),
                    content: vec![text("docs")],
                }],
            ),
            ("[run](file:///bin/sh)", vec![text("run")]),
            ("[x]()", vec![text("x")]),
            (
                "![a cat](https://a.example/c.png)",
                vec![
                    text("a cat"),
                    text(" ("),
                    Inline::Link {
                        url: "https://a.example/c.png".into(),
                        content: vec![text("https://a.example/c.png")],
                    },
                    text(")"),
                ],
            ),
            ("![dot](data:image/png;base64,AAAA)", vec![text("dot")]),
            ("$x^2$", vec![formula("x^2", false)]),
            ("$$\nx^2\n$$", vec![formula("x^2", true)]),
            (r"\(x\)", vec![formula("x", false)]),
            (r"\[x\]", vec![formula("x", true)]),
            (
                "It costs $5 and $10 with tax",
                vec![text("It costs $5 and $10 with tax")],
            ),
            ("a $x$ b", vec![text("a "), formula("x", false), text(" b")]),
            ("`$x$`", vec![code("$x$")]),
            (
                "a<br>b <kbd>",
                vec![text("a"), Inline::Break, text("b "), code("<kbd>")],
            ),
            (
                "#read(\\*) [ ] @a",
                vec![
                    text("#read("),
                    text("*) "),
                    text("["),
                    text(" "),
                    text("]"),
                    text(" @a"),
                ],
            ),
        ] {
            assert_eq!(content(source), expected, "{source}");
        }
    }

    /// For iced, this is metadata.
    #[test]
    fn formulas_between_lines() {
        let blocks = markdown("---\n# A\n$x$\n\n---\n");
        let found = Block::Paragraph {
            content: vec![formula("x", false)],
        };
        assert!(blocks.contains(&found), "{blocks:?}");
    }

    #[test]
    fn prices_are_not_math() {
        for source in [
            "$5-$10",
            "US$5 and US$10",
            "$HOME:$PATH",
            "Set $HOME/$USER now",
            "$1/$2/$3/$4",
            r"$5\*$6",
            "${HOME}/${USER}",
            "It costs $5. Use the `$HOME` variable.",
        ] {
            let blocks = markdown(source);
            assert!(!format!("{blocks:?}").contains("Math"), "{blocks:?}");
        }
        let strong = |content| Inline::Strong { content };
        let content = vec![
            strong(vec![text("$5")]),
            text(" vs "),
            strong(vec![text("$10")]),
        ];
        assert_eq!(
            markdown("**$5** vs **$10**"),
            [Block::Paragraph { content }]
        );
        for (source, count) in [
            ("$n$th", 1),
            ("$AB$", 1),
            ("$X_1,$ and", 1),
            (r"3$\times$3 and 5$\times$5", 2),
            ("x$^2$3, H$_2$3", 2),
        ] {
            let blocks = format!("{:?}", markdown(source));
            assert_eq!(blocks.matches("Math").count(), count, "{blocks}");
        }
        let blocks = markdown("$5-$10 for $x$");
        assert!(format!("{blocks:?}").contains("Math"), "{blocks:?}");
    }

    #[test]
    fn everything_in_deep_lists_is_shown() {
        for quotes in 0..4 {
            let line = |level: usize| {
                let (quotes, indentation) = ("> ".repeat(quotes), "  ".repeat(level));
                format!("{quotes}{indentation}- item{level}.\n")
            };
            let blocks = markdown(&(0..12).map(line).collect::<String>());
            let shown = format!("{blocks:?}");
            for level in 0..12 {
                assert!(shown.contains(&format!("\"item{level}.\"")), "{shown}");
            }
            assert!(
                !shown.contains("[Text { text: \"item9.\" }, Text"),
                "{shown}"
            );
        }
    }

    #[test]
    fn blocks_of_markdown() {
        for (source, expected) in [
            (
                "## Title",
                Block::Heading {
                    level: 2,
                    content: vec![text("Title")],
                },
            ),
            ("---", Block::Rule),
            (
                "> a",
                Block::Quote {
                    blocks: vec![paragraph("a")],
                },
            ),
            (
                "```rust,ignore\nfn a() {}\n\n```",
                Block::Code {
                    language: Some("rust".into()),
                    text: "fn a() {}\n".into(),
                },
            ),
            (
                "    indented",
                Block::Code {
                    language: None,
                    text: "indented".into(),
                },
            ),
            (
                "<div>\na\n</div>",
                Block::Code {
                    language: Some("html".into()),
                    text: "<div>\na\n</div>".into(),
                },
            ),
            (
                "3. a\n4. b\n   - c",
                Block::List {
                    start: Some(3),
                    tight: true,
                    items: vec![
                        vec![paragraph("a")],
                        vec![
                            paragraph("b"),
                            Block::List {
                                start: None,
                                tight: true,
                                items: vec![vec![paragraph("c")]],
                            },
                        ],
                    ],
                },
            ),
            (
                "- a\n\n- b",
                Block::List {
                    start: None,
                    tight: false,
                    items: vec![vec![paragraph("a")], vec![paragraph("b")]],
                },
            ),
            (
                "- [x] a",
                Block::List {
                    start: None,
                    tight: true,
                    items: vec![vec![Block::Paragraph {
                        content: vec![text("☑ "), text("a")],
                    }]],
                },
            ),
            (
                "|a|b|\n|-:|:-:|\n|1|2|\n|3|",
                Block::Table {
                    align: vec!["right", "center"],
                    header: vec![vec![text("a")], vec![text("b")]],
                    rows: vec![
                        vec![vec![text("1")], vec![text("2")]],
                        vec![vec![text("3")], vec![]],
                    ],
                },
            ),
        ] {
            assert_eq!(markdown(source), [expected], "{source}");
        }
    }

    #[test]
    fn deep_nesting_is_flattened() {
        let deep = format!("{} a **b**\n\nafter", ">".repeat(5000));
        let blocks = markdown(&deep);
        assert_eq!(blocks[1], paragraph("after"));
        let mut depth = 0;
        let mut block = &blocks[0];
        while let Block::Quote { blocks } = block {
            depth += 1;
            block = &blocks[0];
        }
        assert_eq!(depth, MAX_DEPTH);
        assert_eq!(
            block,
            &Block::Paragraph {
                content: vec![text("a "), text("b")],
            }
        );
        let list: String = (0..30).fold(String::new(), |list, level| {
            format!("{list}{}- {level}\n", "  ".repeat(level))
        });
        let shown = format!("{:?}", markdown(&list));
        for level in 0..30 {
            assert!(shown.contains(&format!("\"{level}\"")), "{level}");
        }
    }

    #[test]
    fn long_words_can_break() {
        assert_eq!(breakable("a short text"), "a short text");
        assert_eq!(breakable(&"数".repeat(100)), "数".repeat(100));
        assert_eq!(breakable("a\u{1b}[1m\tb\r\n"), "a[1m\tb\n");
        assert_eq!(plain("\ta"), "    a");
        let word = "x".repeat(70);
        let broken = breakable(&format!("a {word} b"));
        assert_eq!(broken.matches('\u{200B}').count(), 3);
        assert_eq!(broken.replace('\u{200B}', ""), format!("a {word} b"));
    }

    #[test]
    fn words_in_cells_can_break() {
        assert_eq!(with_breaks("get_all", 7), "get_all");
        assert_eq!(with_breaks("get_all_x()", 7), "get_\u{200B}all_\u{200B}x()");
        assert_eq!(with_breaks("Größen", 6), "Größen");
        assert_eq!(with_breaks("Критерий", 5), "Крите\u{200B}рий");
        assert_eq!(with_breaks("abcdefgh ", 3), "abc\u{200B}def\u{200B}gh ");
        let blocks = markdown("| a | b | c | d |\n|-|-|-|-|\n| **`get_session_files`** |");
        assert!(format!("{blocks:?}").contains(r"get_\u{200b}session_\u{200b}files"));
    }

    #[test]
    fn whole_chat() {
        let export = samples::chat();
        let document = pdf_document(&export, Scope::Session, Paper::A4);
        assert_eq!(document.title, "Parser ideas");
        assert_eq!(document.exported_at, "2026-12-01 11:02");
        let roles: Vec<_> = document.entries.iter().map(|e| e.role).collect();
        assert_eq!(roles, ["You", "Assistant", "You", "Assistant", "Assistant"]);
        let [question, answer, _, stopped, failed] = &document.entries[..] else {
            unreachable!()
        };
        assert_eq!(question.model, None);
        assert_eq!(question.time, "2026-12-01 10:02");
        assert_eq!(
            question.blocks,
            [
                Block::Image {
                    index: 0,
                    name: "my shot.png".into(),
                },
                Block::Image {
                    index: 1,
                    name: "my shot.png".into(),
                },
                Block::File {
                    name: "notes.txt".into(),
                    size: "1.2 kB".into(),
                },
                Block::Plain {
                    lines: vec!["What is *this*?".into()],
                },
            ]
        );
        let images: Vec<_> = document.images.iter().map(|i| &i.sha256).collect();
        assert_eq!(images, ["aa", "bb"]);
        assert_eq!(answer.model.as_deref(), Some("llama3.2"));
        assert_eq!(stopped.note.as_deref(), Some("Stopped"));
        assert_eq!(
            failed.note.as_deref(),
            Some("Failed: Cannot reach it. (timeout)")
        );
        let shown = format!("{document:?}");
        assert!(!shown.contains("Looks like"), "no thinking");
    }

    #[test]
    fn one_reply_with_its_prompt() {
        let export = samples::chat();
        let id = export.messages[3].id;
        let document = pdf_document(&export, Scope::Reply(id), Paper::UsLetter);
        let [prompt, reply] = &document.entries[..] else {
            panic!("{:?}", document.entries);
        };
        assert!(prompt.is_prompt && !reply.is_prompt);
        assert_eq!(
            prompt.blocks,
            [Block::Plain {
                lines: vec!["Go on".into()],
            }]
        );
        assert_eq!(reply.role, "Assistant");
        assert_eq!(document.images, []);
        // The first message may be a reply.
        let export = samples::export(vec![message(Role::Assistant, "a")], vec![]);
        let scope = Scope::Reply(export.messages[0].id);
        assert_eq!(pdf_document(&export, scope, Paper::A4).entries.len(), 1);
    }

    #[test]
    fn the_same_image_is_stored_once() {
        let files = ["a.png", "b.png"].map(|name| attachment("aa", name, AttachmentKind::Image));
        let mut question = message(Role::User, "");
        question.attachments = files.iter().map(|file| file.id).collect();
        let export = samples::export(vec![question], files.into());
        let document = pdf_document(&export, Scope::Session, Paper::A4);
        assert_eq!(document.images.len(), 1);
        assert_eq!(document.entries[0].blocks.len(), 2, "no text");
    }

    #[test]
    fn tool_calls_are_named() {
        let export = samples::export(samples::tool_turn(), vec![]);
        let document = pdf_document(&export, Scope::Session, Paper::A4);
        let [_, call, answer] = &document.entries[..] else {
            panic!("{:?}", document.entries);
        };
        let lines = vec!["Tool call: files__read".into()];
        assert_eq!(call.blocks, [Block::Plain { lines }]);
        assert_eq!(answer.blocks.len(), 1);
    }

    #[test]
    fn paper_of_the_region() {
        for (locale, paper) in [
            ("en-US", Paper::UsLetter),
            ("en_US.UTF-8", Paper::UsLetter),
            ("es-MX", Paper::UsLetter),
            ("zh-Hant-CA", Paper::UsLetter),
            ("fil-ph", Paper::UsLetter),
            ("en-GB", Paper::A4),
            ("de", Paper::A4),
            ("ca", Paper::A4),
            ("C", Paper::A4),
            ("", Paper::A4),
        ] {
            assert_eq!(paper_for_locale(locale), paper, "{locale}");
        }
    }
}
