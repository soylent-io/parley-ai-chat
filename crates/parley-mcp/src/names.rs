//! Names of tools: what providers accept and what the user reads.

use std::collections::HashSet;

use parley_core::mcp::hex;

const MAX_NAME: usize = 64;
const MAX_SLUG: usize = 16;
const SEPARATOR: &str = "__";
const HASH: usize = 6;
/// Of a name shown to the user, in characters.
const MAX_SHOWN: usize = 80;

/// The prefix of each server's tools, in the order of the names. It never has the
/// separator, so the tools of two servers cannot get the same name.
pub fn slugs<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut taken = HashSet::new();
    let slugs = names.into_iter().map(|name| {
        let base = slug(name);
        let mut unique = base.clone();
        let mut number = 2;
        while !taken.insert(unique.clone()) {
            let suffix = format!("_{number}");
            let kept = cut(&base, MAX_SLUG - suffix.len()).trim_end_matches('_');
            unique = format!("{kept}{suffix}");
            number += 1;
        }
        unique
    });
    slugs.collect()
}

fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('_') {
            slug.push('_');
        }
    }
    if slug.starts_with(|c: char| c.is_ascii_digit()) {
        // Gemini wants a letter or `_` first.
        slug.insert(0, '_');
    }
    let slug = cut(&slug, MAX_SLUG).trim_end_matches('_');
    if slug.is_empty() {
        "server".into()
    } else {
        slug.into()
    }
}

/// Of ASCII text.
fn cut(text: &str, len: usize) -> &str {
    &text[..text.len().min(len)]
}

/// What the tools of the server with this slug are called, in their order. They keep
/// their names as far as providers accept them.
pub fn wire_names(slug: &str, tools: &[&str]) -> Vec<String> {
    let room = MAX_NAME - slug.len() - SEPARATOR.len();
    let valid: Vec<String> = tools.iter().map(|tool| sanitized(tool)).collect();
    let fits = |tool: &str, valid: &str| tool == valid && valid.len() <= room;
    let exact: HashSet<&str> = tools
        .iter()
        .zip(&valid)
        .filter(|(tool, valid)| fits(tool, valid))
        .map(|(tool, _)| *tool)
        .collect();
    let names = tools.iter().zip(&valid).map(|(tool, name)| {
        let is_shared = || {
            exact.contains(name.as_str()) || valid.iter().filter(|other| *other == name).count() > 1
        };
        let part = if fits(tool, name) || (name.len() <= room && !is_shared()) {
            name.clone()
        } else {
            let hash = &hex(tool)[..HASH];
            format!("{}_{hash}", cut(name, room - HASH - 1))
        };
        format!("{slug}{SEPARATOR}{part}")
    });
    names.collect()
}

fn sanitized(tool: &str) -> String {
    let is_valid = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    tool.chars()
        .map(|c| if is_valid(c) { c } else { '_' })
        .collect()
}

/// "Server · tool". The tool's own name, not its title: titles may be the same.
pub fn shown(server: &str, tool: &str) -> String {
    format!("{} · {}", readable(server), readable(tool))
}

/// Makes equal names differ by what the model calls the tool.
pub fn distinguish(shown: &mut [(String, String)]) {
    let mut seen = HashSet::new();
    let mut shared = HashSet::new();
    for (name, _) in shown.iter() {
        if !seen.insert(name.clone()) {
            shared.insert(name.clone());
        }
    }
    for (name, wire) in shown {
        if shared.contains(name) {
            *name = format!("{name} [{wire}]");
        }
    }
}

/// Without characters that would show something else than what is there.
pub fn readable(name: &str) -> String {
    let mut shown: String = name
        .chars()
        .filter(|&c| !c.is_control() && !is_invisible(c))
        .take(MAX_SHOWN + 1)
        .collect();
    if let Some((end, _)) = shown.char_indices().nth(MAX_SHOWN) {
        shown.truncate(end);
        shown.push('…');
    }
    shown
}

/// `text` with such characters written as `\u{…}`, for what the user has to check.
pub fn escaped(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() || is_invisible(c) {
            shown.extend(c.escape_unicode());
        } else {
            shown.push(c);
        }
    }
    shown
}

/// Direction marks and other characters without a width.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e007f}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_characters_are_written_out() {
        assert_eq!(escaped("rm\u{202e} x\ny é"), "rm\\u{202e} x\\u{a}y é");
    }

    #[test]
    fn slugs_are_short_and_unique() {
        for (names, expected) in [
            (&["GitHub", "GitLab"][..], &["github", "gitlab"][..]),
            (
                &["GitHub", "github!", "GITHUB"],
                &["github", "github_2", "github_3"],
            ),
            (&["1Password"], &["_1password"]),
            (&["My  Files - home"], &["my_files_home"]),
            (&["", "日本", "--"], &["server", "server_2", "server_3"]),
            (
                &["A very long server name", "A very long server too"],
                &["a_very_long_serv", "a_very_long_se_2"],
            ),
            (&["a_2", "a", "a"], &["a_2", "a", "a_3"]),
        ] {
            assert_eq!(slugs(names.iter().copied()), expected);
        }
    }

    #[test]
    fn tools_keep_their_names_if_possible() {
        let long = "a".repeat(120);
        let long_hash = &hex(&long)[..6];
        for (tools, expected) in [
            (&["search"][..], &["s__search".to_owned()][..]),
            (&["files.read"], &["s__files_read".into()]),
            (
                &[long.as_str()],
                &[format!("s__{}_{long_hash}", "a".repeat(54))],
            ),
            (
                &["a.b", "a_b", "a b"],
                &[
                    format!("s__a_b_{}", &hex("a.b")[..6]),
                    "s__a_b".into(),
                    format!("s__a_b_{}", &hex("a b")[..6]),
                ],
            ),
        ] {
            assert_eq!(wire_names("s", tools), expected);
        }
    }

    #[test]
    fn every_name_is_accepted_everywhere() {
        let long = "x".repeat(200);
        let tools = [
            "googleSearch",
            "googleSearchRetrieval",
            "codeExecution",
            "urlContext",
            "-dash",
            "9lives",
            "",
            "ünïcode",
            &long,
            "_",
            "a__b",
        ];
        let servers = [
            "",
            "1",
            "-",
            "google search",
            "a",
            "a_",
            "A__b",
            &long,
            "codeExecution",
        ];
        let mut all = HashSet::new();
        for slug in slugs(servers) {
            assert!(!slug.contains(SEPARATOR), "{slug}");
            for name in wire_names(&slug, &tools) {
                assert!(name.len() <= MAX_NAME, "{name}");
                assert!(name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'));
                assert!(
                    name.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
                );
                // genai takes some names for Gemini's built-in tools.
                assert!(!tools[..4].contains(&name.as_str()));
                assert!(all.insert(name.clone()), "{name} twice");
            }
        }
    }

    #[test]
    fn shown_names_differ_and_hide_nothing() {
        assert_eq!(shown("GitHub", "search"), "GitHub · search");
        assert_eq!(shown("Git\u{202e}Hub", "a\nb\u{200b}"), "GitHub · ab");
        assert_eq!(readable(&"é".repeat(200)).chars().count(), MAX_SHOWN + 1);

        let mut names = vec![
            (shown("A", "b · c"), "a__b".to_owned()),
            (shown("A · b", "c"), "a_b__c".to_owned()),
            (shown("A", "d"), "a__d".to_owned()),
        ];
        distinguish(&mut names);
        let names: Vec<_> = names.into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["A · b · c [a__b]", "A · b · c [a_b__c]", "A · d"]);
    }
}
