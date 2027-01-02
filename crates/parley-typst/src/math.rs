//! LaTeX formulas as Typst math.
//!
//! A formula is written by a model, and Typst runs it as code. [`check`] lets only
//! what mitex makes of ordinary math pass.

use std::collections::HashSet;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, LazyLock};

use mitex_spec::CommandSpecItem;
use mitex_spec_gen::DEFAULT_SPEC;
use serde_json::json;
use typst::foundations::Bytes;
use typst::syntax::{SyntaxKind, SyntaxNode, parse_math};
use typst_layout::PagedDocument;
use typst_svg::SvgOptions;

use crate::fonts::Fonts;
use crate::latex;
use crate::world::FixedWorld;

/// Typst's memory is tidied up each time so many formulas are drawn.
const TIDY_AFTER: usize = 32;
/// Of a formula, in bytes.
const MAX_LEN: usize = 4096;
/// Of what it is converted to.
const MAX_CONVERTED_LEN: usize = 4 * MAX_LEN;
/// Of a picture's sides, in pixels: at four times the size they still fit in 16 bits.
const MAX_SIDE: u32 = 16_000;
/// Of its area: on a screen with a scale factor of 2 that needs 32 MB.
const MAX_AREA: u32 = 2_000_000;

/// Why a formula is not typeset. Without its text, so it can be logged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathError {
    TooLong,
    /// Not LaTeX, or a command that is not supported.
    Unsupported,
    /// It would run code.
    Rejected,
    /// Typst cannot typeset it.
    Typesetting,
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLong => "the formula is too long",
            Self::Unsupported => "the formula has an error or an unsupported command",
            Self::Rejected => "the formula has a command that is not allowed",
            Self::Typesetting => "the formula cannot be typeset",
        })
    }
}

impl std::error::Error for MathError {}

/// Typst math that is safe to evaluate with `/mitex/formula.typ`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CheckedFormula(String);

impl CheckedFormula {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Converts a formula, without its delimiters. It may still fail to compile
/// ([`compile`]).
pub fn check(latex: &str) -> Result<CheckedFormula, MathError> {
    if latex.len() > MAX_LEN {
        return Err(MathError::TooLong);
    }
    if latex.trim().is_empty() {
        return Err(MathError::Unsupported);
    }
    let latex = latex::canonical(latex).ok_or(MathError::Unsupported)?;
    // Without `\newcommand`: expanding macros may never end. May panic on odd
    // input.
    let converted = catch_unwind(|| mitex::convert_math_no_macro(&latex, None));
    let converted = converted.map_err(|_| MathError::Unsupported)?;
    let math = converted.map_err(|_| MathError::Unsupported)?;
    if math.len() > MAX_CONVERTED_LEN {
        return Err(MathError::TooLong);
    }
    let mut adapted = String::new();
    adapt(&parse_math(&with_attached_primes(&math)), &mut adapted);
    let root = parse_math(&adapted);
    if !root.errors_and_warnings().0.is_empty() {
        return Err(MathError::Unsupported);
    }
    if !is_plain(&root) {
        return Err(MathError::Rejected);
    }
    Ok(CheckedFormula(adapted))
}

/// mitex writes a space before primes, and scripts after them would belong to the
/// primes. Texts have no `'`.
fn with_attached_primes(math: &str) -> String {
    let mut attached = String::with_capacity(math.len());
    for (index, part) in math.split('\'').enumerate() {
        if index > 0 {
            attached.truncate(attached.trim_end().len());
            attached.push('\'');
        }
        attached.push_str(part);
    }
    attached
}

/// Whether Typst can typeset it, on its own.
pub fn compile(
    formula: &CheckedFormula,
    display: bool,
    fonts: &Arc<Fonts>,
) -> Result<(), MathError> {
    let style = FormulaStyle {
        size: 11,
        color: [0, 0, 0],
        display,
    };
    typeset(formula, style, fonts).map(drop)
}

fn typeset(
    formula: &CheckedFormula,
    style: FormulaStyle,
    fonts: &Arc<Fonts>,
) -> Result<PagedDocument, MathError> {
    let world = world(formula, style, fonts);
    let compiled = catch_unwind(AssertUnwindSafe(|| {
        typst::compile::<PagedDocument>(&world).output
    }));
    match compiled {
        Ok(Ok(document)) => Ok(document),
        _ => Err(MathError::Typesetting),
    }
}

/// How a formula is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FormulaStyle {
    /// Of the text, in pixels.
    pub size: u16,
    /// Red, green and blue of what the formula does not colour itself.
    pub color: [u8; 3],
    /// On a line of its own: larger signs, limits above and below them.
    pub display: bool,
}

/// A formula as a picture that needs no fonts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedFormula {
    pub svg: String,
    /// In pixels. Multiples of 4, so they are whole at 125 % and the like, too.
    pub width: u32,
    pub height: u32,
}

/// Draws a formula. Takes milliseconds, the first time longer. Run it in
/// [`crate::run`] or on a thread with [`crate::STACK_SIZE`].
fn render_svg(
    formula: &CheckedFormula,
    style: FormulaStyle,
    fonts: &Arc<Fonts>,
) -> Result<RenderedFormula, MathError> {
    let document = typeset(formula, style, fonts)?;
    let [page] = document.pages() else {
        return Err(MathError::Typesetting);
    };
    let svg = catch_unwind(AssertUnwindSafe(|| {
        typst_svg::svg(page, &SvgOptions::default())
    }));
    let svg = svg.map_err(|_| MathError::Typesetting)?;
    if has_bitmap(&svg) {
        return Err(MathError::Typesetting);
    }
    let size = page.frame.size();
    let (width, height) = (whole(size.x.to_pt()), whole(size.y.to_pt()));
    let (Some(width), Some(height)) = (width, height) else {
        return Err(MathError::TooLong);
    };
    if width * height > MAX_AREA {
        return Err(MathError::TooLong);
    }
    // The header has the exact size; the rest starts with the first element.
    let content = svg
        .strip_prefix("<svg")
        .and_then(|svg| svg.split_once('>'))
        .map(|(_, content)| content)
        .ok_or(MathError::Typesetting)?;
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">{}",
        heavier(content, f64::from(style.size) * EXTRA_WEIGHT)
    );
    Ok(RenderedFormula { svg, width, height })
}

/// The math font is thin beside the text of the chat. Of the text size.
const EXTRA_WEIGHT: f64 = 0.02;

/// Outlines glyphs in their own colour and widens lines, both by `extra` pixels.
fn heavier(svg: &str, extra: f64) -> String {
    let mut heavier = String::with_capacity(svg.len() * 5 / 4);
    for element in svg.split_inclusive('>') {
        let glyph = element.strip_suffix("/>").filter(|e| e.contains("<use "));
        let color = glyph.and_then(|glyph| attribute(glyph, " fill=\""));
        let line = attribute(element, " stroke-width=\"");
        let width = line.and_then(|width| width.parse::<f64>().ok());
        if let (Some(glyph), Some(color)) = (glyph, color) {
            let outline =
                format!(" stroke=\"{color}\" stroke-width=\"{extra}\" stroke-linejoin=\"round\"/>");
            heavier.extend([glyph, &outline]);
        } else if let (Some(line), Some(width)) = (line, width) {
            let wider = format!(" stroke-width=\"{}\"", width + extra);
            heavier.push_str(&element.replacen(&format!(" stroke-width=\"{line}\""), &wider, 1));
        } else {
            heavier.push_str(element);
        }
    }
    heavier
}

/// The value after `start`, which ends with the opening quote.
fn attribute<'a>(element: &'a str, start: &str) -> Option<&'a str> {
    let (_, value) = element.split_once(start)?;
    value.split_once('"').map(|(value, _)| value)
}

/// A glyph of some emoji fonts, which iced would leave out.
fn has_bitmap(svg: &str) -> bool {
    let mut images = svg.split("data:image/").skip(1);
    images.any(|image| !image.starts_with("svg+xml"))
}

/// Rounded up to a multiple of 4; `None` if a picture of this size is too large.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn whole(size: f64) -> Option<u32> {
    (size > 0.0 && size < f64::from(MAX_SIDE)).then(|| (size.ceil() as u32).next_multiple_of(4))
}

/// Draws formulas; faked in tests.
pub trait MathRenderer: Send {
    /// `latex` is without delimiters.
    fn render(&mut self, latex: &str, style: FormulaStyle) -> Result<RenderedFormula, MathError>;

    /// Frees what only makes the next formulas faster.
    fn rest(&mut self) {}
}

/// The real one.
pub struct Typesetter {
    embedded: Arc<Fonts>,
    /// Also those of the system, once a formula needed them.
    all: Option<Arc<Fonts>>,
    /// Since Typst's memory was tidied up.
    drawn: usize,
}

impl Typesetter {
    pub fn new() -> Self {
        Self {
            embedded: Arc::new(Fonts::embedded()),
            all: None,
            drawn: 0,
        }
    }
}

impl Default for Typesetter {
    fn default() -> Self {
        Self::new()
    }
}

impl MathRenderer for Typesetter {
    fn render(&mut self, latex: &str, style: FormulaStyle) -> Result<RenderedFormula, MathError> {
        let formula = check(latex)?;
        let has_all = formula.as_str().is_ascii() || {
            let characters = formula.as_str().chars().collect();
            self.embedded.uncovered(&characters).is_empty()
        };
        let fonts = if has_all {
            &self.embedded
        } else {
            self.all
                .get_or_insert_with(|| Arc::new(Fonts::with_system()))
        };
        let result = render_svg(&formula, style, fonts);
        self.drawn += 1;
        if self.drawn == TIDY_AFTER {
            self.drawn = 0;
            crate::forget_unused();
        }
        result
    }

    fn rest(&mut self) {
        // Their files can be large.
        self.all = None;
        crate::forget();
    }
}

fn world(formula: &CheckedFormula, style: FormulaStyle, fonts: &Arc<Fonts>) -> FixedWorld {
    let [red, green, blue] = style.color;
    let data = json!({
        "src": formula.as_str(),
        "display": style.display,
        "size": style.size,
        "color": format!("#{red:02x}{green:02x}{blue:02x}"),
    });
    let main = include_str!("../assets/formula.typ");
    FixedWorld::new(fonts.clone(), "/formula.typ", main)
        .with_file("/formula.json", Bytes::from_string(data.to_string()))
}

/// Only math and text, with calls of [`NAMES`] and [`TEXT_CALLS`].
fn is_plain(node: &SyntaxNode) -> bool {
    are_plain(node.children())
}

fn are_plain<'a>(mut children: impl Iterator<Item = &'a SyntaxNode>) -> bool {
    use SyntaxKind as K;
    while let Some(child) = children.next() {
        let is_allowed = match child.kind() {
            K::MathIdent => NAMES.contains(child.leaf_text().as_str()),
            // Variants of a symbol.
            K::MathFieldAccess => is_plain_symbol(child),
            // Code: only the text commands, with content.
            K::Hash => children
                .next()
                .is_some_and(|call| call.kind() == K::FuncCall && is_text_call(call)),
            // `arg0: …`
            K::Named => are_plain(child.children().skip(1)),
            K::Math
            | K::MathCall
            | K::MathArgs
            | K::MathDelimited
            | K::MathAttach
            | K::MathPrimes
            | K::MathFrac
            | K::MathRoot
            | K::Markup
            | K::Equation
            | K::ContentBlock
            | K::Strong
            | K::Emph => is_plain(child),
            _ => is_plain_leaf(child),
        };
        if !is_allowed {
            return false;
        }
    }
    true
}

fn is_plain_leaf(node: &SyntaxNode) -> bool {
    use SyntaxKind as K;
    matches!(
        node.kind(),
        K::MathText
            | K::MathShorthand
            | K::MathAlignPoint
            | K::Text
            | K::Space
            | K::Linebreak
            | K::Parbreak
            | K::Escape
            | K::Shorthand
            | K::SmartQuote
            | K::LeftBracket
            | K::RightBracket
            | K::LeftParen
            | K::RightParen
            | K::LeftBrace
            | K::RightBrace
            | K::Comma
            | K::Semicolon
            | K::Colon
            | K::Dollar
            | K::Star
            | K::Underscore
            | K::Hat
            | K::Slash
            | K::Root
            | K::Bang
            | K::End
    )
}

/// `arrow.l.double`
fn is_plain_symbol(node: &SyntaxNode) -> bool {
    let text = node.full_text();
    let base = text.split('.').next().unwrap_or_default();
    NAMES.contains(base) && base != "math"
}

/// `textmath[…]` or `math.equation(block: false, $…$)`.
fn is_text_call(call: &SyntaxNode) -> bool {
    use SyntaxKind as K;
    let mut children = call.children();
    let (Some(callee), Some(arguments), None) = (children.next(), children.next(), children.next())
    else {
        return false;
    };
    if callee.full_text() == "math.equation" {
        return arguments.children().all(|argument| match argument.kind() {
            K::Named => argument.full_text() == "block: false",
            K::Equation => is_plain(argument),
            _ => is_plain_leaf(argument),
        });
    }
    let is_content = |argument: &SyntaxNode| argument.kind() == K::ContentBlock;
    TEXT_CALLS.contains(&callee.full_text().as_str())
        && arguments.children().all(|c| is_content(c) && is_plain(c))
}

/// What mitex makes of `\text{…}` and the like.
const TEXT_CALLS: [&str; 11] = [
    "emph",
    "strong",
    "textbf",
    "textit",
    "textmath",
    "textmd",
    "textnormal",
    "textrm",
    "textsf",
    "texttt",
    "textup",
];

/// Names Typst has changed since mitex 0.2.4, or that mitex has wrong.
const RENAMED: [(&str, &str); 35] = [
    ("angle.l", "chevron.l"),
    ("angle.r", "chevron.r"),
    ("arrow.l.dash", "arrow.l.dashed"),
    ("arrow.r.dash", "arrow.r.dashed"),
    ("ast.circle", "convolve.o"),
    ("bracket.l.double", "bracket.l.stroked"),
    ("bracket.r.double", "bracket.r.stroked"),
    ("circle.nested", "compose.o"),
    ("dash.circle", "dash.o"),
    ("diff", "partial"),
    ("dot.circle", "dot.o"),
    ("dot.circle.big", "dot.o.big"),
    ("gt.tri", "gt.closed"),
    ("gt.tri.eq", "gt.closed.eq"),
    ("gt.tri.eq.not", "gt.closed.eq.not"),
    ("gt.tri.not", "gt.closed.not"),
    ("join", "bowtie.big"),
    ("lt.tri", "lt.closed"),
    ("lt.tri.eq", "lt.closed.eq"),
    ("lt.tri.eq.not", "lt.closed.eq.not"),
    ("lt.tri.not", "lt.closed.not"),
    ("minus.circle", "minus.o"),
    ("ohm.inv", "Omega.inv"),
    ("planck.reduce", "planck"),
    ("plus.circle", "plus.o"),
    ("plus.circle.big", "plus.o.big"),
    ("sect", "inter"),
    // `\bigstar` is filled.
    ("star.stroked", "star.filled"),
    ("sect.big", "inter.big"),
    ("sect.double", "inter.double"),
    ("sect.sq", "inter.sq"),
    ("tack.r.double", "tack.rr"),
    ("tack.r.double.not", "tack.rr.not"),
    ("times.circle", "times.o"),
    ("times.circle.big", "times.o.big"),
];

/// The math with today's names, and with "- x" and "<x>" in a text as text.
fn adapt(node: &SyntaxNode, math: &mut String) {
    use SyntaxKind as K;
    let text = node.full_text();
    let is_name = matches!(node.kind(), K::MathIdent | K::MathFieldAccess);
    let renamed = RENAMED.iter().find(|(old, _)| is_name && *old == text);
    if let Some((_, new)) = renamed {
        math.push_str(new);
    } else if matches!(
        node.kind(),
        K::ListMarker | K::EnumMarker | K::HeadingMarker | K::TermMarker | K::Label
    ) || text == "-?"
    {
        // The last would be a soft hyphen.
        for c in text.chars() {
            if c.is_ascii_punctuation() {
                math.push('\\');
            }
            math.push(c);
        }
    } else if node.children().len() == 0 {
        math.push_str(&text);
    } else {
        for child in node.children() {
            adapt(child, math);
        }
    }
}

/// Every name mitex can write into math, and the new ones.
static NAMES: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let used = ["lr", "space", "zws"].map(str::to_owned);
    let names = DEFAULT_SPEC.items().flat_map(|(name, item)| {
        let alias = match item {
            CommandSpecItem::Cmd(command) => &command.alias,
            CommandSpecItem::Env(environment) => &environment.alias,
        };
        let math = alias.as_deref().unwrap_or(name);
        let words = math
            .split(|c: char| !c.is_alphanumeric())
            .map(str::to_owned);
        words.collect::<Vec<_>>()
    });
    let renamed = RENAMED
        .iter()
        .filter_map(|(_, new)| new.split('.').next())
        .map(str::to_owned);
    let names = names
        .chain(used)
        .chain(renamed)
        .filter(|name| name != "std" && name != "math");
    names.collect()
});

#[cfg(test)]
mod tests {
    use super::*;

    const STYLE: FormulaStyle = FormulaStyle {
        size: 16,
        color: [0x12, 0x34, 0x56],
        display: true,
    };

    fn typeset(latex: &str) -> Result<(), MathError> {
        let fonts = Arc::new(Fonts::embedded());
        compile(&check(latex)?, true, &fonts)
    }

    #[test]
    fn formulas_are_typeset() {
        for latex in [
            r"x",
            r"x^2 + y_1' = \frac{a}{b}",
            r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}",
            r"\sum_{n=1}^{\infty} \frac{1}{n^2}",
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\begin{aligned} a &= b \\ &= c \end{aligned}",
            r"f(x) = \begin{cases} 1 & \text{if } x > 0 \\ 0 & \text{otherwise} \end{cases}",
            r"\begin{array}{c|c} 1 & 2 \end{array}",
            r"\left( \frac{a}{b} \right)^{2} \left\{ x \right. \left\| v \right\|",
            r"\lim_{x \to 0} \frac{\sin x}{x} = 1 \implies \cos 0 = 1",
            r"\forall x \in \mathbb{R}\ \exists y \notin \mathcal{A} \cap \mathfrak{g}",
            r"\hbar \partial \langle \psi | \phi \rangle \oplus \otimes",
            r"\operatorname{rank}(A) \quad \mathbf{v} \cdot \boldsymbol{\alpha}",
            r"\underbrace{a + b}_{n} \overline{x} \vec{v} \hat{H} \dot{q} \tilde{z}",
            r"A \xrightarrow{f \text{ mono}} B \xleftarrow{g} C",
            r"x \hspace{1em} y \hspace{-2mm} z \color{red} w \textcolor{blue}{v}",
            r#"\text{price: \$5, 100\% #read("/x") $x^2$}"#,
            r"\lVert x \rVert + \text{ - } + \text{- a} + \text{= b} + \text{+ c} + \text{1. d}",
            r"\text{/ a: b} \text{== c} \text{a - b} \text{a <b> c} \text{my\_x}_{i}",
            r"\begin{aligned} x &= 1 & y &= 2 \\ z &= 3 \end{aligned} \sqrt[n-1]{x}",
            r"\bigstar \xcancel{x} {y'}^2 \text{a}' \boxed{\begin{aligned} a \\ b \end{aligned}}",
            r"f_n'(x) + \theta_t'' \quad \left[\begin{array}{cc|c} 1 & 2 & 3 \end{array}\right]",
            r"\boxed{E = mc^2} \tag{1}",
            r"\binom{n}{k} \bmod p \pmod{n}",
            r"速度 = v",
        ] {
            assert_eq!(typeset(latex), Ok(()), "{latex}");
        }
    }

    fn render(latex: &str, style: FormulaStyle) -> Result<RenderedFormula, MathError> {
        render_svg(&check(latex)?, style, &Arc::new(Fonts::embedded()))
    }

    #[test]
    fn glyphs_and_lines_are_heavier() {
        let svg = concat!(
            r##"<use x="0" fill="#123456" fill-rule="nonzero"/>"##,
            r##"<path fill="none" stroke="#123456" stroke-width="0.75" d="M 0 0h 9"/>"##,
            r##"<use x="0"/><path d="M 0 0h 9"/></g>"##,
        );
        let expected = concat!(
            r##"<use x="0" fill="#123456" fill-rule="nonzero" stroke="#123456" "##,
            r##"stroke-width="0.25" stroke-linejoin="round"/>"##,
            r##"<path fill="none" stroke="#123456" stroke-width="1" d="M 0 0h 9"/>"##,
            r##"<use x="0"/><path d="M 0 0h 9"/></g>"##,
        );
        assert_eq!(heavier(svg, 0.25), expected);

        // What Typst writes has this form, and colours are kept.
        let svg = render(r"\frac{y}{\color{red}{x}}", STYLE).unwrap().svg;
        let glyphs: Vec<_> = svg.split('>').filter(|e| e.contains("<use ")).collect();
        assert_eq!(glyphs.len(), 2);
        for glyph in &glyphs {
            let fill = attribute(glyph, " fill=\"");
            assert!(
                fill.is_some() && fill == attribute(glyph, " stroke=\""),
                "{glyph}"
            );
        }
        assert_ne!(
            attribute(glyphs[0], " stroke=\""),
            attribute(glyphs[1], " stroke=\"")
        );
    }

    #[test]
    fn formula_as_a_picture() {
        let fraction = render(r"\frac{a}{b}", STYLE).unwrap();
        assert!(fraction.svg.contains("<path"), "{}", fraction.svg);
        assert!(!fraction.svg.contains("<text"), "needs no fonts");
        assert!(fraction.svg.contains("#123456"));
        assert!(fraction.width > 0 && fraction.width.is_multiple_of(4));
        assert!(fraction.height > 20 && fraction.height.is_multiple_of(4));
        let style = FormulaStyle {
            display: false,
            ..STYLE
        };
        assert!(render(r"\frac{a}{b}", style).unwrap().height < fraction.height);
        let style = FormulaStyle { size: 32, ..STYLE };
        assert!(render(r"\frac{a}{b}", style).unwrap().height > fraction.height);
        let red = render(r"y \color{red}{x}", STYLE).unwrap().svg;
        assert!(red.contains("#123456") && red.contains("#ff0000"), "{red}");
    }

    #[test]
    fn bitmaps_are_found() {
        assert!(has_bitmap(r#"<image href="data:image/png;base64,AA"/>"#));
        assert!(!has_bitmap(
            r#"<image href="data:image/svg+xml;base64,AA"/>"#
        ));
        assert!(!has_bitmap("<path/>"));
    }

    #[test]
    fn rejected_formulas_are_not_drawn() {
        let mut typesetter = Typesetter::new();
        let mut error = |latex: &str| typesetter.render(latex, STYLE).unwrap_err();
        assert_eq!(error(r"\footnote{x}"), check(r"\footnote{x}").unwrap_err());
        assert_eq!(error(r"\frac{a}{"), MathError::Unsupported);
        assert_eq!(error(&"M".repeat(MAX_LEN)), MathError::TooLong);
        assert!(typesetter.all.is_none(), "no search for fonts");
    }

    #[test]
    fn formulas_become_typst() {
        for (latex, expected) in [
            ("x_i'", "x'_(i  )"),
            (
                r"\begin{array}{cc} a & b \end{array}",
                "mitexarray(arg0: c c , a  zws , b  zws ; )",
            ),
            (
                r"\begin{cases} -x & x < 0 \\ x \end{cases}",
                "cases( & - x  & & quad x < 0 , & x )",
            ),
            (r"\text{D <b> 'a' -?}", "#textmath[D \\<b\\> ’a’ \\-\\?];"),
            (
                r"\begin{matrix} \text{R\&D} \end{matrix}",
                "matrix(#textmath[R]; amp #textmath[D];)",
            ),
        ] {
            let formula = check(latex).unwrap();
            let words = |text: &str| text.split_whitespace().collect::<String>();
            assert_eq!(words(formula.as_str()), words(expected), "{latex}");
        }
    }

    #[test]
    fn code_is_rejected() {
        for latex in [
            r#"\iftypst #read("/etc/passwd") \fi"#,
            r"\iftypst x \else y \fi",
            r"\footnote{x}",
            r"\includegraphics{/etc/passwd}",
            r"\def\a{x}\DeclareRobustCommand{\a}{x}",
        ] {
            assert!(check(latex).is_err(), "{latex}");
        }
    }

    /// mitex would expand some of them without end.
    #[test]
    fn macros_are_not_supported() {
        for latex in [
            r"\newcommand{\a}{x}\a",
            r"\newenvironment{a}{x}{y}",
            r"A \xrightarrow[\Delta]{x} B",
            r"\def\R{\mathbb{R}} x \in \R",
            r"\newcommand{\a}{\a}\a",
            r"\newcommand{\a}[1][\a]{#1}\a",
            r"\newcommand{\a}{\DeclareRobustCommand{\b}{\b\b}}\a\b",
            "\\newcommand{\\a}{%}{\n\\a\\a}\\a",
            r"\newcommand{\a}[1]{#1{\b}{\b\b}}\a\newcommand{\c}{x}\b",
            r"\newcommand{\a}[1][{]{x}}]{\a\a}\a y",
        ] {
            assert!(check(latex).is_err(), "{latex}");
        }
    }

    #[test]
    fn typst_code_in_a_formula_is_text() {
        for latex in [
            "#read(\"/etc/passwd\")",
            "std.read(\"/etc/passwd\")",
            "std . read(x)",
            r#"\text{#read("/a")}"#,
            r#"\text{]#read("/a")[}"#,
            "\"#read(\"",
            "eval(x)",
            "$ #read(\"/a\") $",
            r#"\hspace{read("/a")}"#,
            r#"\color{#read("/a")} x"#,
            r"\operatorname{#panic()}",
            "\\#panic()",
            "/* #panic() */ a // b",
            "%\n#panic()",
        ] {
            // Shown or refused, but nothing is read.
            let fonts = Arc::new(Fonts::embedded());
            let Ok(formula) = check(latex) else { continue };
            let world = world(&formula, STYLE, &fonts);
            let _ = typst::compile::<PagedDocument>(&world);
            assert_eq!(world.refused(), [""; 0], "{latex}: {}", formula.as_str());
        }
    }

    #[test]
    fn only_plain_math_passes() {
        for math in [
            "#read(\"/a\")",
            "#x",
            "#{1}",
            "#textmath(read)",
            "#textmath[#read(\"/a\")]",
            "#math.equation(block: true, $x$)",
            "#math.equation(block: false, $#read$)",
            "std.read(\"/a\")",
            "std",
            "read(\"/a\")",
            "math.op",
            "lr(#x)",
            "alignedat(arg0: #x, a)",
            "x_#x",
            "#let x = 1",
            "#image(\"/a\")",
        ] {
            assert!(!is_plain(&parse_math(math)), "{math}");
        }
        for math in ["x", "arrow.l.double", "frac(x, 2)", "#textmath[a *b*];"] {
            assert!(is_plain(&parse_math(math)), "{math}");
        }
    }

    #[test]
    fn what_cannot_be_typeset_is_an_error() {
        for (latex, error) in [
            ("", MathError::Unsupported),
            (" ", MathError::Unsupported),
            (r"\nosuchcommand{x}", MathError::Unsupported),
            // mitex panics.
            (r"\label", MathError::Unsupported),
            (r"\begin{tabular} a \end{tabular}", MathError::Unsupported),
        ] {
            assert_eq!(typeset(latex), Err(error), "{latex}");
        }
        let long = "x".repeat(MAX_LEN + 1);
        assert_eq!(check(&long), Err(MathError::TooLong));
    }

    #[test]
    fn deep_formulas_do_not_crash() {
        let done = crate::run(|| {
            for (start, end) in [
                ("{", "}"),
                (r"\frac{1}{", "}"),
                (r"\left(", r"\right)"),
                ("x^{", "}"),
                (r"\boxed{", "}"),
                (r"\begin{aligned}", r"\end{aligned}"),
                (r"\begin{array}{c}", r"\end{array}"),
            ] {
                let count = MAX_LEN / (start.len() + end.len()) - 1;
                let deep = format!("{}x{}", start.repeat(count), end.repeat(count));
                let _ = typeset(&deep);
            }
        });
        assert_eq!(done, Some(()));
    }

    /// What mitex knows and [`check`] lets pass, with this version of Typst.
    #[test]
    fn known_commands_are_typeset() {
        let fonts = Arc::new(Fonts::embedded());
        let mut failed = Vec::new();
        for (name, item) in DEFAULT_SPEC.items() {
            let forms = match item {
                CommandSpecItem::Cmd(_) => vec![
                    format!("x \\{name} y"),
                    format!("\\{name}{{x}}"),
                    format!("\\{name}{{x}}{{y}}"),
                ],
                CommandSpecItem::Env(_) => vec![
                    format!("\\begin{{{name}}}a & b \\\\ c & d\\end{{{name}}}"),
                    format!("\\begin{{{name}}}{{cc}}a & b \\\\ c & d\\end{{{name}}}"),
                ],
            };
            let formulas: Vec<_> = forms.iter().filter_map(|form| check(form).ok()).collect();
            let is_typeset = formulas.iter().any(|formula| {
                let compiled = typst::compile::<PagedDocument>(&world(formula, STYLE, &fonts));
                compiled.output.is_ok() && compiled.warnings.is_empty()
            });
            if !formulas.is_empty() && !is_typeset {
                failed.push(name);
            }
        }
        assert_eq!(failed, [""; 0]);
    }
}
