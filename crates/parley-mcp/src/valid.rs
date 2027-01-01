//! What can work as a server.

use parley_core::mcp::Transport;
use parley_core::os::Os;
use url::Url;

/// The error is for the user.
pub fn check(transport: &Transport) -> Result<(), String> {
    match transport {
        Transport::Stdio { env, .. } => {
            let is_valid = |name: &str| !name.contains(['=', '\0']);
            let ignores_case = Os::current() == Os::Windows;
            let names = env.iter().map(|var| var.name.as_str());
            check_names(names, "variable", ignores_case, is_valid)
        }
        Transport::Http { url, headers } => {
            let url = Url::parse(url).ok();
            let is_web = |url: &Url| matches!(url.scheme(), "http" | "https") && url.has_host();
            if !url.as_ref().is_some_and(is_web) {
                return Err("The URL must begin with http:// or https://.".into());
            }
            let is_valid = |name: &str| name.chars().all(is_header_char);
            let names = headers.iter().map(String::as_str);
            check_names(names, "header", true, is_valid)
        }
    }
}

fn check_names<'a>(
    names: impl Iterator<Item = &'a str>,
    what: &str,
    ignores_case: bool,
    is_valid: impl Fn(&str) -> bool,
) -> Result<(), String> {
    let mut seen = Vec::<&str>::new();
    for name in names {
        if name.is_empty() {
            return Err(format!("A {what} has no name."));
        }
        if !is_valid(name) {
            return Err(format!("“{name}” is not a valid name of a {what}."));
        }
        let is_same =
            |other: &&str| **other == *name || (ignores_case && other.eq_ignore_ascii_case(name));
        if seen.iter().any(is_same) {
            return Err(format!("There are two {what}s named {name}."));
        }
        seen.push(name);
    }
    Ok(())
}

/// Of a token in RFC 9110.
fn is_header_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

#[cfg(test)]
mod tests {
    use parley_core::mcp::EnvVar;

    use super::*;

    fn http(url: &str, headers: &[&str]) -> Transport {
        Transport::Http {
            url: url.into(),
            headers: headers.iter().map(|&name| name.into()).collect(),
        }
    }

    fn with_env(names: &[&str]) -> Transport {
        let var = |&name: &&str| EnvVar {
            name: name.into(),
            value: None,
        };
        Transport::Stdio {
            command: "x".into(),
            args: vec![],
            cwd: None,
            env: names.iter().map(var).collect(),
        }
    }

    #[test]
    fn names_and_addresses() {
        for (transport, expected) in [
            (http("https://a.b/mcp", &["X-Api", "Authorization"]), true),
            (http("a.b", &[]), false),
            (http("file:///x", &[]), false),
            (http("https://a", &["a b"]), false),
            (http("https://a", &["X-Api", "x-api"]), false),
            (with_env(&["A", "B"]), true),
            (with_env(&["A", "A"]), false),
            (with_env(&["A=B"]), false),
            (with_env(&[""]), false),
            // Often both are set, as programs read either.
            (with_env(&["HTTP_PROXY", "http_proxy"]), !cfg!(windows)),
        ] {
            assert_eq!(check(&transport).is_ok(), expected, "{transport:?}");
        }
    }
}
