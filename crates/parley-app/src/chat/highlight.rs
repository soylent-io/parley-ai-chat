//! Syntax colours of a message's code blocks.
//!
//! iced's Markdown parser could do it (feature `highlighter`), but it colours every
//! block when the chat opens, and makes a span of every token.

use std::ops::Range;
use std::sync::Arc;

use iced::advanced::text::Span as IcedSpan;
use iced::widget::{markdown::Uri, span};
use iced::{Code, Color, Font, color, font};
use iced_highlighter::{Settings, Stream};
use parley_core::markdown::code_language;

/// The colours of code: those of the Base16 Ocean and `InspiredGitHub` themes, with
/// the ones that are hard to read changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeTheme {
    Dark,
    Light,
}

#[expect(clippy::unreadable_literal, reason = "RGB")]
impl CodeTheme {
    pub fn background(self) -> Color {
        match self {
            Self::Dark => color!(0x2B303B),
            Self::Light => color!(0xF6F8FA),
        }
    }

    /// Of what has no colour of its own.
    pub fn text(self) -> Color {
        match self {
            Self::Dark => color!(0xC0C5CE),
            Self::Light => color!(0x323232),
        }
    }

    fn color(self, code: Code) -> Option<Color> {
        let (dark, light) = match code {
            Code::Comment => (color!(0x96A0AE), color!(0x696E77)),
            Code::String => (color!(0xA3BE8C), color!(0x183691)),
            Code::Keyword => (color!(0xB996B3), color!(0xA71D5D)),
            Code::Constant => (color!(0xD08770), color!(0x006F96)),
            Code::Function => (color!(0x8FA1B3), color!(0x795DA3)),
            Code::Type => (color!(0xEBCB8B), color!(0x795DA3)),
            Code::Support => (color!(0x96B5B4), color!(0x006F96)),
            Code::Variable => (color!(0xD8848A), color!(0xB54708)),
            Code::Invalid => (color!(0xD8848A), color!(0xB52A1D)),
            Code::Punctuation | Code::Path | Code::Other => return None,
        };
        Some(match self {
            Self::Dark => dark,
            Self::Light => light,
        })
    }
}

const COMMENT_FONT: Font = Font {
    style: font::Style::Italic,
    ..Font::MONOSPACE
};

type Span = IcedSpan<'static, Uri>;
/// A highlighted line. Shared: the view gets a copy per redraw.
type Line = Arc<[Span]>;

/// The highlighted code blocks of a message, per theme.
#[derive(Default)]
pub struct HighlightCache {
    blocks: Vec<Block>,
}

struct Block {
    /// Its place among the message's code blocks.
    index: usize,
    theme: CodeTheme,
    language: String,
    highlighter: Stream,
    code: String,
    lines: Vec<Line>,
    /// Length of `code` up to its last line break, and the lines in it. A line
    /// still being written is highlighted again.
    complete_len: usize,
    complete_lines: usize,
}

impl HighlightCache {
    /// The lines of the message's code block number `index`. While its code
    /// only grows, just the new lines are highlighted.
    pub fn lines(&mut self, index: usize, theme: CodeTheme, language: &str, code: &str) -> &[Line] {
        let mut blocks = self.blocks.iter();
        let known = blocks.position(|block| (block.index, block.theme) == (index, theme));
        let position = known.unwrap_or_else(|| {
            self.blocks.push(Block::new(index, theme, language));
            self.blocks.len() - 1
        });
        let block = &mut self.blocks[position];
        if block.language != language || !code.starts_with(&block.code[..block.complete_len]) {
            *block = Block::new(index, theme, language);
        }
        block.set_code(code);
        &block.lines
    }
}

impl Block {
    fn new(index: usize, theme: CodeTheme, language: &str) -> Self {
        Self {
            index,
            theme,
            language: language.to_owned(),
            highlighter: Stream::new(&Settings {
                token: code_language(language).to_owned(),
            }),
            code: String::new(),
            lines: Vec::new(),
            complete_len: 0,
            complete_lines: 0,
        }
    }

    /// `code` starts with the complete lines.
    fn set_code(&mut self, code: &str) {
        if self.code == code {
            return;
        }
        self.lines.truncate(self.complete_lines);
        for line in code[self.complete_len..].split_inclusive('\n') {
            let text = line.strip_suffix('\n');
            let text = text.map(|text| text.strip_suffix('\r').unwrap_or(text));
            let spans = spans(&mut self.highlighter, self.theme, text.unwrap_or(line));
            self.lines.push(spans.into());
            if text.is_some() {
                self.highlighter.commit();
                self.complete_len += line.len();
                self.complete_lines += 1;
            }
        }
        code.clone_into(&mut self.code);
    }
}

/// Highlights the line after the last committed one.
fn spans(highlighter: &mut Stream, theme: CodeTheme, line: &str) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    let mut parts: Vec<_> = highlighter.parse_line(line).collect();
    join_delimiters(&mut parts, line);
    for (range, code) in parts {
        let color = theme.color(code);
        let font = (code == Code::Comment).then_some(COMMENT_FONT);
        match spans.last_mut() {
            // Spans are large, and most neighbours look the same.
            Some(last) if (last.color, last.font) == (color, font) => {
                last.text.to_mut().push_str(&line[range]);
            }
            _ => spans.push(
                span(line[range].to_owned())
                    .color_maybe(color)
                    .font_maybe(font),
            ),
        }
    }
    spans
}

/// `iced_highlighter` takes the quotes of a string and the slashes of a comment for
/// punctuation.
fn join_delimiters(parts: &mut [(Range<usize>, Code)], line: &str) {
    let mut previous = None;
    for index in 0..parts.len() {
        let after = parts.get(index + 1).map(|(_, code)| *code);
        let (range, code) = &mut parts[index];
        let before = previous.replace(*code);
        if *code != Code::Punctuation {
            continue;
        }
        let text = line[range.clone()].trim();
        let is_comment = [before, after].contains(&Some(Code::Comment))
            // An empty one.
            || ["//", "/*", "*/", "<!--"].iter().any(|mark| text.starts_with(mark))
            || text == line.trim() && ["#", "--", ";", "%"].contains(&text);
        // Not that of a Rust lifetime.
        let is_quote =
            text.ends_with(['"', '\'', '`']) && !(text == "'" && after == Some(Code::Keyword));
        if is_comment {
            *code = Code::Comment;
        } else if is_quote {
            *code = Code::String;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::ui::style::MIN_CONTRAST;

    const DARK: CodeTheme = CodeTheme::Dark;
    const LIGHT: CodeTheme = CodeTheme::Light;

    /// How many lines stay as they were; checks the text.
    fn reused(cache: &mut HighlightCache, theme: CodeTheme, language: &str, code: &str) -> usize {
        let mut blocks = cache.blocks.iter();
        let block = blocks.find(|block| (block.index, block.theme) == (0, theme));
        let before = block.map_or_default(|block| block.lines.clone());
        let lines = cache.lines(0, theme, language, code);
        assert_eq!(texts(lines), code.lines().collect::<Vec<_>>());
        let pairs = lines.iter().zip(&before);
        pairs.filter(|(line, old)| Arc::ptr_eq(line, old)).count()
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        let text = |line: &Line| line.iter().map(|span| &*span.text).collect();
        lines.iter().map(text).collect()
    }

    #[test]
    fn only_new_lines_are_highlighted() {
        let mut cache = HighlightCache::default();
        for (code, expected) in [
            ("a\nb", 0),
            ("a\nb", 2),
            // The last line was not complete.
            ("a\nbc\nd\n", 1),
            ("a\nbc\nd\ne", 3),
            // Part of the closing fence came and went.
            ("a\nbc\nd\n", 3),
        ] {
            assert_eq!(reused(&mut cache, LIGHT, "rust", code), expected, "{code}");
        }
    }

    #[test]
    fn changed_code_or_language_starts_over() {
        let mut cache = HighlightCache::default();
        for (language, code) in [
            ("rust", "a\nb\nc\n"),
            ("rust", "a\nx\nc\n"),
            ("rust", "a\n"),
            ("python", "a\n"),
        ] {
            assert_eq!(reused(&mut cache, LIGHT, language, code), 0, "{code}");
        }
        assert_eq!(texts(cache.lines(1, LIGHT, "python", "b\n")), ["b"]);
        assert_eq!(reused(&mut cache, LIGHT, "python", "a\n"), 1);
    }

    #[test]
    fn each_theme_is_highlighted_once() {
        let mut cache = HighlightCache::default();
        for (theme, expected) in [(LIGHT, 0), (DARK, 0), (LIGHT, 1), (DARK, 1)] {
            assert_eq!(reused(&mut cache, theme, "rust", "a\n"), expected);
        }
    }

    #[test]
    fn colors_are_readable() {
        for theme in [DARK, LIGHT] {
            for code in [
                Code::Comment,
                Code::String,
                Code::Keyword,
                Code::Constant,
                Code::Function,
                Code::Type,
                Code::Support,
                Code::Variable,
                Code::Invalid,
                Code::Other,
            ] {
                let color = theme.color(code).unwrap_or(theme.text());
                let contrast = color.relative_contrast(theme.background());
                assert!(contrast >= MIN_CONTRAST, "{theme:?} {code:?}: {contrast}");
            }
        }
    }

    fn colors(lines: &[Line]) -> Vec<Vec<Option<[u8; 4]>>> {
        let color = |span: &Span| span.color.map(iced::Color::into_rgba8);
        lines
            .iter()
            .map(|line| line.iter().map(color).collect())
            .collect()
    }

    #[test]
    fn rust_is_colored_in_each_theme() {
        let mut cache = HighlightCache::default();
        let code = "fn main() {\r\n    let x = \"text\"; // comment\r\n}\r\n";
        let [dark, light] = [DARK, LIGHT].map(|theme| {
            let lines = cache.lines(0, theme, "rust,ignore", code);
            assert_eq!(texts(lines)[0], "fn main() {");
            colors(lines)
        });
        for colors in [&dark, &light] {
            let distinct: HashSet<_> = colors.iter().flatten().collect();
            assert!(distinct.len() > 2, "{colors:?}");
        }
        assert_ne!(dark, light);
    }

    #[test]
    fn delimiters_have_the_color_of_what_they_enclose() {
        let parts = |line: &str| {
            let mut cache = HighlightCache::default();
            let line = cache.lines(0, LIGHT, "rust", line)[0].clone();
            let parts = line
                .iter()
                .map(|span| (span.text.trim().to_owned(), span.color));
            parts.collect::<Vec<_>>()
        };
        let string = LIGHT.color(Code::String);
        let comment = LIGHT.color(Code::Comment);
        for (line, part) in [
            ("f(\"text\"); // comment", ("\"text\"", string)),
            ("f(\"text\"); // comment", ("// comment", comment)),
            ("let s = \"\";", ("\"\"", string)),
            (r#"let s = "\n";"#, ("\"", string)),
            ("f(/* a */, b)", ("/* a */", comment)),
        ] {
            let parts = parts(line);
            assert!(parts.contains(&(part.0.to_owned(), part.1)), "{parts:?}");
        }
        let mut cache = HighlightCache::default();
        let line = &cache.lines(0, LIGHT, "python", "# one\n#\n# two")[1];
        assert_eq!(line[0].color, comment);
        assert!(!parts("fn f<'a>() {}").contains(&("'".into(), string)));
    }

    #[test]
    fn comments_continue_on_the_next_line() {
        let mut cache = HighlightCache::default();
        for theme in [DARK, LIGHT] {
            let lines = cache.lines(0, theme, "rust", "/* one\nlet two\n*/ let x = 1;\n");
            let colors = colors(lines);
            assert_eq!(colors[1].len(), 1, "{colors:?}");
            assert_eq!(colors[1][0], *colors[0].last().unwrap());
            assert!(colors[2].len() > 2);
        }
    }
}
