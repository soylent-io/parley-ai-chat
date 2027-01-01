//! A command with its arguments as one line.

use parley_core::os::Os;

/// The words of a line as typed by the user. The error is for the user.
pub fn split(line: &str, os: Os) -> Result<Vec<String>, String> {
    let unclosed = || "A quote is not closed.".to_owned();
    if os != Os::Windows {
        return shell_words::split(line).map_err(|_| unclosed());
    }
    // `\` is a part of paths.
    let (mut words, mut word, mut quote) = (vec![], None::<String>, None);
    for c in line.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                // May stay empty.
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        return Err(unclosed());
    }
    words.extend(word);
    Ok(words)
}

/// The line that [`split`] takes apart into these words.
pub fn join<'a>(words: impl IntoIterator<Item = &'a str>, os: Os) -> String {
    let quoted = words.into_iter().map(|word| {
        // `~` also stands for the home folder within quotes.
        let is_simple = |c: char| c.is_ascii_alphanumeric() || "-_./:=@%+,~".contains(c);
        if os != Os::Windows {
            return if !word.is_empty() && word.chars().all(is_simple) {
                word.to_owned()
            } else {
                shell_words::quote(word).into_owned()
            };
        }
        let is_plain = !word.is_empty() && !word.contains(['"', '\'']);
        if is_plain && !word.contains(char::is_whitespace) {
            word.to_owned()
        } else {
            format!("\"{}\"", word.replace('"', "\"'\"'\""))
        }
    });
    quoted.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_split_as_in_a_shell() {
        let line = r#"npx -y "a b" ~/Documents ''"#;
        for os in [Os::Linux, Os::MacOs, Os::Windows] {
            let words = split(line, os).unwrap();
            assert_eq!(words, ["npx", "-y", "a b", "~/Documents", ""]);
            assert!(split("a 'b", os).is_err());
            assert_eq!(split(" ", os), Ok(vec![]));
        }
        let path = r"C:\Tools\x.exe";
        assert_eq!(split(path, Os::Windows).unwrap(), [path]);
        assert_eq!(split(r"a\ b", Os::Linux).unwrap(), ["a b"]);
    }

    #[test]
    fn joined_words_stay_the_same() {
        let words = [
            "a",
            "",
            "b c",
            r"C:\x y\",
            r#"say "hi""#,
            "it's",
            r#"'"'"#,
            "$HOME",
            "a\nb",
        ];
        for os in [Os::Linux, Os::MacOs, Os::Windows] {
            assert_eq!(split(&join(words, os), os).unwrap(), words, "{os:?}");
        }
        for os in [Os::Linux, Os::Windows] {
            assert_eq!(join(["npx", "-y", "@a/b", "~/c"], os), "npx -y @a/b ~/c");
        }
    }
}
