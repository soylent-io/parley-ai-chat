//! Texts of others for the user.

use std::borrow::Cow;

/// Shows characters that hide or reorder others, so that the text is what it
/// looks like.
pub fn visible(text: &str) -> Cow<'_, str> {
    if !text.contains(is_hidden) {
        return text.into();
    }
    let mut shown = String::with_capacity(text.len() + 16);
    let mut before = ' ';
    for c in text.chars() {
        if is_hidden(c) && !(c == EMOJI_STYLE && is_symbol(before)) {
            shown.extend(c.escape_unicode());
        } else {
            shown.push(c);
        }
        before = c;
    }
    shown.into()
}

/// Shows the symbol before it in color, as most emoji in texts need.
const EMOJI_STYLE: char = '\u{fe0f}';

fn is_symbol(c: char) -> bool {
    matches!(c, '\u{2190}'..='\u{27ff}' | '\u{2900}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}')
        && !is_hidden(c)
}

/// Other than the end of a line and a tab.
pub fn is_hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// Like [`visible`], on one line.
pub fn visible_line(text: &str) -> Cow<'_, str> {
    if !text.contains(['\n', '\t']) {
        return visible(text);
    }
    let text = visible(text);
    text.replace('\n', "\\n").replace('\t', "\\t").into()
}

/// At most `max` characters of it, then "…".
pub fn shortened(text: &str, max: usize) -> Cow<'_, str> {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]).into(),
        None => text.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_characters_are_shown() {
        for (text, expected) in [
            ("a\n\tß 日本 😀", "a\n\tß 日本 😀"),
            ("a\u{202e}b", "a\\u{202e}b"),
            ("\u{200b}\u{1b}[2m\r", "\\u{200b}\\u{1b}[2m\\u{d}"),
            ("x\u{e0041}", "x\\u{e0041}"),
            ("x\u{fe01}\u{2800}", "x\\u{fe01}\\u{2800}"),
            (
                "⚠\u{fe0f}\u{fe0f} x\u{fe0f}",
                "⚠\u{fe0f}\\u{fe0f} x\\u{fe0f}",
            ),
        ] {
            assert_eq!(visible(text), expected);
        }
    }

    #[test]
    fn lines_stay_in_one() {
        assert_eq!(visible_line("rm\u{202e} x\ny\té"), "rm\\u{202e} x\\ny\\té");
    }

    #[test]
    fn cut_by_characters() {
        for (text, expected) in [("äö", "äö"), ("äöü", "äö…"), ("", "")] {
            assert_eq!(shortened(text, 2), expected);
        }
    }
}
