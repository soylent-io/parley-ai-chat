//! The LaTeX that formulas may have.
//!
//! mitex converts what it does not understand to something else without a hint, such
//! as `\cfrac[l]{a}{b}`. So [`canonical`] knows the commands and the forms of their
//! arguments, writes each in one way that mitex converts well, and refuses the rest.

use std::fmt::{self, Write as _};

use mitex_spec::{ArgShape, CommandSpecItem};
use mitex_spec_gen::DEFAULT_SPEC;

const MAX_DEPTH: usize = 100;

/// Commands with one argument.
const ONE: [&str; 62] = [
    "acute",
    "bar",
    "bcancel",
    "bm",
    "bold",
    "boldsymbol",
    "boxed",
    "bra",
    "braket",
    "breve",
    "cancel",
    "check",
    "ddddot",
    "dddot",
    "ddot",
    "dot",
    "grave",
    "hat",
    "hphantom",
    "ket",
    "mathbb",
    "mathbf",
    "mathbin",
    "mathcal",
    "mathclose",
    "mathfrak",
    "mathit",
    "mathnormal",
    "mathop",
    "mathopen",
    "mathord",
    "mathrel",
    "mathring",
    "mathrm",
    "mathsf",
    "mathtt",
    "operatorname",
    "operatorname*",
    "overbrace",
    "overbracket",
    "overleftarrow",
    "overleftrightarrow",
    "overline",
    "overrightarrow",
    "phantom",
    "pmb",
    "pmod",
    "pod",
    "tilde",
    "underbrace",
    "underbracket",
    "underline",
    "vec",
    "vphantom",
    "widehat",
    "widetilde",
    "xcancel",
    "xleftarrow",
    "xLeftarrow",
    "xleftrightarrow",
    "xrightarrow",
    "xRightarrow",
];

const TWO: [&str; 10] = [
    "binom", "cfrac", "dbinom", "dfrac", "frac", "overset", "stackrel", "tbinom", "tfrac",
    "underset",
];

/// Names mitex does not know, or knows as something else.
const ALIASES: [(&str, &str); 7] = [
    ("emph", "textit"),
    ("hbox", "text"),
    ("hdots", "ldots"),
    ("mathbbm", "mathbb"),
    ("mathds", "mathbb"),
    ("mathscr", "mathcal"),
    ("mbox", "text"),
];

const TEXT: [&str; 9] = [
    "text",
    "textbf",
    "textit",
    "textmd",
    "textnormal",
    "textrm",
    "textsf",
    "texttt",
    "textup",
];

/// They change nothing here.
const IGNORED: [&str; 8] = [
    "allowbreak",
    "displaylimits",
    "mathstrut",
    "nobreak",
    "nonumber",
    "notag",
    "relax",
    "strut",
];

/// For the rest of the group.
const SWITCHES: [&str; 11] = [
    "bf",
    "cal",
    "displaystyle",
    "frak",
    "it",
    "rm",
    "scriptscriptstyle",
    "scriptstyle",
    "sf",
    "textstyle",
    "tt",
];

const BIG: [&str; 16] = [
    "big", "Big", "bigg", "Bigg", "bigl", "Bigl", "biggl", "Biggl", "bigm", "Bigm", "biggm",
    "Biggm", "bigr", "Bigr", "biggr", "Biggr",
];

const DELIMITERS: [&str; 30] = [
    "{",
    "}",
    "|",
    "backslash",
    "downarrow",
    "Downarrow",
    "langle",
    "lbrace",
    "lbrack",
    "lceil",
    "lfloor",
    "lgroup",
    "llcorner",
    "lrcorner",
    "lvert",
    "lVert",
    "rangle",
    "rbrace",
    "rbrack",
    "rceil",
    "rfloor",
    "rgroup",
    "rvert",
    "rVert",
    "ulcorner",
    "uparrow",
    "Uparrow",
    "urcorner",
    "vert",
    "Vert",
];

/// The same in LaTeX and Typst.
const COLORS: [&str; 12] = [
    "black", "blue", "gray", "green", "lime", "olive", "orange", "purple", "red", "teal", "white",
    "yellow",
];

/// The formula in the form that mitex converts well; `None` if there is something
/// unknown.
pub fn canonical(latex: &str) -> Option<String> {
    let mut parser = Parser {
        rest: latex,
        depth: 0,
        is_in_matrix: false,
        is_in_fence: false,
        is_in_script: false,
    };
    let rows = parser.rows()?;
    if !parser.rest.is_empty() {
        return None;
    }
    match &rows[..] {
        [row] if row.len() == 1 => Some(row[0].clone()),
        _ => Some(aligned(&rows, true)),
    }
}

type Row = Vec<String>;

struct Parser<'a> {
    rest: &'a str,
    depth: usize,
    is_in_matrix: bool,
    is_in_fence: bool,
    is_in_script: bool,
}

/// A symbol, a group or a command with its arguments.
struct Atom {
    latex: String,
    /// A group that ends with a script.
    ends_with_script: bool,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }

    fn eat(&mut self, text: &str) -> bool {
        let rest = self.rest.strip_prefix(text);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn expect(&mut self, text: &str) -> Option<()> {
        self.eat(text).then_some(())
    }

    fn skip_space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    /// The name of the command that follows, and what is after it.
    fn command(&self) -> Option<(&'a str, &'a str)> {
        let rest = self.rest.strip_prefix('\\')?;
        let letters = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let first = rest.chars().next()?;
        Some(rest.split_at(letters.max(first.len_utf8())))
    }

    /// `{…}` as it is, without braces inside.
    fn raw_argument(&mut self) -> Option<&'a str> {
        self.skip_space();
        self.expect("{")?;
        let (argument, rest) = self.rest.split_once('}')?;
        self.rest = rest;
        (!argument.contains(['{', '\\'])).then(|| argument.trim())
    }

    fn nested<T>(&mut self, parse: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        self.depth += 1;
        let parsed = (self.depth <= MAX_DEPTH).then(|| parse(self)).flatten();
        self.depth -= 1;
        parsed
    }

    /// Up to the end of the group, cell or environment, or to `stop`.
    fn list(&mut self, stop: Option<char>) -> Option<Atom> {
        self.nested(|parser| parser.list_inside(stop))
    }

    fn list_inside(&mut self, stop: Option<char>) -> Option<Atom> {
        let mut latex = String::new();
        let mut ends_with_script = false;
        loop {
            self.skip_space();
            let Some(next) = self.peek() else { break };
            if matches!(next, '}' | '&') || Some(next) == stop {
                break;
            }
            if let Some((name, rest)) = self.command() {
                let fraction = match name {
                    "\\" | "end" | "right" => break,
                    "over" => Some("frac"),
                    "choose" => Some("binom"),
                    _ => None,
                };
                if let Some(fraction) = fraction {
                    self.rest = rest;
                    let below = self.list(stop)?.latex;
                    latex = format!("\\{fraction}{{{latex}}}{{{below}}} ");
                    ends_with_script = false;
                    break;
                }
                let is_color = name == "color";
                if is_color || SWITCHES.contains(&name) {
                    self.rest = rest;
                    let start = if is_color {
                        format!("\\textcolor{{{}}}{{", self.color()?)
                    } else {
                        format!("{{\\{name} ")
                    };
                    let changed = self.list(stop)?.latex;
                    push(&mut latex, format_args!("{start}{changed}}} "));
                    ends_with_script = false;
                    break;
                }
            }
            if next == '%' {
                // A comment, but not in "20%".
                if !latex.trim_end().ends_with(|c: char| c.is_ascii_digit()) {
                    return None;
                }
                self.eat("%");
                latex += "\\% ";
                continue;
            }
            let atom = self.atom()?;
            let has_scripts = self.scripts(&atom, &mut latex)?;
            ends_with_script = has_scripts;
        }
        Some(Atom {
            latex,
            ends_with_script,
        })
    }

    /// Writes the atom and its scripts: first the primes, or Typst would add them to
    /// the subscript. After a text, it would leave them out.
    fn scripts(&mut self, atom: &Atom, latex: &mut String) -> Option<bool> {
        let mut base = atom.latex.clone();
        let (mut primes, mut below, mut above) = (0, None, None);
        loop {
            self.skip_space();
            if self.eat("'") {
                primes += 1;
            } else if self.eat("_") {
                let script = self.script()?;
                if below.replace(script).is_some() {
                    return None;
                }
            } else if self.eat("^") {
                let script = self.script()?;
                if above.replace(script).is_some() {
                    return None;
                }
            } else if let Some((name @ ("limits" | "nolimits"), rest)) = self.command() {
                if primes > 0 || below.is_some() || above.is_some() {
                    return None;
                }
                self.rest = rest;
                push(&mut base, format_args!("\\{name} "));
            } else {
                break;
            }
        }
        let has_scripts = primes > 0 || below.is_some() || above.is_some();
        if has_scripts && atom.ends_with_script {
            // Or they would belong to the last symbol of the group.
            base = format!("\\mathord{{{base}}} ");
        }
        *latex += &base;
        if primes > 0 && base.contains("\\text") {
            let above = above.get_or_insert_default();
            above.insert_str(0, &"\\prime ".repeat(primes));
        } else {
            *latex += &"'".repeat(primes);
        }
        for (mark, script) in [('_', below), ('^', above)] {
            if let Some(script) = script {
                push(latex, format_args!("{mark}{{{script}}}"));
            }
        }
        if has_scripts {
            latex.push(' ');
        }
        Some(has_scripts)
    }

    /// Of a symbol, or above or below one.
    fn script(&mut self) -> Option<String> {
        let was_in_script = std::mem::replace(&mut self.is_in_script, true);
        let script = self.group_or_symbol();
        self.is_in_script = was_in_script;
        script
    }

    fn group_or_symbol(&mut self) -> Option<String> {
        self.skip_space();
        if self.eat("{") {
            return self.rest_of_group();
        }
        match self.peek()? {
            '}' | '&' | '_' | '^' | '\'' | '%' => None,
            _ => Some(self.atom()?.latex),
        }
    }

    /// Of a command: `[` and `*` would be forms of it that are not known here.
    fn argument(&mut self) -> Option<String> {
        self.skip_space();
        match self.peek()? {
            '[' | '*' => None,
            _ => self.group_or_symbol(),
        }
    }

    fn rest_of_group(&mut self) -> Option<String> {
        let list = self.list(None)?;
        self.expect("}")?;
        Some(list.latex)
    }

    fn atom(&mut self) -> Option<Atom> {
        let next = self.peek()?;
        let mut ends_with_script = false;
        let latex = match next {
            '{' => {
                self.eat("{");
                let list = self.list(None)?;
                self.expect("}")?;
                ends_with_script = list.ends_with_script;
                format!("{{{}}} ", list.latex)
            }
            // Of nothing.
            '_' | '^' | '\'' => "{}".to_owned(),
            '\\' => self.nested(Self::command_with_arguments)?,
            '$' | '#' | '`' | '%' => return None,
            c if c.is_control() => return None,
            c => {
                self.rest = &self.rest[c.len_utf8()..];
                match c {
                    '~' => "\\ ".to_owned(),
                    '"' => "” ".to_owned(),
                    // With a space, or Typst has a meaning for some pairs.
                    c => format!("{c} "),
                }
            }
        };
        Some(Atom {
            latex,
            ends_with_script,
        })
    }

    fn command_with_arguments(&mut self) -> Option<String> {
        let (name, rest) = self.command()?;
        self.rest = rest;
        let name = ALIASES
            .iter()
            .find(|(alias, _)| *alias == name)
            .map_or(name, |(_, name)| *name);
        if TEXT.contains(&name) {
            return self.text(name);
        }
        if IGNORED.contains(&name) {
            return Some(String::new());
        }
        if BIG.contains(&name) {
            let delimiter = self.delimiter()?;
            return Some(match delimiter.as_str() {
                "." => String::new(),
                delimiter => format!("\\{name}{delimiter} "),
            });
        }
        let has_star = matches!(name, "operatorname" | "hspace" | "tag") && self.eat("*");
        match name {
            "left" => self.fence(),
            "begin" => self.environment(),
            "middle" if self.is_in_fence => Some(format!("\\middle{} ", self.delimiter()?)),
            "sqrt" => self.root(),
            "operatorname" if has_star => Some(format!("\\operatorname*{{{}}} ", self.argument()?)),
            "hspace" | "mspace" => {
                let length = self.raw_argument()?;
                space(length)
            }
            "enspace" => space("0.5em"),
            "kern" | "mkern" | "hskip" | "mskip" => {
                self.skip_space();
                let is_part = |c: char| c.is_ascii_digit() || matches!(c, '-' | '.');
                let number = self.rest.find(|c| !is_part(c))?;
                let length = self.rest.get(..number + 2)?;
                self.rest = &self.rest[length.len()..];
                space(length)
            }
            "label" => self.raw_argument().map(|_| String::new()),
            "tag" => {
                let tag = self.text("text")?;
                Some(if has_star {
                    format!("\\qquad {tag}")
                } else {
                    format!("\\qquad \\text{{(}}{tag}\\text{{)}} ")
                })
            }
            "textcolor" => {
                let color = self.color()?;
                Some(format!("\\textcolor{{{color}}}{{{}}} ", self.argument()?))
            }
            "substack" => self.substack(),
            "not" => Some(match self.argument()?.as_str() {
                "= " => "\\neq ".to_owned(),
                "\\in " => "\\notin ".to_owned(),
                symbol => format!("\\not{{{symbol}}} "),
            }),
            _ if ONE.contains(&name) => Some(format!("\\{name}{{{}}} ", self.argument()?)),
            "overset" | "underset" | "stackrel" => {
                self.skip_space();
                let (script, symbol) = (self.script()?, self.argument()?);
                Some(format!("\\{name}{{{script}}}{{{symbol}}} "))
            }
            _ if TWO.contains(&name) => {
                let (first, second) = (self.argument()?, self.argument()?);
                Some(format!("\\{name}{{{first}}}{{{second}}} "))
            }
            _ => symbol(name),
        }
    }

    fn root(&mut self) -> Option<String> {
        self.skip_space();
        let index = if self.eat("[") {
            let index = self.list(Some(']'))?;
            self.expect("]")?;
            format!("[{{{}}}]", index.latex)
        } else {
            String::new()
        };
        Some(format!("\\sqrt{index}{{{}}} ", self.argument()?))
    }

    fn color(&mut self) -> Option<&'a str> {
        let color = self.raw_argument()?;
        COLORS.contains(&color).then_some(color)
    }

    fn delimiter(&mut self) -> Option<String> {
        self.skip_space();
        if let Some((name, rest)) = self.command() {
            self.rest = rest;
            return DELIMITERS.contains(&name).then(|| format!("\\{name} "));
        }
        let delimiter = self.peek()?;
        self.rest = &self.rest[delimiter.len_utf8()..];
        match delimiter {
            '<' => Some("\\langle ".to_owned()),
            '>' => Some("\\rangle ".to_owned()),
            '(' | ')' | '[' | ']' | '|' | '/' | '.' => Some(delimiter.to_string()),
            _ => None,
        }
    }

    fn fence(&mut self) -> Option<String> {
        let left = self.delimiter()?;
        let was_in_fence = std::mem::replace(&mut self.is_in_fence, true);
        let content = self.list(None)?.latex;
        self.is_in_fence = was_in_fence;
        self.expect("\\right")?;
        // Not `\rightarrow`.
        if self.peek()?.is_ascii_alphabetic() {
            return None;
        }
        let right = self.delimiter()?;
        Some(format!("\\left{left} {content}\\right{right} "))
    }

    /// Cells up to the end of the environment, group or formula, without an empty
    /// last row.
    fn rows(&mut self) -> Option<Vec<Row>> {
        let mut rows = vec![Vec::new()];
        loop {
            let cell = self.list(None)?.latex;
            rows.last_mut()?.push(cell);
            if self.eat("&") {
                continue;
            }
            if !self.eat("\\\\") {
                break;
            }
            self.eat("*");
            let option = self.rest.trim_start().strip_prefix('[');
            if let Some((option, rest)) = option.and_then(|rest| rest.split_once(']')) {
                let unit = option.trim_start_matches(|c: char| "-. 0123456789".contains(c));
                if is_length(option) {
                    self.rest = rest;
                } else if unit.len() < option.len() && unit.trim_end().len() == 2 {
                    // "2pc"
                    return None;
                }
            }
            rows.push(Vec::new());
        }
        if rows.len() > 1 && rows.last()?[..] == [""] {
            rows.pop();
        }
        Some(rows)
    }

    fn substack(&mut self) -> Option<String> {
        self.skip_space();
        self.expect("{")?;
        let rows = self.rows()?;
        self.expect("}")?;
        if rows.iter().any(|row| row.len() > 1) {
            return None;
        }
        // Elsewhere the rows would be lost, or be those of the formula.
        Some(if self.is_in_script && !self.is_in_matrix {
            format!("\\substack{{{}}} ", rows.concat().join("\\\\ "))
        } else {
            matrix("matrix", &rows)
        })
    }

    fn environment(&mut self) -> Option<String> {
        let name = self.raw_argument()?;
        if matches!(
            name,
            "aligned" | "alignedat" | "array" | "gathered" | "split" | "subarray"
        ) {
            // Where it is beside other text.
            let _ = self.eat("[t]") || self.eat("[b]") || self.eat("[c]");
        }
        let mut columns = None;
        match name {
            "array" | "subarray" => {
                let argument = self.raw_argument()?;
                let is_known = |c| matches!(c, 'l' | 'c' | 'r' | '|' | ' ');
                if !argument.chars().all(is_known) {
                    return None;
                }
                columns = Some(argument);
            }
            "alignat" | "alignat*" | "alignedat" => {
                self.raw_argument()?;
            }
            _ => {}
        }
        let is_matrix = columns.is_some() || name.ends_with("matrix");
        let was_in_matrix = std::mem::replace(&mut self.is_in_matrix, is_matrix);
        let was_in_fence = std::mem::replace(&mut self.is_in_fence, false);
        let was_in_script = std::mem::replace(&mut self.is_in_script, false);
        let rows = self.rows()?;
        self.is_in_script = was_in_script;
        self.is_in_matrix = was_in_matrix;
        self.is_in_fence = was_in_fence;
        self.expect("\\end")?;
        if self.raw_argument()? != name {
            return None;
        }
        match name {
            "matrix" | "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix"
            | "smallmatrix" => Some(matrix(name, &rows)),
            "array" | "subarray" => array(columns?, &rows),
            "cases" | "rcases" => cases(name, &rows, ""),
            "dcases" => cases("cases", &rows, "\\displaystyle "),
            "align" | "align*" | "aligned" | "split" => Some(aligned(&rows, true)),
            "alignat" | "alignat*" | "alignedat" => Some(aligned(&rows, false)),
            "gather" | "gather*" | "gathered" | "equation" | "equation*" => {
                let is_plain = rows.iter().all(|row| row.len() == 1);
                is_plain.then(|| aligned(&rows, false))
            }
            _ => None,
        }
    }

    /// `{…}` of a text command. What is not text is written between texts.
    fn text(&mut self, command: &str) -> Option<String> {
        self.skip_space();
        self.expect("{")?;
        let mut latex = String::new();
        let mut text = String::new();
        self.text_inside(command, &mut latex, &mut text)?;
        end_text(command, &mut latex, &mut text);
        Some(latex)
    }

    /// Up to and with `}`.
    fn text_inside(&mut self, command: &str, latex: &mut String, text: &mut String) -> Option<()> {
        loop {
            if let Some((name, rest)) = self.command() {
                self.rest = rest;
                let name = ALIASES
                    .iter()
                    .find(|(alias, _)| *alias == name)
                    .map_or(name, |(_, name)| *name);
                match name {
                    "_" | "#" => text.push_str(name),
                    " " | "\n" => text.push(' '),
                    "dots" | "ldots" | "textellipsis" => text.push('…'),
                    _ => {
                        end_text(command, latex, text);
                        *latex += &if TEXT.contains(&name) {
                            self.nested(|parser| parser.text(name))?
                        } else {
                            symbol(name)?
                        };
                    }
                }
                continue;
            }
            let next = self.peek()?;
            self.rest = &self.rest[next.len_utf8()..];
            match next {
                '}' => return Some(()),
                '{' => self.nested(|parser| parser.text_inside(command, latex, text))?,
                '$' => {
                    end_text(command, latex, text);
                    let math = self.list(Some('$'))?.latex;
                    self.expect("$")?;
                    push(latex, format_args!("{{\\textstyle {math}}} "));
                }
                '%' => {
                    if !text.ends_with(|c: char| c.is_ascii_digit()) {
                        return None;
                    }
                    end_text(command, latex, text);
                    latex.push_str("\\% ");
                }
                // mitex would end a cell there.
                '&' => {
                    end_text(command, latex, text);
                    latex.push_str("\\& ");
                }
                '~' => text.push('\u{a0}'),
                '`' => text.push(if self.eat("`") { '“' } else { '‘' }),
                '\'' => text.push(if self.eat("'") { '”' } else { '’' }),
                '"' => text.push('”'),
                c if c.is_whitespace() => {
                    self.skip_space();
                    text.push(' ');
                }
                c if c.is_control() => return None,
                c => text.push(c),
            }
        }
    }
}

fn push(latex: &mut String, part: fmt::Arguments<'_>) {
    // A `String` takes everything.
    _ = latex.write_fmt(part);
}

fn end_text(command: &str, latex: &mut String, text: &mut String) {
    if !text.is_empty() {
        push(latex, format_args!("\\{command}{{{text}}} "));
        text.clear();
    }
}

/// A command without arguments that mitex knows.
fn symbol(name: &str) -> Option<String> {
    if name.starts_with(char::is_whitespace) {
        return Some("\\ ".to_owned());
    }
    let is_mark = !name.starts_with(|c: char| c.is_ascii_alphabetic());
    if is_mark
        && !matches!(
            name,
            "," | ":" | ";" | ">" | "!" | "|" | "{" | "}" | "#" | "$" | "%" | "&" | "_"
        )
    {
        return None;
    }
    // They are not what their names say.
    if matches!(name, "Right" | "newline" | "textwidth") {
        return None;
    }
    let CommandSpecItem::Cmd(command) = DEFAULT_SPEC.get(name)? else {
        return None;
    };
    let has_arguments = !matches!(
        &command.args,
        ArgShape::Right {
            pattern: mitex_spec::ArgPattern::None
        }
    );
    // Without a meaning, mitex leaves it out.
    let is_left_out = command.alias.as_deref() == Some("");
    (!has_arguments && !is_left_out).then(|| format!("\\{name} "))
}

fn space(length: &str) -> Option<String> {
    let length = length.replace(' ', "");
    is_length(&length).then(|| format!("\\hspace{{{length}}} "))
}

/// "-1.5em", as `tex-length` in `standard.typ` reads it.
fn is_length(text: &str) -> bool {
    let text = text.replace(' ', "");
    let units = ["pt", "mm", "cm", "in", "em", "ex", "mu"];
    let Some(number) = units.iter().find_map(|unit| text.strip_suffix(unit)) else {
        return false;
    };
    let number = number.strip_prefix('-').unwrap_or(number);
    let (whole, part) = number.split_once('.').unwrap_or((number, "0"));
    let is_digits = |text: &str| text.len() <= 3 && text.bytes().all(|b| b.is_ascii_digit());
    is_digits(whole) && is_digits(part) && !part.is_empty() && !number.is_empty()
}

fn environment(name: &str, content: &str) -> String {
    format!("\\begin{{{name}}} {content}\\end{{{name}}} ")
}

/// Not empty: mitex would leave the cell out.
fn filled(cell: &str) -> &str {
    if cell.is_empty() { "{} " } else { cell }
}

fn matrix_rows(rows: &[Row]) -> String {
    let rows = rows.iter().map(|row| {
        let cells: Vec<_> = row.iter().map(|cell| filled(cell)).collect();
        cells.join("& ")
    });
    rows.collect::<Vec<_>>().join("\\\\ ")
}

fn matrix(name: &str, rows: &[Row]) -> String {
    environment(name, &matrix_rows(rows))
}

fn array(columns: &str, rows: &[Row]) -> Option<String> {
    let count = columns.chars().filter(char::is_ascii_alphabetic).count();
    if count == 0 || rows.iter().any(|row| row.len() > count) {
        return None;
    }
    // The end of the row, or mitex writes one row as many.
    let end = if rows.len() == 1 { "\\\\ " } else { "" };
    let rows = matrix_rows(rows);
    Some(format!(
        "\\begin{{array}}{{{columns}}} {rows}{end}\\end{{array}} "
    ))
}

/// Two columns, both from the left: Typst aligns every other one to the right.
fn cases(name: &str, rows: &[Row], style: &str) -> Option<String> {
    let rows = rows.iter().map(|row| match &row[..] {
        [value] => Some(format!("& {{{style}{value}}} ")),
        [value, condition] => Some(format!(
            "& {{{style}{value}}} & & \\quad {{{style}{condition}}} "
        )),
        _ => None,
    });
    let rows: Option<Vec<_>> = rows.collect();
    Some(environment(name, &rows?.join("\\\\ ")))
}

/// Pairs of columns, with a gap between the pairs.
fn aligned(rows: &[Row], has_gaps: bool) -> String {
    let rows = rows.iter().map(|row| {
        let mut latex = String::new();
        for (index, cell) in row.iter().enumerate() {
            if index > 0 {
                latex += "& ";
                if has_gaps && index % 2 == 0 {
                    latex += "\\qquad ";
                }
            }
            latex += cell;
        }
        latex
    });
    environment("aligned", &rows.collect::<Vec<_>>().join("\\\\ "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_form_is_written_in_one_way() {
        for (latex, expected) in [
            ("x_i'", "x '_{i } "),
            (r"x_{ij}''^2", "x ''_{i j }^{2 } "),
            (r"\frac12", r"\frac{1 }{2 } "),
            (r"\sqrt[3] x", r"\sqrt[{3 }]{x } "),
            (r"{a \over b}", r"{\frac{a }{b } } "),
            (r"\sum\limits_{i}^n", r"\sum \limits _{i }^{n } "),
            (
                r"\left<x\middle|y\right>",
                r"\left\langle  x \middle| y \right\rangle  ",
            ),
            (r"\big. x \Bigr)", r"x \Bigr) "),
            (r"\text{a}''_i^2", r"\text{a} _{i }^{\prime \prime 2 } "),
            (r"{y'}^2", r"\mathord{{y ' } } ^{2 } "),
            (r"\hspace{1 em}", r"\hspace{1em} "),
            (r"a \\[1 em] b", r"\begin{aligned} a \\ b \end{aligned} "),
            (
                r"\begin{bmatrix}[b] \end{bmatrix}",
                r"\begin{bmatrix} [ b ] \end{bmatrix} ",
            ),
            (r"x_{\substack{a \\ b}}", r"x _{\substack{a \\ b } } "),
            (r"\substack{a \\ b}", r"\begin{matrix} a \\ b \end{matrix} "),
            (r"\not= \not\in \not<", r"\neq \notin \not{< } "),
            (r"20% x", r"2 0 \% x "),
            (r"a \\[1em] b \\*", r"\begin{aligned} a \\ b \end{aligned} "),
            (
                r"\begin{align*} x &= 1 & y &= 2 \end{align*}",
                r"\begin{aligned} x & = 1 & \qquad y & = 2 \end{aligned} ",
            ),
            (
                r"\begin{array}[t]{r|l} 1 & \end{array}",
                r"\begin{array}{r|l} 1 & {} \\ \end{array} ",
            ),
            (
                r"\begin{cases} a & b \\ c \end{cases}",
                r"\begin{cases} & {a } & & \quad {b } \\ & {c } \end{cases} ",
            ),
            (r"\kern-1.5em\mskip 3mu", r"\hspace{-1.5em} \hspace{3mu} "),
            (r"x \tag{1}", r"x \qquad \text{(}\text{1} \text{)} "),
            (r"\label{eq:1} x \notag", "x "),
            (r"\color{red} x", r"\textcolor{red}{x } "),
            (
                r"\text{R\&D 5\% $x$}",
                r"\text{R} \& \text{D 5} \% \text{ } {\textstyle x } ",
            ),
            (r"\mbox{don't~``a''}", "\\text{don’t\u{a0}“a”} "),
            (r"\textbf{a \textit{b}}", r"\textbf{a } \textit{b} "),
        ] {
            assert_eq!(canonical(latex).as_deref(), Some(expected), "{latex}");
        }
    }

    #[test]
    fn other_forms_are_refused() {
        for latex in [
            r"\cfrac[l]{a}{b}",
            r"\xrightarrow[a]{b}",
            r"\frac *{a}{b}",
            r"\operatorname *{a}",
            r"\frac{a}",
            r"x_a_b",
            r"{a \\ b}",
            r"\boxed{a \\ b}",
            r"{a \atop b}",
            r"{a & b}",
            r"a } b",
            r"{ a",
            r"\left( a",
            r"a \right)",
            r"a \middle| b",
            r"\left( a \rightarrow",
            r"\hspace{1pc}",
            r"\kern 1",
            r"\kern1é",
            r"\color{#ff0000} x",
            r"\textcolor{mauve}{x}",
            r"\text{a % b}",
            r"\text{a",
            r"x % y",
            r"\begin{array}{c|p} a \end{array}",
            r"\begin{array}{c} a & b \end{array}",
            r"\begin{array}{c} \hline a \end{array}",
            r"a \\[2pc] b",
            r"\begin{matrix} a \cr b \end{matrix}",
            r"\begin{pmatrix*}[r] a \end{pmatrix*}",
            r"\begin{cases} a & b & c \end{cases}",
            r"\begin{matrix} a \end{pmatrix}",
            r"\begin{itemize} \item a \end{itemize}",
            r"\caption{a}",
            r"\section{a}",
            r"\let\a b",
            r"\",
        ] {
            assert_eq!(canonical(latex), None, "{latex}");
        }
    }

    #[test]
    fn known_commands_are_those_of_mitex() {
        let two = TWO.into_iter().chain(["textcolor"]);
        let one = ONE.into_iter().chain(BIG).chain(TEXT).map(|name| (name, 1));
        for (name, count) in one.chain(two.map(|name| (name, 2))) {
            let Some(CommandSpecItem::Cmd(command)) = DEFAULT_SPEC.get(name) else {
                panic!("{name}");
            };
            let ArgShape::Right {
                pattern: mitex_spec::ArgPattern::FixedLenTerm { len },
            } = &command.args
            else {
                panic!("{name}");
            };
            assert_eq!(usize::from(*len), count, "{name}");
        }
        for name in DELIMITERS {
            assert!(symbol(name).is_some(), "{name}");
        }
    }
}
