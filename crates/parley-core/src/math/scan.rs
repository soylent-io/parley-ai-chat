//! Finds LaTeX formulas in Markdown.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};

/// An inline formula may be open for so many bytes until its start is taken for text,
/// while the rest is on its way. Or a price would hold back the rest of its line.
pub(super) const MAX_HELD: usize = 64;
/// The same for `\(`, which is hardly ever anything else.
const MAX_HELD_PARENTHESIS: usize = 256;
/// Without them, words are only text.
const MATH_SIGNS: [char; 9] = ['\\', '^', '_', '{', '}', '=', '+', '<', '>'];
/// Words that are math.
const FUNCTIONS: [&str; 20] = [
    "arg", "cos", "cosh", "cot", "deg", "det", "dim", "exp", "gcd", "inf", "ker", "lim", "log",
    "max", "min", "mod", "sin", "sinh", "sup", "tan",
];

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
/// `\[…\]` displayed. `is_complete`: nothing will follow. `options`: those the Markdown
/// is parsed with.
pub fn scan(text: &str, is_complete: bool, options: Options) -> Scan<'_> {
    let mut scanner = Scanner::new(text, is_complete, options);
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
    /// Lines of tables, also if formulas keep them from being one. Sorted.
    tables: Vec<Range<usize>>,
    /// Quotes and list items, from the outside to the inside.
    containers: Vec<Container>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Container {
    pub range: Range<usize>,
    pub is_quote: bool,
}

pub(super) fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |end| end + 1)
}

fn has(ranges: &[Range<usize>], at: usize) -> Option<&Range<usize>> {
    let after = ranges.partition_point(|range| range.end <= at);
    ranges.get(after).filter(|range| range.start <= at)
}

impl Structure {
    pub fn of(text: &str, options: Options) -> Self {
        let parser = Parser::new_ext(text, options);
        let mut structure = Self {
            tables: table_lines(text),
            ..Self::default()
        };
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
                Event::End(tag) => {
                    let end = ends.pop().unwrap_or(range.start);
                    if matches!(tag, TagEnd::Link | TagEnd::Image) {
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
            Tag::CodeBlock(_)
            | Tag::MetadataBlock(_)
            | Tag::Link {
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

    pub fn is_in_table(&self, at: usize) -> bool {
        has(&self.tables, at).is_some()
    }

    /// The innermost quote or list item here.
    pub fn container(&self, at: usize) -> Option<&Container> {
        self.containers_at(at).next()
    }

    /// From the inside to the outside.
    fn containers_at(&self, at: usize) -> impl Iterator<Item = &Container> {
        let count = self.containers.partition_point(|c| c.range.start <= at);
        let containers = self.containers[..count].iter().rev();
        containers.filter(move |container| container.range.contains(&at))
    }

    fn quotes(&self, at: usize) -> usize {
        self.containers_at(at).filter(|c| c.is_quote).count()
    }

    fn has_code(&self, range: Range<usize>) -> bool {
        let after = self.code.partition_point(|code| code.end <= range.start);
        let code = self.code.get(after);
        code.is_some_and(|code| code.start < range.end)
    }
}

/// Lines that start with a bar, and those around a line like `---|---`.
fn table_lines(text: &str) -> Vec<Range<usize>> {
    let mut tables: Vec<Range<usize>> = Vec::new();
    let mut is_table = false;
    let mut last = 0..0;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let range = start..start + line.len();
        start = range.end;
        let content = line.trim_start_matches([' ', '\t', '>']).trim_end();
        let is_rule = content.contains('|')
            && content.contains('-')
            && content.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '));
        if is_rule && tables.last().is_none_or(|table| table.end <= last.start) {
            tables.push(last);
        }
        // A line without a bar may be a formula that follows the table.
        is_table = is_rule || is_table && content.contains('|');
        if is_table || content.starts_with('|') {
            tables.push(range.clone());
        }
        last = range;
    }
    tables
}

/// The text with other characters in place of its formulas, so that nothing in them is
/// taken for Markdown. Everything keeps its place.
pub(super) fn masked(text: &str, segments: &[Segment<'_>], structure: &Structure) -> String {
    let mut masked = String::with_capacity(text.len());
    for segment in segments {
        let (Segment::Formula(Formula { range, .. }) | Segment::Unclosed(Formula { range, .. })) =
            segment
        else {
            continue;
        };
        let is_closed = matches!(segment, Segment::Formula(_));
        let is_single =
            text[range.clone()].starts_with('$') && !text[range.clone()].starts_with("$$");
        let delimiter = if is_single { 1 } else { 2 };
        let inner = range.start + delimiter..range.end - if is_closed { delimiter } else { 0 };
        masked.push_str(&text[masked.len()..inner.start]);
        let quotes = if text[inner.clone()].contains('\n') {
            structure.quotes(range.start)
        } else {
            0
        };
        for (index, line) in text[inner].split_inclusive('\n').enumerate() {
            let content = match index {
                0 => line,
                _ => without_quotes(line, quotes).trim_start(),
            };
            let end = content.trim_end_matches(['\r', '\n']);
            masked.push_str(&line[..line.len() - content.len()]);
            masked.extend(std::iter::repeat_n('x', end.len()));
            masked.push_str(&content[end.len()..]);
        }
    }
    masked.push_str(&text[masked.len()..]);
    masked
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
    // What was found last, so that many delimiters without an end take no longer.
    /// Without its line break.
    line: Range<usize>,
    /// How far the line was searched for backticks, and the last one.
    backtick: (usize, Option<usize>),
    /// The first blank line after a place.
    blank: Option<(usize, Option<usize>)>,
    /// By the delimiter.
    closes: HashMap<&'static str, Search>,
    /// For tests: how many bytes were looked at.
    #[cfg(test)]
    searched: usize,
}

/// For a closing delimiter.
#[derive(Clone, Copy)]
struct Search {
    from: usize,
    limit: usize,
    /// Where it ended.
    end: usize,
    is_found: bool,
}

impl<'a> Scanner<'a> {
    fn new(text: &'a str, is_complete: bool, options: Options) -> Self {
        Self {
            text,
            is_complete,
            structure: Structure::of(text, options),
            segments: Vec::new(),
            done: 0,
            line: 0..0,
            backtick: (0, None),
            blank: None,
            closes: HashMap::new(),
            #[cfg(test)]
            searched: 0,
        }
    }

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
                    if is_display
                        && formula.source.contains(['\\', '^', '_', '='])
                        && words(&formula.source) == 0
                    {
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
        let quotes = if content.contains('\n') {
            self.structure.quotes(range.start)
        } else {
            0
        };
        let source = if self.structure.is_in_table(range.start) && content.contains(r"\|") {
            // That is how a cell has a bar.
            Cow::Owned(content.trim().replace(r"\|", "|"))
        } else if quotes > 0 {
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

    /// Notes that so much of the text is read.
    #[allow(
        unused_variables,
        clippy::unused_self,
        clippy::needless_pass_by_ref_mut
    )]
    fn count(&mut self, bytes: usize) {
        #[cfg(test)]
        {
            self.searched += bytes;
        }
    }

    /// The line here. Places only go up.
    fn line(&mut self, at: usize) -> Range<usize> {
        if at > self.line.end || self.line.end == 0 {
            let start = self.line.end + line_start(&self.text[self.line.end..], at - self.line.end);
            let end = self.text[at..].find('\n');
            let end = end.map_or(self.text.len(), |end| at + end);
            self.count(end - self.line.end);
            self.line = start..end;
            self.backtick = (start, None);
        }
        self.line.clone()
    }

    /// Behind a backtick in the line that has no second one yet.
    fn is_after_backtick(&mut self, at: usize) -> bool {
        self.line(at);
        let (from, last) = self.backtick;
        let next = self.text[from..at].rfind('`').map(|next| from + next);
        self.count(at - from);
        self.backtick = (at, next.or(last));
        let backtick = self.backtick.1;
        backtick.is_some_and(|backtick| has(&self.structure.code, backtick).is_none())
    }

    /// See [`blank_line`].
    fn blank_line(&mut self, from: usize) -> Option<usize> {
        if let Some((known, blank)) = self.blank
            && known <= from
            && blank.is_none_or(|blank| from < blank)
        {
            return blank;
        }
        let blank = blank_line(self.text, from);
        self.count(blank.unwrap_or(self.text.len()) - from);
        self.blank = Some((from, blank));
        blank
    }

    /// The next place from `from` that is not escaped and where `close` is. `None` in code or at `limit`.
    fn find(&mut self, from: usize, limit: usize, close: &'static str) -> Option<usize> {
        let known = self.closes.get(close).copied();
        let known = known.filter(|k| k.limit == limit && k.from <= from && from <= k.end);
        let search = known.unwrap_or_else(|| {
            let (end, is_found) = self.search(from, limit, close);
            self.count(end - from);
            Search {
                from,
                limit,
                end,
                is_found,
            }
        });
        self.closes.insert(close, search);
        search.is_found.then_some(search.end)
    }

    fn search(&self, from: usize, limit: usize, close: &str) -> (usize, bool) {
        let mut at = from;
        while at < limit {
            let rest = &self.text[at..limit];
            let Some(next) = rest.find(['$', '\\', '`']) else {
                break;
            };
            at += next;
            let rest = &self.text[at..limit];
            if let Some(code) = has(&self.structure.code, at) {
                debug_assert!(code.start >= from);
                return (at, false);
            }
            if rest.starts_with(close) && has(&self.structure.opaque, at).is_none() {
                return (at, true);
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
        (limit, false)
    }

    fn inline(&mut self, open: &str, start: usize) -> Found {
        let text = self.text;
        let from = start + open.len();
        let limit = self.line(start).end;
        let is_dollar = open == "$";
        if is_dollar && text[from..].starts_with(char::is_whitespace) {
            return Found::NotOne;
        }
        let close = self.find(from, limit, if is_dollar { "$" } else { r"\)" });
        let max_held = if is_dollar {
            MAX_HELD
        } else {
            MAX_HELD_PARENTHESIS
        };
        let is_open = !self.is_complete && limit == text.len() && text.len() - start <= max_held;
        let Some(close) = close else {
            return if is_open {
                Found::Open(from)
            } else {
                Found::NotOne
            };
        };
        let content = &text[from..close];
        let end = close + open.len();
        let after = &text[end..];
        // What follows decides, and how its end is written. "$.50-$.75" has a point more.
        let is_undecided = after.is_empty() || after == "." && is_dollar && is_amount(content);
        if is_undecided && is_open {
            return Found::Open(from);
        }
        let is_formula = if is_dollar {
            is_inline_formula(content, &text[..start], after)
        } else {
            !content.trim().is_empty() && !is_prose(content, 3)
        };
        if is_formula && !self.structure.has_code(from..close) {
            Found::Formula(from..close, end)
        } else {
            Found::NotOne
        }
    }

    /// Where the table row or list item ends that a displayed formula cannot leave.
    fn scope(&mut self, start: usize) -> usize {
        let line = self.line(start);
        if self.structure.is_in_table(start) {
            return line.end;
        }
        let mut containers = self.structure.containers_at(start);
        let Some(item) = containers.find(|container| !container.is_quote) else {
            return self.text.len();
        };
        let item = item.range.clone();
        // In a line of its own it may not be indented, and a sign in it may look like the
        // next item.
        let before = &self.text[line.start.max(item.start)..start];
        let is_first = if item.start < line.start {
            before.trim_start_matches([' ', '\t', '>']).is_empty()
        } else {
            let marker = |c: char| c.is_ascii_digit() || " \t-+*.)".contains(c);
            before.trim_start_matches(marker).is_empty()
                && self.text[start + 2..line.end].trim().is_empty()
                && item.end > line.end + 1
        };
        if is_first { self.text.len() } else { item.end }
    }

    /// What is between two "$$" is text: they are price levels, as of restaurants.
    fn is_between_prices(&mut self, content: &str, start: usize) -> bool {
        if !is_beside_text(content) {
            return false;
        }
        let trimmed = content.trim();
        let has_space = content.starts_with(' ');
        let is_text = ends_text(content)
            || has_space && (is_prose(content, 3) || matches!(trimmed, "to" | "or" | "vs" | "is"));
        if is_text {
            return true;
        }
        let least = if trimmed.contains('\n') || has_space && trimmed.starts_with('=') {
            1
        } else if has_space && !self.is_first(start) {
            2
        } else {
            return false;
        };
        words(content) >= least
    }

    /// Nothing but marks of quotes and list items is before it in its line.
    fn is_first(&mut self, start: usize) -> bool {
        let line = self.line(start).start;
        let mark = |c: char| c.is_ascii_digit() || " \t>-+*.)".contains(c);
        self.text[line..start].trim_start_matches(mark).is_empty()
    }

    fn display(&mut self, open: &str, start: usize) -> Found {
        let text = self.text;
        let from = start + open.len();
        let blank = self.blank_line(from);
        let limit = blank.unwrap_or(text.len());
        let scope = self.scope(start);
        let is_in_table = self.structure.is_in_table(start);
        let is_dollar = open == "$$";
        let close = self.find(from, limit, if is_dollar { "$$" } else { r"\]" });
        let Some(close) = close else {
            let goes_on = blank.is_none()
                && text[scope..].trim_start().is_empty()
                && !(is_in_table && (self.is_complete || scope < text.len()))
                && !self.structure.has_code(from..limit)
                && !(is_dollar
                    && (ends_text(&text[from..])
                        || is_beside_text(&text[from..]) && words(&text[from..]) > 2));
            return if goes_on {
                Found::Open(from)
            } else {
                Found::NotOne
            };
        };
        if close >= scope {
            return Found::NotOne;
        }
        let (content, end) = (&text[from..close], close + open.len());
        // `$$$` or a link may follow.
        if end == text.len() && !self.is_complete {
            return Found::Open(from);
        }
        let after = &text[end..];
        let is_formula = if is_dollar {
            !self.is_between_prices(content, start) && !after.starts_with('$')
        } else {
            // "\[1\]" and "\[text\](address)"
            let is_note = content
                .chars()
                .all(|c| !c.is_alphabetic() && !is_math_sign(c));
            // "list\[i\]\[j\]"
            let before = &text[..start];
            let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let is_index = (before.ends_with(is_name)
                || before.ends_with(r"\]") && self.done < start)
                && !content.starts_with(' ')
                && !content.contains(['\\', '^', '_', '{', '=', '\n']);
            !is_note && !is_index && !is_prose(content, 3) && !after.starts_with('(')
        };
        let is_formula = is_formula && !(is_in_table && is_between_cells(content));
        if is_formula && !content.trim().is_empty() && !self.structure.has_code(from..close) {
            Found::Formula(from..close, end)
        } else {
            Found::NotOne
        }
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

/// How many words there are, if there is nothing but text. "= cheap" is text, too.
fn words(content: &str) -> usize {
    let content = content.trim_start();
    let content = content.strip_prefix('=').unwrap_or(content);
    if content.contains(MATH_SIGNS) || has_product(content) {
        return 0;
    }
    content
        .split(|c: char| !c.is_lowercase())
        .filter(|word| word.chars().count() > 2 && !FUNCTIONS.contains(word))
        .count()
}

/// Whether a star means "times": "a * b" and "a*b". Others format text or start a list
/// item.
fn has_product(content: &str) -> bool {
    content.match_indices('*').any(|(at, _)| {
        let before = content[..at].chars().next_back();
        let after = content[at + 1..].chars().next();
        let both = |is: fn(char) -> bool| before.is_some_and(is) && after.is_some_and(is);
        let is_bullet = content[..at].trim_end_matches([' ', '\t']).ends_with('\n');
        !is_bullet && both(char::is_whitespace) || both(char::is_alphanumeric)
    })
}

/// No formula starts so: what is before belongs to other text.
fn ends_text(content: &str) -> bool {
    content.trim_start().starts_with([')', ',', ';', ':'])
}

/// Not on a line of its own, where a formula may have any words.
fn is_beside_text(content: &str) -> bool {
    let (first, more) = content.split_once('\n').unwrap_or((content, ""));
    !first.trim().is_empty() || more.is_empty()
}

/// Two cells of a table have the delimiters.
fn is_between_cells(content: &str) -> bool {
    content.trim_end().ends_with('|') && content.matches('|').count() % 2 == 1
        || content.starts_with(' ')
            && content.trim_start().starts_with('|')
            && (!content.contains('\\') || content.contains('$'))
}

/// "5 to" and ".50-"
fn is_amount(latex: &str) -> bool {
    let digits = latex.strip_prefix('.').unwrap_or(latex);
    digits.starts_with(|c: char| c.is_ascii_digit())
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

pub(super) fn without_quotes(line: &str, count: usize) -> &str {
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
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let name = &latex[..latex.find(|c| !is_name(c)).unwrap_or(latex.len())];
    let is_upper = !name.contains(|c: char| c.is_ascii_lowercase());
    // "$HOME:$PATH" and "$user/$repo", but "$n$th" and "$sin(x)$is" are some.
    let is_variable = name.len() > 1
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && latex
            .ends_with(|c: char| c.is_ascii_punctuation() && (is_upper || !")]}|'!".contains(c)))
        && after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
    let is_braced_variable = latex.starts_with('{') && after.starts_with('{');
    // "3$\times$3" and "H$_2$O" are some.
    let has_command = latex
        .split('\\')
        .skip(1)
        .any(|part| part.starts_with(|c: char| c.is_ascii_alphabetic()));
    let is_latex = has_command || latex.starts_with('_') || latex.contains(['^', '{']);
    // "$100 (in US$)"
    let ends_with_currency = ["US", "AU", "CA", "NZ", "HK", "SG"].iter().any(|currency| {
        let amount = latex.strip_suffix(currency);
        amount.is_some_and(|amount| amount.ends_with([' ', '(', '/']))
    });
    let is_price = !is_latex
        && (after.starts_with(|c: char| c.is_ascii_digit())
            || before.ends_with(char::is_alphanumeric)
            || is_amount(latex)
                && (ends_with_currency
                    || latex.ends_with(|c: char| c.is_ascii_uppercase()) && words(latex) > 0
                    || after.starts_with('.') && is_amount(after)));
    // Two cells of a table.
    let is_cell_end = latex.ends_with('|') && latex.matches('|').count() % 2 == 1;
    !is_variable && !is_braced_variable && !is_price && !is_cell_end
}

#[cfg(test)]
mod tests {
    use super::super::markdown::OPTIONS;
    use super::*;

    fn scan(text: &str, is_complete: bool) -> Scan<'_> {
        super::scan(text, is_complete, OPTIONS)
    }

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
            (r"\[x\]\[y\]", vec!["[x]", "[y]"]),
            (r"so\[x^2\]", vec!["[x^2]"]),
            ("$$ xy $$", vec!["[xy]"]),
            ("so\n- $$ P(rain | cloudy) $$", vec!["[P(rain | cloudy)]"]),
            (r"公式为\[a+b\]", vec!["[a+b]"]),
            (r"is\[ a+b \]", vec!["[a+b]"]),
            ("| a |\n|---|\n| 1 |\n$$\nx^2\n$$", vec!["[x^2]"]),
            ("add $5 mol$ of it", vec!["5 mol"]),
            ("$$ sin(x)\ncos(y) $$", vec!["[sin(x)\ncos(y)]"]),
            ("$$= 2x + 3$$", vec!["[= 2x + 3]"]),
            ("$$\nspeed\n$$", vec!["[speed]"]),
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
            // A sign is no list item
            ("1. a:\n$$\nx\n- y\n$$", vec!["[x\n- y]"]),
            ("1. a:\n   $$x\n- y$$", vec!["[x\n- y]"]),
            ("- $$\n  x\n  - y\n  $$", vec!["[x\n  - y]"]),
            ("| $$P(A|B)$$ | $$|x|$$ |\n|-|-|", vec!["[P(A|B)]", "[|x|]"]),
            (r"| $\|v\|$ |", vec!["|v|"]),
            (r"| $$ |x| = \sqrt{x^2} $$ |", vec![r"[|x| = \sqrt{x^2}]"]),
            (r"| $$ | $\alpha$ | $$ |", vec![r"\alpha"]),
            ("so $$ length * width $$", vec!["[length * width]"]),
            (r"$\|v\|$", vec![r"\|v\|"]),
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
            "from $$ to $$",
            "| Joe's | $$ | Italian |\n| Anna's | $$ | French |",
            "a | b\n--|--\nJoe's | $$ x\nAnna's | $$ y",
            "| $$ | $$ |\n|---|---|\n| $$ |x| $$ |",
            "| $$ - low | $$ - mid |",
            "- Joe's ($$): Italian\n- Anna's ($$): French",
            "- Joe's ($$): a = b\n- Anna's ($$): c = d",
            "- Joe's ($$): a = b\n- Anna's",
            "- $$\n- $$",
            "1. $$ x\n2. $$ y",
            "Joe's – $$ – Italian\nAnna's – $$ – French",
            "**Joe's** – $$ – Italian\n**Anna's** – $$ – French",
            "Joe's – $$ – *Italian*\nAnna's – $$ – *French*",
            "Most are $$ – moderate:\n* Joe's $$ – Italian\n  * Anna's $$ – French",
            "Joe's: $$ (Italian), Anna's: $$ (French)",
            "Joe's ($$), Anna's ($$)",
            "$ = cheap, $$ = moderate",
            "$$ = moderate\n$$ = the same",
            "It costs $100 (in US$)",
            "$5 (about A$)",
            "$.50-$.75",
            // Shells
            "$HOME:$PATH",
            "Set $HOME/$USER now",
            "${HOME}/${USER}",
            "$user/$repo",
            "https:/$host:$port/$user_1/$repo",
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
            r"arr\[i\] and arr\[i+1\]\[j\]",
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

    /// How long the text is does not change how often each part of it is read.
    #[test]
    fn many_open_delimiters_take_linear_time() {
        for (part, end) in [
            (r"\(", ""),
            (r"\(", "\n"),
            (r"\(x ", ""),
            (r"\[", "\n\nend"),
            ("\\[\n", "\n\nend"),
            (r"\[x ", r"\](a)"),
            (r"\( \[ ", "\n\nend"),
            ("$5 ", ""),
            ("$$ a ", "\n\nend"),
            (r"` \(", ""),
            ("- \\[ a\n", ""),
            ("| \\[ a |\n", ""),
        ] {
            let text = part.repeat(50_000 / part.len()) + end;
            for is_complete in [true, false] {
                let mut scanner = Scanner::new(&text, is_complete, OPTIONS);
                scanner.run();
                let times = scanner.searched / text.len();
                assert!(times <= 8, "{part:?} {is_complete}: {times} times");
            }
        }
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
            ("$$\ntotal distance travelled", "total distance travelled"),
        ] {
            assert_eq!(held(text), Some(Held::Display(source.into())), "{text}");
        }
        for text in [
            "a",
            "$x$ ",
            "$x\n",
            "$ x",
            "$$a\n\nb",
            "Joe's – $$ – Italian food, near",
            "`$x",
            "$5 and then some more text, which is so long that it cannot be in a formula",
        ] {
            assert_eq!(held(text), None, "{text}");
        }
    }
}
