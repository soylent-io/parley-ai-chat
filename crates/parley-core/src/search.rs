//! What the user searches for, and where it is in a text.

/// Messages are searched for words of at least this many characters: the index
/// knows which messages have which parts of this length.
pub const MIN_WORD: usize = 3;
/// That many parts are enough to leave few wrong messages.
const MAX_PARTS: usize = 32;
/// In characters.
const EXCERPT_LENGTH: usize = 120;
/// Characters before the first match, about half a line.
const EXCERPT_LEAD: usize = 20;
/// Longer messages need more matches for the same score.
const USUAL_LENGTH: f64 = 600.0;

/// The words to find, all of them, in any order and also within other words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// Never empty. Folded, one `char` for each of the user's.
    words: Vec<Vec<char>>,
    /// For FTS5, which folds them itself: it knows fewer letters than Rust.
    parts: String,
}

/// Part of a text with matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub is_match: bool,
}

/// Lower case. One `char` stays one, so places in a text stay the same.
fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        // The end of a word has its own form.
        (Some('ς'), None) => 'σ',
        (Some(lower), None) => lower,
        _ => c,
    }
}

/// An FTS5 query for texts with the parts of every word.
fn parts(words: &[Vec<char>]) -> String {
    let parts = words.iter().flat_map(|word| word.windows(MIN_WORD));
    let quoted = parts.take(MAX_PARTS).map(|part| {
        let part: String = part.iter().collect();
        // As strings, so nothing in them is an operator.
        format!("\"{}\"", part.replace('"', "\"\""))
    });
    quoted.collect::<Vec<_>>().join(" ")
}

/// Where the word begins in the text, both folded.
fn places<'a>(text: &'a [char], word: &'a [char]) -> impl Iterator<Item = usize> + 'a {
    let parts = text.windows(word.len()).enumerate();
    parts.filter_map(move |(start, part)| (part == word).then_some(start))
}

impl Query {
    /// `None` if there is nothing to search for.
    pub fn new(input: &str) -> Option<Self> {
        let words: Vec<Vec<_>> = input
            // SQLite takes a NUL for the end of the text.
            .split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|word| !word.is_empty())
            .map(|word| word.chars().collect())
            .collect();
        if words.is_empty() {
            return None;
        }
        let parts = parts(&words);
        let folded = words.into_iter().map(|word| word.into_iter().map(fold));
        let words = folded.map(Iterator::collect).collect();
        Some(Self { words, parts })
    }

    /// A word is too short to be looked up in messages.
    pub fn titles_only(&self) -> bool {
        self.words.iter().any(|word| word.len() < MIN_WORD)
    }

    /// Finds candidates with FTS5: messages with the parts of every word.
    pub(crate) fn candidates(&self) -> &str {
        &self.parts
    }

    /// How well the text matches; `None` if a word is not in it. More matches in
    /// a shorter text are better, as in BM25.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn score(&self, text: &str) -> Option<f64> {
        let text: Vec<_> = text.chars().map(fold).collect();
        let length = 0.25 + 0.75 * text.len() as f64 / USUAL_LENGTH;
        self.words.iter().try_fold(0.0, |sum, word| {
            let count = places(&text, word).count() as f64;
            (count > 0.0).then(|| sum + count / (count + 1.2 * length))
        })
    }

    /// A line of the text around the first match.
    pub(crate) fn excerpt(&self, text: &str) -> Vec<Span> {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let line: Vec<_> = line.chars().collect();
        let folded: Vec<_> = line.iter().copied().map(fold).collect();
        let firsts = self.words.iter();
        let firsts = firsts.filter_map(|word| places(&folded, word).next());
        let first = firsts.min().unwrap_or(0);
        let mut start = first.saturating_sub(EXCERPT_LEAD);
        if start > 0 {
            // Not within a word, if one begins there.
            let space = line[start..first].iter().position(|&c| c == ' ');
            start += space.map_or(0, |space| space + 1);
        }
        let end = (start + EXCERPT_LENGTH).min(line.len());
        // Before cutting: the end of a match may be cut off.
        let is_match = &self.matches(&folded)[start..end];
        let shown = line[start..end]
            .iter()
            .copied()
            .zip(is_match.iter().copied());
        let cut = |is_cut: bool| is_cut.then_some(('…', false));
        spans(
            cut(start > 0)
                .into_iter()
                .chain(shown)
                .chain(cut(end < line.len())),
        )
    }

    /// Splits the text where words begin and end.
    pub(crate) fn highlight(&self, text: &str) -> Vec<Span> {
        let folded: Vec<_> = text.chars().map(fold).collect();
        spans(text.chars().zip(self.matches(&folded)))
    }

    /// Which characters belong to a word.
    fn matches(&self, folded: &[char]) -> Vec<bool> {
        let mut is_match = vec![false; folded.len()];
        for word in &self.words {
            for start in places(folded, word) {
                is_match[start..start + word.len()].fill(true);
            }
        }
        is_match
    }
}

/// Characters and whether they belong to a match.
fn spans(text: impl Iterator<Item = (char, bool)>) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for (c, is_match) in text {
        match spans.last_mut() {
            Some(span) if span.is_match == is_match => span.text.push(c),
            _ => spans.push(Span {
                text: c.into(),
                is_match,
            }),
        }
    }
    spans
}

/// The text with its matches in brackets.
#[cfg(test)]
pub(crate) fn marked(spans: &[Span]) -> String {
    let spans = spans.iter().map(|span| {
        if span.is_match {
            format!("[{}]", span.text)
        } else {
            span.text.clone()
        }
    });
    spans.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(input: &str) -> Query {
        Query::new(input).unwrap()
    }

    #[test]
    fn parts_are_quoted() {
        for (input, expected) in [
            ("", None),
            (" \t\n\0", None),
            ("Bread", Some(r#""Bre" "rea" "ead""#)),
            ("  Two\nare ", Some(r#""Two" "are""#)),
            (r#""a" OR* -b*"#, Some(r#""""a""" "OR*" "-b*""#)),
            ("NEAR(", Some(r#""NEA" "EAR" "AR(""#)),
            ("a:b\0{y}", Some(r#""a:b" "{y}""#)),
            ("学习模", Some(r#""学习模""#)),
        ] {
            let parts = Query::new(input).map(|query| query.parts);
            assert_eq!(parts.as_deref(), expected, "{input:?}");
        }
        let long = query(&"abcdef".repeat(1000)).parts;
        assert_eq!(long.split(' ').count(), MAX_PARTS);
    }

    #[test]
    fn short_words_search_titles_only() {
        for (input, expected) in [
            ("AI", true),
            ("rust AI", true),
            ("学习", true),
            ("学习模", false),
            ("für", false),
            ("rust", false),
        ] {
            assert_eq!(query(input).titles_only(), expected);
        }
    }

    #[test]
    fn matches_need_every_word() {
        for (input, text, expected) in [
            ("ai", "My AI plan", true),
            ("ИИ", "Про ии", true),
            ("plan ai", "My AI plan", true),
            ("ai x", "My AI plan", false),
            ("longer than", "long", false),
        ] {
            assert_eq!(query(input).score(text).is_some(), expected);
        }
    }

    #[test]
    fn more_matches_in_less_text_are_better() {
        let long = format!("needle {}", "hay ".repeat(500));
        let ranked = ["needle needle", "needle", &long];
        let scores = ranked.map(|text| query("needle").score(text).unwrap());
        assert!(scores.is_sorted_by(|a, b| a > b), "{scores:?}");
    }

    #[test]
    fn excerpt_shows_the_first_match() {
        let hay = "hay ".repeat(100);
        for (input, text, expected) in [
            (
                "two",
                "one\n\n  two\tthree".to_owned(),
                "one [two] three".into(),
            ),
            (
                "needle",
                format!("{hay}needle {hay}"),
                format!("…{}[needle] {}h…", "hay ".repeat(4), "hay ".repeat(24)),
            ),
            (
                "学习",
                format!("{}学习", "机".repeat(50)),
                format!("…{}[学习]", "机".repeat(20)),
            ),
            // Longer than the excerpt.
            (
                &"x".repeat(200),
                format!("a {}", "x".repeat(200)),
                format!("a [{}]…", "x".repeat(118)),
            ),
        ] {
            assert_eq!(marked(&query(input).excerpt(&text)), expected);
        }
    }

    #[test]
    fn highlight_marks_every_word() {
        for (input, text, expected) in [
            ("bernet", "Kubernetes", "Ku[bernet]es"),
            ("one two", "Two or ONE", "[Two] or [ONE]"),
            ("aba bab", "xababx", "x[abab]x"),
            ("学习模", "机器学习模型", "机器[学习模]型"),
            // Its lower case has two characters.
            ("x", "İx", "İ[x]"),
            ("none", "text", "text"),
            ("none", "", ""),
        ] {
            assert_eq!(marked(&query(input).highlight(text)), expected);
        }
    }
}
