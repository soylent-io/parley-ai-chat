//! Syntax colours of a message's code blocks.
//!
//! iced's Markdown parser could do it (feature `highlighter`), but only for dark
//! themes, for every block at once and without carrying the state from line to
//! line, so multi-line comments and strings come out wrong.

use std::sync::Arc;

use iced::advanced::text::Span as IcedSpan;
use iced::widget::{markdown::Uri, span};
use iced_highlighter::{Settings, Stream, Theme as CodeTheme};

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
        // As in "rust,ignore" or "js {1,3}".
        let token = language.split([',', ' ', '{']).next().unwrap_or_default();
        Self {
            index,
            theme,
            language: language.to_owned(),
            highlighter: Stream::new(&Settings {
                theme,
                token: token.to_owned(),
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
            let spans = spans(&mut self.highlighter, text.unwrap_or(line));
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
fn spans(highlighter: &mut Stream, line: &str) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for (range, highlight) in highlighter.highlight_line(line) {
        let (color, font) = (highlight.color(), highlight.font());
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

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    const DARK: CodeTheme = CodeTheme::Base16Ocean;
    const LIGHT: CodeTheme = CodeTheme::InspiredGitHub;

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
