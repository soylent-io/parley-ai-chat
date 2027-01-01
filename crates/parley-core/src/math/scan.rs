//! Finds LaTeX formulas in Markdown.

use std::borrow::Cow;
use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};

/// An inline formula may be open for so many bytes until its start is taken for text,
/// while the rest is on its way. Or a price would hold back the rest of its line.
pub(super) const MAX_HELD: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Formula<'a> {
    /// Without delimiters, spaces around it and the marks of quotes it is in.
    pub source: Cow<'a, str>,
    pub is_display: bool,
    /// With delimiters.
    pub range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment<'a> {
    Text(Range<usize>),
    Formula(Formula<'a>),
    /// A display formula without an end, at the end of the text.
    Unclosed(Formula<'a>),
}

pub struct Scan<'a> {
    pub segments: Vec<Segment<'a>>,
    /// Not in the segments: what it is depends on what follows. Only while the text is
    /// incomplete.
    pub held: Option<Held<'a>>,
    pub(super) structure: Structure,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held<'a> {
    Text,
    /// The source of a display formula so far.
    Display(Cow<'a, str>),
}

/// Whether the text has anything that [`scan`] could find.
pub fn may_have_formulas(text: &str) -> bool {
    text.contains('$') || text.contains(r"\(") || text.contains(r"\[")
}

/// Cuts Markdown into text and formulas: `$…$` and `\(…\)` in a line, `$$…$$` and
/// `\[…\]` displayed. `is_complete`: nothing will follow.
pub fn scan(text: &str, is_complete: bool) -> Scan<'_> {
    let mut scanner = Scanner {
        text,
        is_complete,
        structure: Structure::of(text),
        segments: Vec::new(),
        done: 0,
    };
    let held = scanner.run();
    Scan {
        segments: scanner.segments,
        held,
        structure: scanner.structure,
    }
}

/// What the Markdown around formulas is.
#[derive(Default)]
pub(super) struct Structure {
    /// Code; no formula starts, ends or goes on in it. Sorted.
    code: Vec<Range<usize>>,
    /// HTML and link targets; no formula starts or ends in them. Sorted.
    opaque: Vec<Range<usize>>,
    /// Headings, tables, links and formatted text, which cannot have blocks inside.
    lines: Vec<Range<usize>>,
    emphasis: Vec<Range<usize>>,
    /// Quotes and list items, from the outside to the inside.
    containers: Vec<Container>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Container {
    pub range: Range<usize>,
    pub is_quote: bool,
}

fn has(ranges: &[Range<usize>], at: usize) -> Option<&Range<usize>> {
    let after = ranges.partition_point(|range| range.end <= at);
    ranges.get(after).filter(|range| range.start <= at)
}

impl Structure {
    fn of(text: &str) -> Self {
        // As iced has them.
        let options = Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
            | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
            | Options::ENABLE_TABLES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS;
        let parser = Parser::new_ext(text, options);
        let mut structure = Self::default();
        let definitions = parser.reference_definitions().iter();
        let definitions = definitions.map(|(_, definition)| definition.span.clone());
        structure.opaque.extend(definitions);
        // Where the content of each open element ends so far.
        let mut ends: Vec<usize> = Vec::new();
        for (event, range) in parser.into_offset_iter() {
            match &event {
                Event::Start(tag) => {
                    structure.start(tag, &range, text);
                    ends.push(range.start);
                    continue;
                }
                Event::End(_) => {
                    let end = ends.pop().unwrap_or(range.start);
                    if matches!(
                        event,
                        Event::End(pulldown_cmark::TagEnd::Link | pulldown_cmark::TagEnd::Image)
                    ) {
                        structure.opaque.push(end..range.end);
                    }
                }
                Event::Code(_) => structure.code.push(range.clone()),
                Event::Html(_) | Event::InlineHtml(_) => structure.opaque.push(range.clone()),
                _ => {}
            }
            if let Some(end) = ends.last_mut() {
                *end = range.end;
            }
        }
        for ranges in [&mut structure.code, &mut structure.opaque] {
            ranges.sort_by_key(|range| range.start);
        }
        structure
    }

    fn start(&mut self, tag: &Tag<'_>, range: &Range<usize>, text: &str) {
        match tag {
            Tag::CodeBlock(_) | Tag::MetadataBlock(_) => self.code.push(range.clone()),
            Tag::Link {
                link_type: LinkType::Autolink | LinkType::Email,
                ..
            } => self.code.push(range.clone()),
            Tag::BlockQuote(_) | Tag::Item => self.containers.push(Container {
                range: range.clone(),
                is_quote: matches!(tag, Tag::BlockQuote(_)),
            }),
            Tag::Emphasis => {
                self.emphasis.push(range.clone());
                self.lines.push(range.clone());
            }
            // While a list arrives, the line before it is a heading for a moment.
            Tag::Heading { .. } if !text[range.clone()].trim_start().starts_with('#') => {}
            Tag::Heading { .. }
            | Tag::Table(_)
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Link { .. }
            | Tag::Image { .. } => self.lines.push(range.clone()),
            _ => {}
        }
    }

    /// No block can be here.
    pub fn is_in_line(&self, range: &Range<usize>) -> bool {
        is_inside(&self.lines, range)
    }

    pub fn is_emphasized(&self, range: &Range<usize>) -> bool {
        is_inside(&self.emphasis, range)
    }

    /// The innermost quote or list item here.
    pub fn container(&self, at: usize) -> Option<&Container> {
        let mut containers = self.containers.iter().rev();
        containers.find(|container| container.range.contains(&at))
    }

    fn quotes(&self, at: usize) -> usize {
        let containers = self.containers.iter();
        containers
            .filter(|c| c.is_quote && c.range.contains(&at))
            .count()
    }
}

fn is_inside(outer: &[Range<usize>], range: &Range<usize>) -> bool {
    let mut outer = outer.iter();
    outer.any(|outer| outer.start <= range.start && range.end <= outer.end)
}

/// What an opening delimiter turned out to be.
enum Found {
    /// The content, and where the closing delimiter ends.
    Formula(Range<usize>, usize),
    NotOne,
    /// It has no end yet. The content starts here.
    Open(usize),
}

struct Scanner<'a> {
    text: &'a str,
    is_complete: bool,
    structure: Structure,
    segments: Vec<Segment<'a>>,
    /// The segments go up to here.
    done: usize,
}

impl<'a> Scanner<'a> {
    fn run(&mut self) -> Option<Held<'a>> {
        let text = self.text;
        let bytes = text.as_bytes();
        let mut at = 0;
        while let Some(next) = text[at..].find(['$', '\\']) {
            let start = at + next;
            let skipped = has(&self.structure.code, start).or(has(&self.structure.opaque, start));
            if let Some(range) = skipped {
                at = range.end;
                continue;
            }
            let rest = &text[start..];
            let (open, is_display) = if rest.starts_with('$') {
                let count = bytes[start..].iter().take_while(|b| **b == b'$').count();
                let is_last = start + count == text.len();
                if count > 2 {
                    at = start + count;
                    continue;
                }
                if is_last && !self.is_complete {
                    self.add_text(start);
                    return Some(Held::Text);
                }
                (&rest[..count], count == 2)
            } else {
                match bytes.get(start + 1) {
                    Some(b'(') => (&rest[..2], false),
                    Some(b'[') => (&rest[..2], true),
                    None if !self.is_complete => {
                        self.add_text(start);
                        return Some(Held::Text);
                    }
                    // Any other character after the backslash is no delimiter.
                    next => {
                        at = start + 1 + usize::from(next.is_some_and(u8::is_ascii));
                        continue;
                    }
                }
            };
            at = start + open.len();
            // It may become code.
            if !self.is_complete && self.is_after_backtick(start) {
                continue;
            }
            let found = if is_display {
                self.display(open, start)
            } else {
                self.inline(open, start)
            };
            match found {
                Found::NotOne => {}
                Found::Formula(content, end) => {
                    self.add_text(start);
                    let formula = self.formula(content, is_display, start..end);
                    self.segments.push(Segment::Formula(formula));
                    self.done = end;
                    at = end;
                }
                Found::Open(content) => {
                    let formula = self.formula(content..text.len(), is_display, start..text.len());
                    if !self.is_complete {
                        self.add_text(start);
                        return Some(if is_display {
                            Held::Display(formula.source)
                        } else {
                            Held::Text
                        });
                    }
                    if is_display && formula.source.contains(['\\', '^', '_', '=']) {
                        self.add_text(start);
                        self.segments.push(Segment::Unclosed(formula));
                        return None;
                    }
                }
            }
        }
        self.add_text(text.len());
        None
    }

    fn add_text(&mut self, end: usize) {
        if self.done < end {
            self.segments.push(Segment::Text(self.done..end));
            self.done = end;
        }
    }

    fn formula(&self, content: Range<usize>, is_display: bool, range: Range<usize>) -> Formula<'a> {
        let content = &self.text[content];
        let quotes = self.structure.quotes(range.start);
        let source = if quotes > 0 && content.contains('\n') {
            let lines = content.split('\n').enumerate();
            let lines = lines.map(|(index, line)| match index {
                0 => line,
                _ => without_quotes(line, quotes),
            });
            Cow::Owned(lines.collect::<Vec<_>>().join("\n").trim().to_owned())
        } else {
            Cow::Borrowed(content.trim())
        };
        Formula {
            source,
            is_display,
            range,
        }
    }

    /// Behind a backtick in the line that has no second one yet.
    fn is_after_backtick(&self, at: usize) -> bool {
        let line = self.text[..at].rfind('\n').map_or(0, |end| end + 1);
        let backtick = self.text[line..at].rfind('`');
        backtick.is_some_and(|backtick| has(&self.structure.code, line + backtick).is_none())
    }

    /// The next place from `from` that is not escaped and where `is_end` holds for the
    /// rest. `None` in code or at `limit`.
    fn find(&self, from: usize, limit: usize, is_end: impl Fn(&str) -> bool) -> Option<usize> {
        let mut at = from;
        while at < limit {
            let rest = &self.text[at..limit];
            at += rest.find(['$', '\\', '`'])?;
            let rest = &self.text[at..limit];
            if let Some(code) = has(&self.structure.code, at) {
                debug_assert!(code.start >= from);
                return None;
            }
            if is_end(rest) && has(&self.structure.opaque, at).is_none() {
                return Some(at);
            }
            let mut characters = rest.chars();
            if characters.next() == Some('\\') {
                at += 1 + characters.next().map_or(0, char::len_utf8);
            } else {
                // All dollars of a run together.
                at += rest.len() - rest.trim_start_matches('$').len();
                at += usize::from(rest.starts_with('`'));
            }
        }
        None
    }

    fn inline(&self, open: &str, start: usize) -> Found {
        let text = self.text;
        let from = start + open.len();
        let line_end = text[from..].find('\n').map(|end| from + end);
        let limit = line_end.unwrap_or(text.len());
        let is_dollar = open == "$";
        if is_dollar && text[from..].starts_with(char::is_whitespace) {
            return Found::NotOne;
        }
        let close = self.find(from, limit, |rest| {
            if is_dollar {
                rest.starts_with('$')
            } else {
                rest.starts_with(r"\)")
            }
        });
        let is_open = !self.is_complete && line_end.is_none() && text.len() - start <= MAX_HELD;
        let Some(close) = close else {
            return if is_open {
                Found::Open(from)
            } else {
                Found::NotOne
            };
        };
        let content = &text[from..close];
        let end = close + open.len();
        // What follows decides, and how its end is written.
        if end == text.len() && is_open {
            return Found::Open(from);
        }
        let is_formula = if is_dollar {
            is_inline_formula(content, &text[..start], &text[end..])
        } else {
            !content.trim().is_empty() && !is_prose(content, 3)
        };
        if is_formula && !self.has_code(from..close) {
            Found::Formula(from..close, end)
        } else {
            Found::NotOne
        }
    }

    fn display(&self, open: &str, start: usize) -> Found {
        let text = self.text;
        let from = start + open.len();
        let blank = blank_line(text, from);
        let limit = blank.unwrap_or(text.len());
        let is_dollar = open == "$$";
        let close = self.find(from, limit, |rest| {
            if is_dollar {
                // Three belong to something else.
                rest.starts_with("$$")
            } else {
                rest.starts_with(r"\]")
            }
        });
        let Some(close) = close else {
            let goes_on = blank.is_none() && !self.has_code(from..limit);
            return if goes_on {
                Found::Open(from)
            } else {
                Found::NotOne
            };
        };
        let (content, end) = (&text[from..close], close + open.len());
        // `$$$` or a link may follow.
        if end == text.len() && !self.is_complete {
            return Found::Open(from);
        }
        let after = &text[end..];
        let is_formula = if is_dollar {
            // "$$ to $$", as for restaurants.
            let is_prose = content.starts_with(' ') && is_prose(content, 2);
            !is_prose && !after.starts_with('$')
        } else {
            // "\[1\]" and "\[text\](address)"
            let is_note = content
                .chars()
                .all(|c| !c.is_alphabetic() && !is_math_sign(c));
            !is_note && !is_prose(content, 3) && !after.starts_with('(')
        };
        if is_formula && !content.trim().is_empty() && !self.has_code(from..close) {
            Found::Formula(from..close, end)
        } else {
            Found::NotOne
        }
    }

    fn has_code(&self, range: Range<usize>) -> bool {
        let mut code = self.structure.code.iter();
        code.any(|code| code.start < range.end && range.start < code.end)
    }
}

fn is_math_sign(c: char) -> bool {
    matches!(c, '+' | '=' | '<' | '>' | '^' | '/' | '\\' | '*')
}

/// Only words, one of them with at least so many small letters.
fn is_prose(content: &str, letters: usize) -> bool {
    let is_part = |c: char| c.is_alphabetic() || matches!(c, ' ' | ',' | '.' | '-' | '–' | '/');
    content.chars().all(is_part)
        && content
            .split(|c: char| !c.is_lowercase())
            .any(|word| word.chars().count() >= letters)
}

/// The start of the first line from `from` on that is blank, also in a quote, after
/// the line `from` is in.
fn blank_line(text: &str, from: usize) -> Option<usize> {
    let mut start = from + text[from..].find('\n')? + 1;
    loop {
        // The last line may go on.
        let end = start + text[start..].find('\n')?;
        if text[start..end]
            .chars()
            .all(|c| c.is_whitespace() || c == '>')
        {
            return Some(start);
        }
        start = end + 1;
    }
}

fn without_quotes(line: &str, count: usize) -> &str {
    let mut line = line;
    for _ in 0..count {
        let Some(rest) = line.trim_start().strip_prefix('>') else {
            break;
        };
        line = rest.strip_prefix(' ').unwrap_or(rest);
    }
    line
}

/// Not a price or a variable of a shell. `latex` is what is between the dollars.
fn is_inline_formula(latex: &str, before: &str, after: &str) -> bool {
    if latex.is_empty() || latex.ends_with(char::is_whitespace) || after.starts_with('$') {
        return false;
    }
    let is_name = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
    let name = latex.find(|c| !is_name(c)).unwrap_or(latex.len());
    // "$HOME:$PATH", but "$n$th" is one.
    let is_variable = name > 1
        && latex.starts_with(|c: char| c.is_ascii_uppercase())
        && latex.ends_with(|c: char| c.is_ascii_punctuation())
        && after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
    let is_braced_variable = latex.starts_with('{') && after.starts_with('{');
    // "3$\times$3" and "H$_2$O" are some.
    let has_command = latex
        .split('\\')
        .skip(1)
        .any(|part| part.starts_with(|c: char| c.is_ascii_alphabetic()));
    let is_latex = has_command || latex.starts_with('_') || latex.contains(['^', '{']);
    let is_price = !is_latex
        && (after.starts_with(|c: char| c.is_ascii_digit())
            || before.ends_with(char::is_alphanumeric));
    // Two cells of a table.
    let is_cell_end = latex.ends_with('|') && latex.matches('|').count() % 2 == 1;
    !is_variable && !is_braced_variable && !is_price && !is_cell_end
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The formulas, displayed ones in brackets.
    fn formulas(text: &str) -> Vec<String> {
        let scan = scan(text, true);
        assert_eq!(scan.held, None);
        let found = scan.segments.iter().filter_map(|segment| match segment {
            Segment::Text(_) => None,
            Segment::Formula(f) if f.is_display => Some(format!("[{}]", f.source)),
            Segment::Formula(f) => Some(f.source.to_string()),
            Segment::Unclosed(f) => Some(format!("open {}", f.source)),
        });
        found.collect()
    }

    #[test]
    fn formulas_are_found() {
        for (text, expected) in [
            // Inline
            ("$x$", vec!["x"]),
            ("so $2x+1$, $\\alpha$.", vec!["2x+1", r"\alpha"]),
            (r"\( x^2 \) and \(y\)", vec!["x^2", "y"]),
            ("$n$th", vec!["n"]),
            ("$AB$", vec!["AB"]),
            ("$X_1,$ and", vec!["X_1,"]),
            (r"3$\times$3 and 5$\times$5", vec![r"\times", r"\times"]),
            ("x$^2$3, H$_2$3", vec!["^2", "_2"]),
            (r"$a\$b$", vec![r"a\$b"]),
            (r"\(a \\) b\)", vec![r"a \\) b"]),
            ("$5-$10 for $x$", vec!["x"]),
            // Displayed
            ("$$x$$", vec!["[x]"]),
            (r"\[ x \]", vec!["[x]"]),
            (r"\[x\]", vec!["[x]"]),
            ("$$\na\n= b\n$$", vec!["[a\n= b]"]),
            ("a $$x$$ b \\[y\\] c", vec!["[x]", "[y]"]),
            (r"$$\text{a \$$$", vec![r"[\text{a \$]"]),
            (r"\[a \\[2pt] b\]", vec![r"[a \\[2pt] b]"]),
            // Where
            ("- $a$\n- $$b$$", vec!["a", "[b]"]),
            ("> $$\n> a\n> + b\n> $$", vec!["[a\n+ b]"]),
            ("> > $$\n> > a\n> > $$", vec!["[a]"]),
            ("# $a$", vec!["a"]),
            (
                "| $a$ | $P(A|B)$ |\n|---|---|\n| $|x|$ | 1 |",
                vec!["a", "P(A|B)", "|x|"],
            ),
            ("**$a$** *$b$*", vec!["a", "b"]),
            ("[$a$](https://a.example)", vec!["a"]),
            ("```\n$a$\n```\n$b$", vec!["b"]),
            ("`a` $b$ `c`", vec!["b"]),
            ("1. a\n\n   $$\n   x\n   $$", vec!["[x]"]),
        ] {
            assert_eq!(formulas(text), expected, "{text}");
        }
    }

    #[test]
    fn other_text_is_not_math() {
        for text in [
            // Prices
            "It costs $5 and $10 with tax",
            "between $5,000-$10,000 or US$5",
            "$5,000–$10,000",
            "$5/$10",
            "US$5 and US$10",
            r"$5\*$6",
            "$5",
            "$1/$2/$3/$4",
            "**$5** vs **$10**",
            "|$5|$10|\n|-|-|\n|$a|$b|",
            "cheap ($) to $$$",
            "from $$ to $$$",
            "$$ to $$",
            // Shells
            "$HOME:$PATH",
            "Set $HOME/$USER now",
            "${HOME}/${USER}",
            // Code
            "`echo $HOME$PATH`",
            "``a ` $x$``",
            "```sh\necho $1 $2$\n```",
            "~~~\n$$x$$\n~~~",
            "    $x$ indented",
            "It costs $5. Use the `$HOME` variable.",
            "$a `b$ c`",
            "$$a\n`b` c$$",
            // Escapes
            r"\$x\$ \\(a\\) \\[b\\]",
            r"\$x$",
            r"\[1\] and \[2, 3\] \[\]",
            r"\[text\](address) \[note\] \(see there\)",
            // Addresses
            "[a](https://a.example/$x$)",
            "<https://a.example/$x$>",
            "[a]: https://a.example/$x$",
            "<a title=\"$x$\">",
            // Not closed, or not on one line
            "$x",
            "$x\ny$",
            r"\(x",
            "$ x$ and $x $",
            "$$\na\n\nb\n$$",
            "> $$\n> a\n>\n> b\n> $$",
            "$$$$",
            "$$",
            "costs $$ (moderate)",
        ] {
            assert_eq!(formulas(text), [""; 0], "{text}");
        }
    }

    #[test]
    fn unclosed_display_formula() {
        assert_eq!(formulas("a\n\n$$\\frac{a}"), [r"open \frac{a}"]);
        assert_eq!(formulas("\\[\nx = 1\n"), ["open x = 1"]);
    }

    #[test]
    fn segments_cover_the_text() {
        let text = "a $x$ b\n\n$$y$$\n\n$5 `$z$` \\(w\\)";
        let mut all = String::new();
        for segment in scan(text, true).segments {
            let (Segment::Text(range)
            | Segment::Formula(Formula { range, .. })
            | Segment::Unclosed(Formula { range, .. })) = segment;
            all.push_str(&text[range]);
        }
        assert_eq!(all, text);
    }

    #[test]
    fn what_is_open_is_held() {
        let held = |text| scan(text, false).held;
        for text in ["a $", "a $x", "a $x$", "a \\", "a \\(x", "a $$"] {
            assert_eq!(held(text), Some(Held::Text), "{text}");
        }
        for (text, source) in [
            (r"$$\sum_{i", r"\sum_{i"),
            ("\\[\na", "a"),
            ("> $$\n> a", "a"),
            ("$$x$$", "x$$"),
        ] {
            assert_eq!(held(text), Some(Held::Display(source.into())), "{text}");
        }
        for text in [
            "a",
            "$x$ ",
            "$x\n",
            "$ x",
            "$$a\n\nb",
            "`$x",
            "$5 and then some more text, which is so long that it cannot be in a formula",
        ] {
            assert_eq!(held(text), None, "{text}");
        }
    }
}
