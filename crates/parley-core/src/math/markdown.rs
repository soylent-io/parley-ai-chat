//! Replies as Markdown that iced can show: it knows no formulas.

use std::borrow::Cow;
use std::fmt::Write as _;

use pulldown_cmark::Options;

use super::scan::{
    Formula, Held, Scan, Segment, Structure, line_start, masked, may_have_formulas, scan,
    without_quotes,
};
use super::unicode::approximate;

/// As iced has them.
pub(super) const OPTIONS: Options = Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
    .union(Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS)
    .union(Options::ENABLE_TABLES)
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS);
const SCHEME: &str = "parley-math:";
/// A line after a formula this long will not turn into a list item.
const MAX_MARKER: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayFormula {
    /// LaTeX without delimiters.
    pub source: String,
    /// As it is in the reply, without the marks of quotes.
    pub raw: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Converted<'a> {
    /// Displayed formulas are images with an address for [`formula_index`], the others
    /// text or code.
    pub markdown: Cow<'a, str>,
    pub formulas: Vec<DisplayFormula>,
    /// The source so far of a displayed formula at the end.
    pub pending: Option<String>,
}

/// Which of [`Converted::formulas`] an image is.
pub fn formula_index(url: &str) -> Option<usize> {
    url.strip_prefix(SCHEME)?.parse().ok()
}

/// While `text` is incomplete, more of it usually only adds to the Markdown.
pub fn to_markdown(text: &str, is_complete: bool) -> Converted<'_> {
    let may_start = !is_complete && text.ends_with('\\');
    if !may_have_formulas(text) && !may_start {
        return Converted {
            markdown: text.into(),
            ..Converted::default()
        };
    }
    let Scan {
        segments,
        held,
        structure,
    } = scan(text, is_complete, OPTIONS);
    let has_formulas = segments.iter().any(|s| !matches!(s, Segment::Text(_)));
    let structure = if has_formulas {
        Structure::of(&masked(text, &segments, &structure), OPTIONS)
    } else {
        structure
    };
    let mut writer = Writer {
        text,
        structure,
        markdown: String::with_capacity(text.len()),
        formulas: Vec::new(),
        after_display: None,
        inline_end: None,
    };
    let count = segments.len();
    for (index, segment) in segments.into_iter().enumerate() {
        match segment {
            Segment::Text(range) => {
                let is_end = !is_complete && held.is_none() && index + 1 == count;
                writer.text(range.start, range.end, is_end);
            }
            Segment::Formula(formula) if formula.is_display && writer.has_room(&formula) => {
                writer.display(formula);
            }
            Segment::Formula(formula) => writer.inline(&formula),
            Segment::Unclosed(formula) => writer.unclosed(&formula),
        }
    }
    Converted {
        markdown: writer.markdown.into(),
        formulas: writer.formulas,
        pending: match held {
            Some(Held::Display(source)) => Some(source.into_owned()),
            _ => None,
        },
    }
}

struct Writer<'a> {
    text: &'a str,
    structure: Structure,
    markdown: String,
    formulas: Vec<DisplayFormula>,
    /// The prefix of its lines, if a displayed formula was the last.
    after_display: Option<String>,
    /// Where the last formula in a line ended.
    inline_end: Option<usize>,
}

/// How far the text of a line is indented.
fn indentation(line: &str) -> usize {
    let spaces = line.chars().take_while(|c| matches!(c, ' ' | '\t'));
    spaces.map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// How long the mark of a quote or list item is, with the spaces after it.
fn marker_length(item: &str) -> usize {
    let digits = item.len() - item.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let marker = (digits + 1).min(item.len());
    let after = &item[marker..];
    let is_quote = item.starts_with('>');
    let spaces = after.len() - after.trim_start_matches(' ').len();
    marker
        + match spaces {
            1.. if is_quote => 1,
            // More than that is indented code.
            1..=4 => spaces,
            _ => usize::from(after.starts_with([' ', '\t'])),
        }
}

impl Writer<'_> {
    /// How a line starts that continues the quote or list item here, and whether
    /// nothing is between its mark and here.
    fn prefix(&self, at: usize) -> (String, bool) {
        let Some(container) = self.structure.container(at) else {
            return (String::new(), false);
        };
        let item = &self.text[container.range.start..];
        let marker = container.range.start + item.len() - item.trim_start().len();
        let line = line_start(self.text, marker);
        let content = marker + marker_length(&self.text[marker..]);
        let prefix = self.text[line..content].chars().map(|c| match c {
            '>' | '\t' => c,
            _ => ' ',
        });
        let is_first = content <= at && self.text[content..at].trim().is_empty();
        (prefix.collect(), is_first)
    }

    /// Whether the formula can have a paragraph of its own.
    fn has_room(&self, formula: &Formula<'_>) -> bool {
        let range = &formula.range;
        !self.structure.is_in_table(range.start) && !self.structure.is_in_line(range)
    }

    fn new_line(&mut self, prefix: &str) {
        self.markdown.push('\n');
        self.markdown.push_str(prefix);
    }

    fn text(&mut self, start: usize, end: usize, is_end: bool) {
        let text = &self.text[start..end];
        let Some(prefix) = self.after_display.take() else {
            self.markdown.push_str(text);
            return;
        };
        let rest = text.trim_start_matches([' ', '\t']);
        let line = rest.strip_prefix("\r\n").or(rest.strip_prefix('\n'));
        let Some(line) = line else {
            if rest.is_empty() {
                self.after_display = Some(prefix);
            } else {
                self.new_line(&prefix);
                self.markdown.push_str(rest);
            }
            return;
        };
        // In the formula's paragraph indentation did not count; now it would mean code.
        let quotes = prefix.matches('>').count();
        let unquoted = without_quotes(line, quotes);
        let inner = prefix.rsplit('>').next().map_or(0, |inner| {
            inner.len() - usize::from(quotes > 0 && inner.starts_with(' '))
        });
        let unindented = unquoted.trim_start_matches([' ', '\t']);
        if is_end && unindented.is_empty() {
            return;
        }
        if indentation(unquoted) >= inner + 4 && !unindented.starts_with(['\n', '\r']) {
            self.new_line(&prefix);
            self.markdown.push_str(unindented);
            return;
        }
        // A line may belong to a list item without being indented. After a paragraph
        // of its own, as the formula is now, it no longer would.
        let content = line.trim_start_matches(' ');
        let is_indented = line.len() - content.len() >= prefix.len();
        if is_end && !content.contains('\n') && content.len() < MAX_MARKER && !prefix.is_empty() {
            return;
        }
        let at = end - content.len();
        let container = self.structure.container(at);
        let is_lazy = !is_indented
            && !content.starts_with(['\n', '\r'])
            && !content.is_empty()
            && container.is_some_and(|c| !c.is_quote && c.range.start < start)
            && self.prefix(at).0 == prefix;
        if is_lazy {
            self.new_line(&prefix);
            self.markdown.push_str(content);
        } else {
            self.markdown.push('\n');
            self.markdown.push_str(line);
        }
    }

    /// Ends the paragraph, unless a formula would be the first thing in it.
    fn start_paragraph(&mut self, at: usize) -> String {
        let (prefix, is_first) = self.prefix(at);
        if self.after_display.take().is_some() {
            self.new_line(&prefix);
        } else if !is_first && !self.markdown.is_empty() {
            self.new_line(prefix.trim_end());
            self.new_line(&prefix);
        }
        prefix
    }

    fn display(&mut self, formula: Formula<'_>) {
        let prefix = self.start_paragraph(formula.range.start);
        let index = self.formulas.len();
        let _ = write!(self.markdown, "![formula]({SCHEME}{index})");
        self.new_line(prefix.trim_end());
        self.after_display = Some(prefix);
        let raw = &self.text[formula.range];
        let (open, close) = (&raw[..2], &raw[raw.len() - 2..]);
        let inner = &raw[2..raw.len() - 2];
        let (start, end) = if inner.contains('\n') {
            ("\n", "\n")
        } else {
            ("", "")
        };
        self.formulas.push(DisplayFormula {
            raw: format!("{open}{start}{}{end}{close}", formula.source),
            source: formula.source.into_owned(),
        });
    }

    fn unclosed(&mut self, formula: &Formula<'_>) {
        let prefix = self.start_paragraph(formula.range.start);
        let fence = fence(&formula.source, 3);
        self.markdown.push_str(&fence);
        for line in formula.source.lines() {
            self.new_line(&prefix);
            self.markdown.push_str(line.trim_end());
        }
        self.new_line(&prefix);
        self.markdown.push_str(&fence);
    }

    fn inline(&mut self, formula: &Formula<'_>) {
        if let Some(prefix) = self.after_display.take() {
            self.new_line(&prefix);
        }
        let range = &formula.range;
        // Their marks would be taken together.
        let is_adjacent = self.inline_end.replace(range.end) == Some(range.start);
        if is_adjacent {
            self.markdown.push(JOINER);
        }
        let source = formula.source.replace(['\n', '\r'], " ");
        let Some(text) = approximate(&source) else {
            let is_in_table = self.structure.is_in_table(range.start);
            self.markdown.push_str(&code(&source, is_in_table));
            return;
        };
        if self.structure.is_emphasized(range) {
            self.escaped(&text);
            return;
        }
        let before = self.text[..range.start].chars().next_back();
        let after = self.text[range.end..].chars().next();
        let is_word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        // Beside other stars they would be one mark.
        let (star_before, star_after) = (before == Some('*'), after == Some('*'));
        let is_after_word = is_adjacent || is_word(before);
        // Another formula may follow.
        let is_before_word = is_word(after) || matches!(after, Some('$' | '\\'));
        let is_alone = !is_after_word && !is_before_word;
        let mark = if (star_before || star_after) && is_alone {
            '_'
        } else {
            '*'
        };
        // That only works beside signs; otherwise something has to be between the stars.
        let (joins_before, joins_after) = (star_before && !is_alone, star_after && !is_alone);
        let (is_after_word, is_before_word) =
            (is_after_word || joins_before, is_before_word || joins_after);
        if joins_before {
            self.markdown.push(JOINER);
        }
        self.markdown.push(mark);
        // A mark between a letter and a sign is none.
        if is_after_word && !text.starts_with(char::is_alphanumeric) {
            self.markdown.push(JOINER);
        }
        self.escaped(&text);
        if is_before_word && !text.ends_with(char::is_alphanumeric) {
            self.markdown.push(JOINER);
        }
        self.markdown.push(mark);
        if joins_after {
            self.markdown.push(JOINER);
        }
    }

    fn escaped(&mut self, text: &str) {
        for c in text.chars() {
            if c.is_ascii_punctuation() {
                self.markdown.push('\\');
            }
            self.markdown.push(c);
        }
    }
}

/// A character without a width that counts as a letter.
pub const JOINER: char = '\u{2060}';

/// More backticks than the code has in a row.
fn fence(code: &str, min: usize) -> String {
    let longest = code.split(|c| c != '`').map(str::len).max();
    "`".repeat(min.max(longest.unwrap_or(0) + 1))
}

/// As inline code.
fn code(source: &str, is_in_table: bool) -> String {
    let fence = fence(source, 1);
    let space = if source.starts_with('`') || source.ends_with('`') {
        " "
    } else {
        ""
    };
    let source = if is_in_table {
        source.replace('|', "\\|")
    } else {
        source.to_owned()
    };
    format!("{fence}{space}{source}{space}{fence}")
}

#[cfg(test)]
mod tests {
    use pulldown_cmark::{Event, Tag};

    use super::*;

    fn complete(text: &str) -> Converted<'_> {
        to_markdown(text, true)
    }

    #[test]
    fn inline_formulas() {
        for (text, expected) in [
            ("no formula, $5", "no formula, $5"),
            (
                r"so $x^2 + \alpha \le \frac{1}{2}$ holds",
                r"so *x² \+ α ≤ 1\/2* holds",
            ),
            (r"\(x^2\), $y$", "*x²*, *y*"),
            ("$a*b_{(n)}$ $|x|$", r"*a\*b₍ₙ₎* *\|x\|*"),
            ("$[a]$", r"*\[a\]*"),
            (
                r"$\begin{pmatrix} a \end{pmatrix}$",
                r"`\begin{pmatrix} a \end{pmatrix}`",
            ),
            (r"$\nosuch{|}$", r"`\nosuch{|}`"),
            (r"| $\nosuch{|}$ |", r"| `\nosuch{\|}` |"),
            (r"\(\text{a`b}\&\)", r"*a\`b\&*"),
            (r"\(\nosuch ``a`\)", r"``` \nosuch ``a` ```"),
            // In other formatting
            ("**$x$**", "**_x_**"),
            ("*a $x$*", "*a x*"),
            ("# $x$", "# *x*"),
            ("$n$th", "*n*th"),
            ("f$^{(n)}$", "f*\u{2060}⁽ⁿ⁾*"),
            (r"$x\text{ }$", "*x*"),
            // Beside each other
            (r"\(a\)\(b\)", "*a*\u{2060}*b*"),
            (
                r"\((a)\)\((b)\)$c$",
                "*\\(a\\)\u{2060}*\u{2060}*\u{2060}\\(b\\)\u{2060}*\u{2060}*c*",
            ),
            (r"\(\nosuch\)\(\nosuch\)", "`\\nosuch`\u{2060}`\\nosuch`"),
            (r"| $\|v\|$ |", r"| *\|v\|* |"),
            (
                "a | b\n--|--\n$\\nosuch{|}$ | $$x$$",
                "a | b\n--|--\n`\\nosuch{\\|}` | *x*",
            ),
            // No room for a picture
            ("# $$x$$", "# *x*"),
            ("| $$x$$ |", "| *x* |"),
            ("**$$x$$**", "**_x_**"),
        ] {
            let converted = complete(text);
            assert_eq!(converted.markdown, expected, "{text}");
            assert_eq!(converted.formulas, []);
        }
    }

    #[test]
    fn formulas_beside_each_other_keep_their_marks() {
        for (text, count) in [
            (r"\(a\)\(b\)", 2),
            (r"\((a)\)\((b)\)c", 2),
            (r"**\(a\)\(b\)**", 2),
            (r"**\((a)\)$(b)$**", 2),
            (r"*so* **\(a\)**\(b\)", 3),
            (r"\(x'\)$b$", 2),
        ] {
            let markdown = complete(text).markdown;
            let events: Vec<_> = pulldown_cmark::Parser::new(&markdown).collect();
            let is_start = |e: &&Event<'_>| matches!(e, Event::Start(Tag::Emphasis));
            assert_eq!(events.iter().filter(is_start).count(), count, "{markdown}");
            let has_star = |e: &Event<'_>| matches!(e, Event::Text(t) if t.contains('*'));
            assert!(!events.iter().any(has_star), "{markdown}");
        }
    }

    #[test]
    fn displayed_formulas() {
        let image = |n: usize| format!("![formula](parley-math:{n})");
        for (text, expected) in [
            ("$$x$$", format!("{}\n", image(0))),
            ("a\n\n$$x$$\n\nb", format!("a\n\n\n\n{}\n\n\nb", image(0))),
            ("a $$x$$ b", format!("a \n\n{}\n\nb", image(0))),
            ("a\n$$x$$\nb", format!("a\n\n\n{}\n\nb", image(0))),
            (
                "$$x$$ \\[y\\]$z$",
                format!("{}\n\n{}\n\n*z*", image(0), image(1)),
            ),
            ("- $$x$$\n- b", format!("- {}\n\n- b", image(0))),
            ("- a $$x$$ b", format!("- a \n\n  {}\n\n  b", image(0))),
            (
                "10. a\n$$x$$\nb\n11. c",
                format!("10. a\n\n\n    {}\n\n    b\n11. c", image(0)),
            ),
            (
                "> a\n> $$\n> x\n> $$\n> b",
                format!("> a\n> \n>\n> {}\n>\n> b", image(0)),
            ),
            // Only text before, as indentation did not count
            ("$$x$$\n    b", format!("{}\n\nb", image(0))),
            ("$$x$$\n\tb\nc", format!("{}\n\nb\nc", image(0))),
            ("- $$x$$\n      b", format!("- {}\n\n  b", image(0))),
            ("- $$x$$\n  b", format!("- {}\n\n  b", image(0))),
            ("> $$x$$\n>     b", format!("> {}\n>\n> b", image(0))),
            ("$$x$$\n\n    b", format!("{}\n\n\n    b", image(0))),
            // Signs in formulas are no Markdown
            (
                "Let $f*g$ be\n$$h$$\nwith $a*b$.",
                format!("Let *f\\*g* be\n\n\n{}\n\nwith *a\\*b*.", image(0)),
            ),
            (
                "$$\na\n> b\n$$\n$$c$$",
                format!("{}\n\n\n\n{}\n", image(0), image(1)),
            ),
            (
                "> - a\n>   - b $$x$$",
                format!("> - a\n>   - b \n>\n>     {}\n>", image(0)),
            ),
        ] {
            assert_eq!(complete(text).markdown, expected, "{text}");
        }
    }

    #[test]
    fn displayed_formulas_keep_their_source() {
        let converted = complete("$$ E = mc^2 $$\n\n> \\[\n> a\n> b\n> \\]");
        let formula = |source: &str, raw: &str| DisplayFormula {
            source: source.into(),
            raw: raw.into(),
        };
        let expected = [
            formula("E = mc^2", "$$E = mc^2$$"),
            formula("a\nb", "\\[\na\nb\n\\]"),
        ];
        assert_eq!(converted.formulas, expected);
        assert_eq!(formula_index("parley-math:12"), Some(12));
        for url in ["parley-math:", "parley-math:x", "https://a.example"] {
            assert_eq!(formula_index(url), None);
        }
    }

    #[test]
    fn open_formula_is_pending_and_then_code() {
        let text = "Sum:\n\n$$\\sum_{i=1}^n\n";
        let converted = to_markdown(text, false);
        assert_eq!(converted.markdown, "Sum:\n\n");
        assert_eq!(converted.pending.as_deref(), Some(r"\sum_{i=1}^n"));
        let converted = complete(text);
        assert_eq!(converted.markdown, "Sum:\n\n\n\n```\n\\sum_{i=1}^n\n```");
        assert_eq!(converted.pending, None);
    }

    /// So that a reply can be shown piece by piece. Only formulas in emphasis change
    /// when it ends.
    #[test]
    fn more_text_only_adds_to_the_markdown() {
        for text in [
            "Costs $5 and $10, $x$ and $y^2$.\n\n$$\na\n= b\n$$\nwhere \\(a\\) is `$1`.\n",
            "1. First $$x$$ and\n$$y$$\nmore text here\n2. Second \\[z\\]\n   - $a$th\n",
            "> Quote $$x$$ of\n> \\[\n> y\n> \\]\n> end\n\n| $a$ | $|b|$ |\n|---|---|\n| $$c$$ | 1 |\n",
            "# Title $n$\n\n```sh\necho $1$2\n```\n\nÜber \\[1\\] \\(\\alpha\\) und $$ß$$ $$ä$$\n",
            "**Bold** $x$ *and* $y$ too \\\\(no\\\\) \\$5 $",
        ] {
            let mut last = String::new();
            for (end, _) in text.char_indices().chain([(text.len(), ' ')]) {
                let converted = to_markdown(&text[..end], false);
                let markdown = converted.markdown.into_owned();
                assert!(
                    markdown.starts_with(&last),
                    "{:?}\n{last:?}\n{markdown:?}",
                    &text[..end]
                );
                last = markdown;
            }
            let whole = complete(text).markdown;
            assert!(whole.starts_with(&last), "{last:?}\n{whole:?}");
        }
    }
}
