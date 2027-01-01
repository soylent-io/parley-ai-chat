//! What is specific to Anthropic's Messages API.
//!
//! genai derives thinking and effort from tables of model names. Parley takes
//! them from the models list instead and sends them as extra body fields, so
//! that new models work without a new genai.

pub(crate) mod layout;
pub(crate) mod models;
pub(crate) mod options;
pub(crate) mod thinking;

/// Sent as `anthropic-version`. From `2026-10-21` on no model accepts a
/// temperature.
pub(crate) const VERSION: &str = "2023-06-01";

/// The base URL with the path of the API version, which the user may have
/// entered too. Both end with `/`.
pub(crate) fn api_url(base_url: &str) -> String {
    if base_url.ends_with("/v1/") {
        base_url.to_owned()
    } else {
        format!("{base_url}v1/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_path_is_added_once() {
        for (base_url, expected) in [
            (
                "https://api.anthropic.com/",
                "https://api.anthropic.com/v1/",
            ),
            (
                "https://api.anthropic.com/v1/",
                "https://api.anthropic.com/v1/",
            ),
            ("http://gateway/claude/", "http://gateway/claude/v1/"),
            ("http://gateway/claude-v1/", "http://gateway/claude-v1/v1/"),
        ] {
            assert_eq!(api_url(base_url), expected);
        }
    }
}
