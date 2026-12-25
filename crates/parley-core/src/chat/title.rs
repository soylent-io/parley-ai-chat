//! The automatic title of a chat.

/// In characters, with the "…".
const MAX_LENGTH: usize = 60;
/// Longer lines are cut before their markers are removed.
const MAX_LINE: usize = 1000;

/// A title made from the first line with text in the message, without its
/// Markdown markers. `None` if there is no such line.
pub fn derive_title(message: &str) -> Option<String> {
    message
        .lines()
        // The language of a code block says nothing.
        .filter(|line| !line.trim_start().starts_with("```"))
        .map(|line| {
            let text = without_inline_markers(without_block_markers(line));
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .find(|line| !line.is_empty())
        .map(shortened)
}

/// Removes the marks of a heading, quote or list item.
fn without_block_markers(line: &str) -> &str {
    let mut line = line.trim();
    while !line.is_empty() {
        let (marker, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let is_heading = marker.len() <= 6 && marker.chars().all(|c| c == '#');
        if !is_heading && !matches!(marker, ">" | "-" | "*" | "+") {
            break;
        }
        line = rest.trim_start();
    }
    line
}

/// Removes emphasis, code marks and the addresses of links.
fn without_inline_markers(line: &str) -> String {
    let chars: Vec<char> = line.chars().take(MAX_LINE).collect();
    let mut text = String::new();
    // Where the text of a link ends, and its address.
    let mut link_ends = None;
    let mut i = 0;
    while i < chars.len() {
        if let Some((end, after)) = link_ends
            && end == i
        {
            i = after;
            continue;
        }
        let c = chars[i];
        let run = chars[i..].iter().take_while(|&&other| other == c).count();
        match c {
            '`' => i += run,
            '*' | '_' | '~' => {
                let before = i.checked_sub(1).map(|i| chars[i]);
                let after = chars.get(i + run).copied();
                if !is_marker(c, run, before, after) {
                    text.extend(&chars[i..i + run]);
                }
                i += run;
            }
            '[' => {
                match link(&chars, i) {
                    Some(ends) => link_ends = Some(ends),
                    None => text.push(c),
                }
                i += 1;
            }
            // Of an image.
            '!' if link(&chars, i + 1).is_some() => i += 1,
            _ => {
                text.push(c);
                i += 1;
            }
        }
    }
    text
}

/// Not the signs in `2 * 3`, `snake_case` and `~/file`.
fn is_marker(c: char, run: usize, before: Option<char>, after: Option<char>) -> bool {
    let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    match c {
        '~' => run >= 2,
        '_' if word(before) && word(after) => false,
        _ => !(space(before) && space(after)),
    }
}

/// For `[text](address)` starting at `start`: the end of the text and the index
/// after the link.
fn link(chars: &[char], start: usize) -> Option<(usize, usize)> {
    if chars.get(start) != Some(&'[') {
        return None;
    }
    let find = |c, from: usize| {
        let rest = chars.get(from..)?;
        Some(from + rest.iter().position(|&other| other == c)?)
    };
    let text_end = find(']', start)?;
    if chars.get(text_end + 1) != Some(&'(') {
        return None;
    }
    Some((text_end, find(')', text_end)? + 1))
}

/// Cuts between words, or inside the first one if it is too long.
fn shortened(title: String) -> String {
    if title.chars().count() <= MAX_LENGTH {
        return title;
    }
    // One less, for the "…"; the next character may be the space to cut at.
    let ends = title.char_indices().map(|(start, c)| start + c.len_utf8());
    let ends: Vec<_> = ends.take(MAX_LENGTH).collect();
    let limit = ends[MAX_LENGTH - 2];
    let end = title[..ends[MAX_LENGTH - 1]].rfind(' ').unwrap_or(limit);
    format!("{}…", &title[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        for (message, expected) in [
            (
                "How do I configure **rustls** for reqwest when building for Windows ARM64 targets?",
                "How do I configure rustls for reqwest when building for…",
            ),
            ("Hello", "Hello"),
            ("\n \n  First\tline \nSecond", "First line"),
            ("## A *very* `short` __title__", "A very short title"),
            ("> - quoted ~~old~~ item", "quoted old item"),
            (
                "See [the docs](https://a.example/x_y) now",
                "See the docs now",
            ),
            ("![A cat](cat.png)", "A cat"),
            ("[**bold** link](x) end", "bold link end"),
            ("a[0] = b[1] * c", "a[0] = b[1] * c"),
            ("fix snake_case in ~/file", "fix snake_case in ~/file"),
            ("2 * 3 * 4", "2 * 3 * 4"),
            ("-5 degrees", "-5 degrees"),
            ("#hashtag", "#hashtag"),
            ("```rust\nfn main() {}\n```", "fn main() {}"),
            ("Größe der Welt – 世界", "Größe der Welt – 世界"),
        ] {
            assert_eq!(derive_title(message).as_deref(), Some(expected));
        }
        for message in ["", " \n\t\n", "```\n```", "# "] {
            assert_eq!(derive_title(message), None, "{message:?}");
        }
    }

    #[test]
    fn length_counts_characters() {
        let word = |c: &str, count| c.repeat(count);
        assert_eq!(derive_title(&word("ж", 60)), Some(word("ж", 60)));
        let cut = derive_title(&word("界", 61)).unwrap();
        assert_eq!(cut, word("界", 59) + "…");
        // The space after the 59th character is a word boundary.
        let text = format!("{} next", word("é", 59));
        assert_eq!(derive_title(&text), Some(word("é", 59) + "…"));
        let text = format!("one {}", word("x", 80));
        assert_eq!(derive_title(&text).as_deref(), Some("one…"));
        let title = derive_title(&word("[", 1_000_000)).unwrap();
        assert_eq!(title, word("[", 59) + "…");
    }
}
