//! Simple formulas as Unicode text, for the middle of a line.

use std::iter::Peekable;
use std::str::CharIndices;

/// Groups and arguments inside each other.
const MAX_DEPTH: usize = 32;
/// The text may be this many times as long as the source.
const MAX_GROWTH: usize = 3;

/// "x² + α ≤ 1/2" for `x^2 + \alpha \le \frac{1}{2}`; `None` if there is something in
/// the formula that plain text cannot show.
pub fn approximate(latex: &str) -> Option<String> {
    let mut parser = Parser {
        latex,
        rest: latex.char_indices().peekable(),
        depth: 0,
    };
    let text = parser.sequence(None)?.trim().to_owned();
    let is_short = text.chars().count() <= MAX_GROWTH * latex.chars().count();
    (is_short && !text.is_empty() && !text.contains('\\')).then_some(text)
}

/// What a command stands for.
#[derive(Clone, Copy)]
enum Command {
    /// A letter or another symbol that is not an operator.
    Symbol(&'static str),
    /// Gets spaces on both sides or on none.
    Operator(&'static str),
    /// Belongs to what follows.
    Prefix(&'static str),
    /// A function, as in `\sin x`.
    Name,
    Space,
    /// Has no meaning in plain text.
    Nothing,
    /// `\left`, `\big` and the like, before a delimiter.
    Size,
    /// `\mathrm{…}`: only its content.
    Font,
    Text,
    Blackboard,
    Calligraphic,
    /// A mark above a letter.
    Accent(char),
    Fraction,
    Root,
    Not,
    Modulo,
}

#[allow(clippy::too_many_lines)] // A table.
fn command(name: &str) -> Option<Command> {
    use Command::{
        Accent, Blackboard, Calligraphic, Font, Fraction, Modulo, Name, Not, Nothing, Operator,
        Prefix, Root, Size, Space, Symbol, Text,
    };
    Some(match name {
        "alpha" => Symbol("α"),
        "beta" => Symbol("β"),
        "gamma" => Symbol("γ"),
        "delta" => Symbol("δ"),
        "epsilon" => Symbol("ϵ"),
        "varepsilon" => Symbol("ε"),
        "zeta" => Symbol("ζ"),
        "eta" => Symbol("η"),
        "theta" => Symbol("θ"),
        "vartheta" => Symbol("ϑ"),
        "iota" => Symbol("ι"),
        "kappa" => Symbol("κ"),
        "lambda" => Symbol("λ"),
        "mu" => Symbol("μ"),
        "nu" => Symbol("ν"),
        "xi" => Symbol("ξ"),
        "pi" => Symbol("π"),
        "varpi" => Symbol("ϖ"),
        "rho" => Symbol("ρ"),
        "varrho" => Symbol("ϱ"),
        "sigma" => Symbol("σ"),
        "varsigma" => Symbol("ς"),
        "tau" => Symbol("τ"),
        "upsilon" => Symbol("υ"),
        "phi" => Symbol("ϕ"),
        "varphi" => Symbol("φ"),
        "chi" => Symbol("χ"),
        "psi" => Symbol("ψ"),
        "omega" => Symbol("ω"),
        "Gamma" => Symbol("Γ"),
        "Delta" => Prefix("Δ"),
        "Theta" => Symbol("Θ"),
        "Lambda" => Symbol("Λ"),
        "Xi" => Symbol("Ξ"),
        "Pi" => Symbol("Π"),
        "Sigma" => Symbol("Σ"),
        "Upsilon" => Symbol("Υ"),
        "Phi" => Symbol("Φ"),
        "Psi" => Symbol("Ψ"),
        "Omega" => Symbol("Ω"),

        "infty" => Symbol("∞"),
        "emptyset" | "varnothing" => Symbol("∅"),
        "ldots" | "dots" | "dotsc" => Symbol("…"),
        "cdots" | "dotsb" => Symbol("⋯"),
        "hbar" => Symbol("ℏ"),
        "ell" => Symbol("ℓ"),
        "Re" => Symbol("ℜ"),
        "Im" => Symbol("ℑ"),
        "aleph" => Symbol("ℵ"),
        "prime" => Symbol("′"),
        "degree" => Symbol("°"),
        "dagger" => Symbol("†"),
        "top" => Symbol("⊤"),
        "bot" => Symbol("⊥"),
        "sum" => Symbol("∑"),
        "prod" => Symbol("∏"),
        "int" => Symbol("∫"),
        "iint" => Symbol("∬"),
        "oint" => Symbol("∮"),
        "langle" => Symbol("⟨"),
        "rangle" => Symbol("⟩"),
        "lfloor" => Symbol("⌊"),
        "rfloor" => Symbol("⌋"),
        "lceil" => Symbol("⌈"),
        "rceil" => Symbol("⌉"),
        "vert" | "lvert" | "rvert" => Symbol("|"),
        "|" | "Vert" | "lVert" | "rVert" => Symbol("‖"),
        "{" | "lbrace" => Symbol("{"),
        "}" | "rbrace" => Symbol("}"),
        "%" => Symbol("%"),
        "$" => Symbol("$"),
        "#" => Symbol("#"),
        "&" => Symbol("&"),
        "_" => Symbol("_"),

        "partial" => Prefix("∂"),
        "nabla" => Prefix("∇"),
        "neg" | "lnot" => Prefix("¬"),
        "forall" => Prefix("∀"),
        "exists" => Prefix("∃"),
        "nexists" => Prefix("∄"),
        "angle" => Prefix("∠"),
        "triangle" => Prefix("△"),

        "times" => Operator("×"),
        "cdot" => Operator("⋅"),
        "div" => Operator("÷"),
        "pm" => Operator("±"),
        "mp" => Operator("∓"),
        "circ" => Operator("∘"),
        "ast" => Operator("∗"),
        "star" => Operator("⋆"),
        "bullet" => Operator("•"),
        "oplus" => Operator("⊕"),
        "otimes" => Operator("⊗"),
        "setminus" => Operator("∖"),
        "cup" => Operator("∪"),
        "cap" => Operator("∩"),
        "land" | "wedge" => Operator("∧"),
        "lor" | "vee" => Operator("∨"),
        "le" | "leq" | "leqslant" => Operator("≤"),
        "ge" | "geq" | "geqslant" => Operator("≥"),
        "lt" => Operator("<"),
        "gt" => Operator(">"),
        "ne" | "neq" => Operator("≠"),
        "ll" => Operator("≪"),
        "gg" => Operator("≫"),
        "approx" => Operator("≈"),
        "equiv" => Operator("≡"),
        "cong" => Operator("≅"),
        "sim" => Operator("∼"),
        "simeq" => Operator("≃"),
        "propto" => Operator("∝"),
        "in" => Operator("∈"),
        "notin" => Operator("∉"),
        "ni" => Operator("∋"),
        "subset" => Operator("⊂"),
        "subseteq" => Operator("⊆"),
        "supset" => Operator("⊃"),
        "supseteq" => Operator("⊇"),
        "perp" => Operator("⊥"),
        "parallel" => Operator("∥"),
        "mid" => Operator("|"),
        "colon" => Operator(":"),
        "to" | "rightarrow" | "longrightarrow" => Operator("→"),
        "gets" | "leftarrow" => Operator("←"),
        "leftrightarrow" => Operator("↔"),
        "Rightarrow" | "implies" | "Longrightarrow" => Operator("⇒"),
        "Leftarrow" | "impliedby" => Operator("⇐"),
        "Leftrightarrow" | "iff" => Operator("⇔"),
        "mapsto" => Operator("↦"),
        "uparrow" => Operator("↑"),
        "downarrow" => Operator("↓"),
        "vdash" => Operator("⊢"),
        "models" => Operator("⊨"),
        "therefore" => Operator("∴"),
        "because" => Operator("∵"),
        "bmod" => Operator("mod"),

        "sin" | "cos" | "tan" | "cot" | "sec" | "csc" | "arcsin" | "arccos" | "arctan" | "sinh"
        | "cosh" | "tanh" | "log" | "ln" | "lg" | "exp" | "lim" | "max" | "min" | "sup" | "inf"
        | "arg" | "det" | "dim" | "ker" | "deg" | "gcd" | "Pr" => Name,

        "," | ":" | ";" | " " | ">" | "quad" | "qquad" | "space" => Space,
        "!" | "displaystyle" | "textstyle" | "limits" | "nolimits" => Nothing,
        "left" | "right" | "middle" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr"
        | "Bigl" | "Bigr" | "biggl" | "biggr" | "Biggl" | "Biggr" => Size,
        "mathrm" | "mathit" | "mathbf" | "mathsf" | "boldsymbol" | "bm" | "operatorname" => Font,
        "text" | "textbf" | "textit" | "textrm" | "mbox" => Text,
        "mathbb" => Blackboard,
        "mathcal" | "mathscr" => Calligraphic,
        "hat" | "widehat" => Accent('\u{302}'),
        "bar" | "overline" => Accent('\u{304}'),
        "vec" => Accent('\u{20D7}'),
        "dot" => Accent('\u{307}'),
        "ddot" => Accent('\u{308}'),
        "tilde" | "widetilde" => Accent('\u{303}'),
        "frac" | "dfrac" | "tfrac" => Fraction,
        "sqrt" => Root,
        "not" => Not,
        "pmod" => Modulo,
        _ => return None,
    })
}

const SUPERSCRIPTS: (&str, &str) = (
    "0123456789+-=()abcdefghijklmnoprstuvwxyzABDEGHIJKLMNOPRTUVWβγδφχ′°*†∗",
    "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ᵃᵇᶜᵈᵉᶠᵍʰⁱʲᵏˡᵐⁿᵒᵖʳˢᵗᵘᵛʷˣʸᶻᴬᴮᴰᴱᴳᴴᴵᴶᴷᴸᴹᴺᴼᴾᴿᵀᵁⱽᵂᵝᵞᵟᵠᵡ′°*†*",
);
const SUBSCRIPTS: (&str, &str) = (
    "0123456789+-=()aehijklmnoprstuvxβγρφχ",
    "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓᵦᵧᵨᵩᵪ",
);

/// The text in small characters; `None` if one is missing.
fn small(text: &str, (from, to): (&str, &str)) -> Option<String> {
    let small = |c: char| from.chars().zip(to.chars()).find(|pair| pair.0 == c);
    let text = text.chars().filter(|c| *c != ' ');
    text.map(|c| small(c).map(|pair| pair.1)).collect()
}

fn is_script(c: char) -> bool {
    let has = |set: &str| set.contains(c);
    !c.is_ascii() && (has(SUPERSCRIPTS.1) || has(SUBSCRIPTS.1))
}

fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36F}' | '\u{20D0}'..='\u{20FF}')
}

/// A number or a letter, perhaps with marks and scripts: needs no parentheses.
fn is_single(text: &str) -> bool {
    let is_number = text.chars().all(|c| c.is_ascii_digit() || c == '.');
    let base = text.chars().filter(|c| !is_script(*c) && !is_mark(*c));
    is_number
        || match *base.collect::<Vec<_>>() {
            [c] => !c.is_ascii_punctuation() && c != ' ',
            // "dx"
            ['d' | '∂', c] => c.is_alphabetic(),
            _ => false,
        }
}

/// Has no operator, so it can be above a fraction's line as it is.
fn is_product(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_alphanumeric() || is_script(c) || is_mark(c) || matches!(c, '.' | '∂' | '∞'))
}

fn is_in_parentheses(text: &str) -> bool {
    let inner = text.strip_prefix('(').and_then(|t| t.strip_suffix(')'));
    inner.is_some_and(|inner| !inner.contains(['(', ')']))
}

fn in_parentheses(text: &str) -> String {
    if is_in_parentheses(text) {
        text.to_owned()
    } else {
        format!("({text})")
    }
}

/// The text so far.
// Independent facts, not states of one machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
struct Line {
    text: String,
    /// Comes before what follows.
    space: bool,
    after_prefix: bool,
    after_name: bool,
    /// The last part has these scripts.
    has_superscript: bool,
    has_subscript: bool,
}

impl Line {
    fn ends_with_word(&self) -> bool {
        self.text
            .ends_with(|c: char| c.is_alphanumeric() || is_script(c) || is_mark(c))
    }

    fn push(&mut self, part: &str) {
        let is_word = part.starts_with(char::is_alphanumeric);
        // "∂x", but "Δ = 1"
        let joins = is_word || part.starts_with(['(', '[', '{', '|', '√', '∂', '∇', '¬', '∀', '∃']);
        let has_space = self.space && !(self.after_prefix && joins) || self.after_name && is_word;
        if has_space && !self.text.is_empty() {
            self.text.push(' ');
        }
        self.text.push_str(part);
        *self = Self {
            text: std::mem::take(&mut self.text),
            ..Self::default()
        };
    }

    /// The last part with this above or below it.
    fn script(&mut self, script: &str, is_above: bool) -> Option<()> {
        let (has, characters, sign) = if is_above {
            (&mut self.has_superscript, SUPERSCRIPTS, '^')
        } else {
            (&mut self.has_subscript, SUBSCRIPTS, '_')
        };
        if std::mem::replace(has, true) {
            return None;
        }
        self.space = false;
        if let Some(small) = small(script, characters) {
            self.text.push_str(&small);
        } else {
            self.text.push(sign);
            self.text.push_str(&in_parentheses(script));
        }
        Some(())
    }
}

struct Parser<'a> {
    latex: &'a str,
    rest: Peekable<CharIndices<'a>>,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn peek(&mut self) -> Option<char> {
        self.rest.peek().map(|(_, c)| *c)
    }

    fn next(&mut self) -> Option<char> {
        self.rest.next().map(|(_, c)| c)
    }

    fn skip_spaces(&mut self) -> bool {
        let mut skipped = false;
        while self.rest.next_if(|(_, c)| c.is_whitespace()).is_some() {
            skipped = true;
        }
        skipped
    }

    fn left(&mut self) -> &'a str {
        let start = self.rest.peek().map_or(self.latex.len(), |(i, _)| *i);
        &self.latex[start..]
    }

    /// After the backslash.
    fn name(&mut self) -> &'a str {
        let left = self.left();
        let letters = left.find(|c: char| !c.is_ascii_alphabetic());
        let length = match letters.unwrap_or(left.len()) {
            0 => left.chars().next().map_or(0, char::len_utf8),
            letters => letters,
        };
        let name = &left[..length];
        for _ in name.chars() {
            self.next();
        }
        // `\operatorname*`
        if name == "operatorname" {
            self.rest.next_if(|(_, c)| *c == '*');
        }
        name
    }

    /// Up to `end`, which is skipped.
    fn sequence(&mut self, end: Option<char>) -> Option<String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let mut line = Line::default();
        loop {
            line.space |= self.skip_spaces();
            let c = self.next();
            if c == end {
                break;
            }
            match c? {
                '\\' => self.command(&mut line)?,
                '{' => {
                    let mut group = self.sequence(Some('}'))?;
                    // `{}` only separates.
                    if group.is_empty() {
                        continue;
                    }
                    self.skip_spaces();
                    if matches!(self.peek(), Some('^' | '_')) && group.chars().count() > 1 {
                        group = in_parentheses(&group);
                    }
                    line.push(&group);
                }
                sign @ ('^' | '_') => {
                    let script = self.argument()?;
                    // Degrees, not a composition.
                    let script = if script == "∘" { "°" } else { &script };
                    line.script(script, sign == '^')?;
                }
                '~' => line.space = true,
                '\'' => {
                    line.space = false;
                    line.text.push('′');
                }
                '}' | '&' | '%' | '#' | '$' => return None,
                c if c.is_control() => return None,
                c => line.push(c.encode_utf8(&mut [0; 4])),
            }
        }
        self.depth -= 1;
        Some(line.text)
    }

    /// A group, a command or a character. Empty ones are an error.
    fn argument(&mut self) -> Option<String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        self.skip_spaces();
        let argument = match self.next()? {
            '{' => self.sequence(Some('}'))?,
            '\\' => {
                let mut line = Line::default();
                self.command(&mut line)?;
                line.text
            }
            '}' | '^' | '_' | '&' | '%' | '#' | '$' => return None,
            c => c.to_string(),
        };
        self.depth -= 1;
        (!argument.is_empty()).then_some(argument)
    }

    /// As it is written, without math.
    fn raw_argument(&mut self) -> Option<&'a str> {
        self.skip_spaces();
        if self.next()? != '{' {
            return None;
        }
        let left = self.left();
        let content = &left[..left.find('}')?];
        for _ in 0..=content.chars().count() {
            self.next();
        }
        (!content.contains(['\\', '{', '$', '%', '#', '&', '~'])).then_some(content)
    }

    /// What follows would be read as part of a fraction or root before it.
    fn binds_next(&mut self) -> bool {
        let left = self.left().trim_start();
        match left.strip_prefix('\\') {
            Some(left) => {
                let end = left.find(|c: char| !c.is_ascii_alphabetic());
                let (name, after) = left.split_at(end.unwrap_or(left.len()));
                if matches!(command(name), Some(Command::Size)) {
                    return after.trim_start().starts_with(['(', '['])
                        || after.trim_start().starts_with(r"\{");
                }
                let is_closing = ["right", "rangle", "rvert", "rfloor", "rceil"]
                    .iter()
                    .any(|closing| name.starts_with(closing));
                !is_closing
                    && !matches!(
                        command(name),
                        None | Some(
                            Command::Operator(_)
                                | Command::Space
                                | Command::Nothing
                                | Command::Size
                        )
                    )
            }
            None => left.starts_with(|c: char| c.is_alphanumeric() || "^_({".contains(c)),
        }
    }

    fn command(&mut self, line: &mut Line) -> Option<()> {
        let name = self.name();
        match command(name)? {
            Command::Symbol(symbol) => line.push(symbol),
            Command::Operator(operator) => {
                let is_word = operator.starts_with(char::is_alphabetic);
                let has_space = self.skip_spaces() || line.space || is_word;
                line.space = has_space;
                line.push(operator);
                line.space = has_space;
            }
            Command::Prefix(prefix) => {
                line.push(prefix);
                line.after_prefix = true;
            }
            Command::Name => {
                line.space |= line.ends_with_word();
                line.push(name);
                line.after_name = true;
            }
            Command::Space => line.space = true,
            Command::Nothing => {}
            Command::Size => {
                self.skip_spaces();
                self.rest.next_if(|(_, c)| *c == '.');
            }
            Command::Font => {
                let content = self.argument()?;
                line.push(&content);
                line.after_name = name == "operatorname";
            }
            Command::Text => {
                let content = self.raw_argument()?;
                // Its own spaces count.
                line.space |= content.starts_with(' ');
                if !content.trim().is_empty() {
                    line.push(content.trim());
                    line.space = content.ends_with(' ');
                }
            }
            Command::Blackboard => line.push(match self.argument()?.as_str() {
                "C" => "ℂ",
                "H" => "ℍ",
                "N" => "ℕ",
                "P" => "ℙ",
                "Q" => "ℚ",
                "R" => "ℝ",
                "Z" => "ℤ",
                _ => return None,
            }),
            Command::Calligraphic => {
                let content = self.argument()?;
                line.push(match content.as_str() {
                    "B" => "ℬ",
                    "E" => "ℰ",
                    "F" => "ℱ",
                    "H" => "ℋ",
                    "I" => "ℐ",
                    "L" => "ℒ",
                    "M" => "ℳ",
                    "R" => "ℛ",
                    other => other,
                });
            }
            Command::Accent(mark) => {
                let content = self.argument()?;
                let mut characters = content.chars();
                let letter = characters.next().filter(|c| c.is_alphanumeric())?;
                if characters.next().is_some() {
                    return None;
                }
                line.push(&format!("{letter}{mark}"));
            }
            Command::Fraction => self.fraction(line)?,
            Command::Root => self.root(line)?,
            Command::Not => {
                self.skip_spaces();
                let negated = match self.next()? {
                    '=' => "≠",
                    '\\' => match self.name() {
                        "in" => "∉",
                        "subset" => "⊄",
                        "equiv" => "≢",
                        _ => return None,
                    },
                    _ => return None,
                };
                let has_space = self.skip_spaces() || line.space;
                line.push(negated);
                line.space = has_space;
            }
            Command::Modulo => {
                let content = self.argument()?;
                line.space = true;
                line.push(&format!("(mod {content})"));
            }
        }
        Some(())
    }

    fn fraction(&mut self, line: &mut Line) -> Option<()> {
        let (above, below) = (self.argument()?, self.argument()?);
        let above = if is_product(&above) {
            above
        } else {
            in_parentheses(&above)
        };
        let below = if is_single(&below) {
            below
        } else {
            in_parentheses(&below)
        };
        let fraction = format!("{above}/{below}");
        // "2(1/2)", not "21/2", and "a/(b/c)".
        let is_divisor = line.text.ends_with(['/', '÷']);
        if line.ends_with_word() || is_divisor || self.binds_next() {
            line.push(&format!("({fraction})"));
        } else {
            line.push(&fraction);
        }
        Some(())
    }

    fn root(&mut self, line: &mut Line) -> Option<()> {
        self.skip_spaces();
        let sign = if self.rest.next_if(|(_, c)| *c == '[').is_some() {
            match self.sequence(Some(']'))?.as_str() {
                "2" => "√".to_owned(),
                "3" => "∛".to_owned(),
                "4" => "∜".to_owned(),
                degree => format!("{}√", small(degree, SUPERSCRIPTS)?),
            }
        } else {
            "√".to_owned()
        };
        // After a letter a small degree would be its exponent.
        if !sign.starts_with(['√', '∛', '∜']) && line.ends_with_word() {
            return None;
        }
        let content = self.argument()?;
        if is_single(&content) && !self.binds_next() {
            line.push(&format!("{sign}{content}"));
        } else {
            line.push(&format!("{sign}{}", in_parentheses(&content)));
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_as_text() {
        for (latex, expected) in [
            ("x^2+y^2=z^2", "x²+y²=z²"),
            (r"x^2 + \alpha \le \frac{1}{2}", "x² + α ≤ 1/2"),
            ("E = mc^2", "E = mc²"),
            ("  n  ", "n"),
            // Greek and symbols
            (r"\alpha\beta \Gamma", "αβ Γ"),
            (r"\varepsilon, \varphi", "ε, φ"),
            (r"\pi r^2", "π r²"),
            (r"\infty", "∞"),
            (r"1, \ldots, n", "1, …, n"),
            (r"\{x\}", "{x}"),
            (r"5\%", "5%"),
            (r"\|v\|", "‖v‖"),
            // Operators
            (r"2\times3", "2×3"),
            (r"2\times 3", "2 × 3"),
            (r"2 \times3", "2 × 3"),
            (r"\pm 1", "± 1"),
            (r"x\to 0", "x → 0"),
            (r"A \subseteq B \cup C", "A ⊆ B ∪ C"),
            (r"x \notin \mathbb{R}", "x ∉ ℝ"),
            (r"a \not= b", "a ≠ b"),
            (r"a\bmod b", "a mod b"),
            (r"a \equiv b \pmod{n}", "a ≡ b (mod n)"),
            // What belongs to what follows
            (r"\Delta x", "Δx"),
            (r"\Delta = 1", "Δ = 1"),
            (r"\nabla \cdot v", "∇ ⋅ v"),
            (r"\partial f / \partial x", "∂f / ∂x"),
            (r"\forall x \exists y", "∀x ∃y"),
            // Functions
            (r"\sin x", "sin x"),
            (r"\sin(x)", "sin(x)"),
            (r"2\sin\theta", "2 sin θ"),
            (r"\log_2 n", "log₂ n"),
            (r"\lim_{x \to 0} f(x)", "lim_(x → 0) f(x)"),
            (r"\operatorname{rank}(A)", "rank(A)"),
            // Fonts and text
            (r"\mathrm{kg}", "kg"),
            (r"x \text{ if } y", "x if y"),
            (r"v_{\text{max}}", "vₘₐₓ"),
            (r"\mathcal{L}(\theta)", "ℒ(θ)"),
            // Scripts
            (r"\alpha_{ij}", "αᵢⱼ"),
            ("x^{q}", "x^(q)"),
            ("a_{i,j}", "a_(i,j)"),
            ("x^{n + 1}", "xⁿ⁺¹"),
            ("x_1^2", "x₁²"),
            ("10^{-3}", "10⁻³"),
            ("f'(x)", "f′(x)"),
            ("x^*", "x*"),
            ("A^T", "Aᵀ"),
            (r"90^\circ", "90°"),
            (r"f \circ g", "f ∘ g"),
            ("{x^2}^3", "(x²)³"),
            (r"\sum_{i=1}^{n} i", "∑ᵢ₌₁ⁿ i"),
            (r"\int_0^1 x\,dx", "∫₀¹ x dx"),
            // Fractions and roots
            (r"\frac{a+b}{2}", "(a+b)/2"),
            (r"\frac{1}{2a}", "1/(2a)"),
            (r"\frac{2a}{b}", "2a/b"),
            (r"\frac{dy}{dx}", "dy/dx"),
            (r"\frac{(a+b)}{2}", "(a+b)/2"),
            (r"\frac12", "1/2"),
            (r"2\frac{1}{2}", "2(1/2)"),
            (r"\frac{1}{2}x", "(1/2)x"),
            (r"\frac{1}{2} + x", "1/2 + x"),
            (r"a/\frac{b}{c}", "a/(b/c)"),
            (r"a / \frac{b}{c}", "a / (b/c)"),
            (r"a \div \frac{b}{c}", "a ÷ (b/c)"),
            (r"\frac{a}{b}/c", "a/b/c"),
            (r"\frac{1}{2}\left(x+1\right)", "(1/2)(x+1)"),
            (r"\frac{1}{2} \big[x\big]", "(1/2) [x]"),
            (r"\left(\frac{1}{2}\big)", "(1/2)"),
            (r"x\text{ }", "x"),
            (r"x\text{ }y", "x y"),
            (r"\left(\frac{1}{2}\right)", "(1/2)"),
            (r"\sqrt{x}", "√x"),
            (r"\sqrt{x+1}", "√(x+1)"),
            (r"\sqrt{2}x", "√(2)x"),
            (r"\sqrt[3]{8}", "∛8"),
            (r"\sqrt[n]{x}", "ⁿ√x"),
            // Accents
            (r"\hat{x}", "x\u{302}"),
            (r"\vec v", "v\u{20D7}"),
            (r"\left\{ x \right.", "{ x"),
            ("速度 = v", "速度 = v"),
        ] {
            assert_eq!(approximate(latex).as_deref(), Some(expected), "{latex}");
        }
    }

    #[test]
    fn what_text_cannot_show() {
        for latex in [
            "",
            " ",
            r"\begin{matrix} a \end{matrix}",
            r"\nosuch{x}",
            r"a \\ b",
            "a & b",
            "x^",
            "x^{}",
            "x^2^3",
            "{x",
            "x}",
            r"\frac{1}",
            r"\hat{xy}",
            r"\mathbb{E}",
            r"\text{a $x$}",
            r"x\sqrt[n]{y}",
            "\\",
            "a % b",
            r"\xrightarrow{x}",
        ] {
            assert_eq!(approximate(latex), None, "{latex}");
        }
        let deep = format!("{}x{}", "{".repeat(5000), "}".repeat(5000));
        for command in [r"\sqrt", r"\hat", r"\frac"] {
            assert_eq!(approximate(&command.repeat(50_000)), None);
        }
        assert_eq!(approximate(&deep), None);
    }

    #[test]
    fn scripts_have_their_characters() {
        for (from, to) in [SUPERSCRIPTS, SUBSCRIPTS] {
            assert_eq!(from.chars().count(), to.chars().count());
        }
    }
}
