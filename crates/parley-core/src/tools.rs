//! Tools that models can call. Who offers them implements [`ToolRegistry`].

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use serde_json::Value;

use crate::domain::{ResourceRef, SessionId};
use crate::mcp::{ServerId, ToolOverrides};

/// A tool as the model sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema of the arguments, which are an object.
    pub input_schema: Value,
}

impl ToolSpec {
    /// Every provider accepts such a name: `^[a-zA-Z0-9_-]{1,64}$`.
    pub fn has_valid_name(&self) -> bool {
        valid_name(&self.name) == self.name
    }
}

/// Of a name; all its characters are ASCII.
pub const MAX_NAME: usize = 64;

/// Every provider accepts it in a name.
pub fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// What to send for the name of a call in the history: models make up names which
/// providers refuse.
pub(crate) fn valid_name(name: &str) -> Cow<'_, str> {
    if name.is_empty() {
        "unknown".into()
    } else if name.len() <= MAX_NAME && name.chars().all(is_name_char) {
        name.into()
    } else {
        let valid = name.chars().map(|c| if is_name_char(c) { c } else { '_' });
        valid.take(MAX_NAME).collect::<String>().into()
    }
}

/// Whether the user is asked before a tool runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Approval {
    #[default]
    Ask,
    /// Only if the user chose it for this tool.
    AlwaysAllow,
}

/// A tool as the user sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolDef {
    pub spec: ToolSpec,
    pub approval: Approval,
    pub display_name: String,
    /// Who runs it. An answer to a card is for this one only: another tool may get
    /// the name.
    pub origin: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolOutput {
    pub content: Vec<ToolContent>,
    /// The tool ran and reports a failure.
    pub is_error: bool,
    /// What the content has or refers to, for the user.
    pub resources: Vec<ResourceRef>,
}

impl ToolOutput {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![ToolContent::Text(text.into())],
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolContent {
    Text(String),
    Image { media_type: String, bytes: Vec<u8> },
}

/// Why a call gave no result; the text is for the model and the user.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolError {
    Failed(String),
    /// It did not run. It can, once the user has signed in to this server.
    SignInRequired(SignInWanted),
}

/// A server that wants the user to sign in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInWanted {
    pub server: ServerId,
    /// For the user.
    pub name: String,
}

impl fmt::Display for SignInWanted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sign-in required for {}", self.name)
    }
}

impl From<String> for ToolError {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

impl From<&str> for ToolError {
    fn from(error: &str) -> Self {
        error.to_owned().into()
    }
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Failed(error) => f.write_str(error),
            Self::SignInRequired(wanted) => wanted.fmt(f),
        }
    }
}

/// Offers tools and runs them. It limits the time and the size of results.
#[async_trait::async_trait]
pub trait ToolRegistry: Send + Sync {
    /// Those a chat with these settings can use now. Called often and while
    /// drawing: only reads what is known.
    fn tools(&self, chat: &ToolOverrides) -> Arc<[ToolDef]>;

    /// Whether [`Self::prepare`] may find more tools for the chat.
    fn must_prepare(&self, _chat: &ToolOverrides) -> bool {
        false
    }

    /// Finds out which tools the chat has, before a turn. Dropping the future
    /// gives up.
    async fn prepare(&self, _chat: &ToolOverrides) {}

    /// Runs a tool the user allowed, if it still is of this [`ToolDef::origin`]. It must end, and an error must say so if the
    /// tool may have run. Dropping the future cancels the call.
    async fn call(
        &self,
        session: SessionId,
        name: &str,
        origin: &str,
        input: Value,
    ) -> Result<ToolOutput, ToolError>;

    /// The user's choice for the tool of this origin, from now on; the registry stores
    /// it.
    fn set_approval(&self, name: &str, origin: &str, approval: Approval);
}

#[cfg(any(test, feature = "test-support"))]
pub use fake::{Answer, FakeToolRegistry};

#[cfg(any(test, feature = "test-support"))]
mod fake {
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use std::time::Duration;

    use serde_json::json;

    use super::{
        Approval, Arc, SessionId, ToolDef, ToolError, ToolOutput, ToolOverrides, ToolRegistry,
        ToolSpec, Value,
    };

    /// What a call gives, and after which time.
    #[derive(Debug, Clone)]
    pub struct Answer {
        pub delay: Duration,
        pub result: Result<ToolOutput, ToolError>,
    }

    impl From<Result<ToolOutput, ToolError>> for Answer {
        fn from(result: Result<ToolOutput, ToolError>) -> Self {
            Self {
                delay: Duration::ZERO,
                result,
            }
        }
    }

    #[derive(Debug, Default)]
    struct State {
        tools: Vec<ToolDef>,
        answers: HashMap<String, VecDeque<Answer>>,
        calls: Vec<(String, Value)>,
        /// Offered once they are prepared, after this time.
        unprepared: Option<(Vec<ToolDef>, Duration)>,
        /// The latest one asked for.
        chat: ToolOverrides,
    }

    /// Gives scripted answers, or the arguments as text, and records the calls.
    #[derive(Debug, Default)]
    pub struct FakeToolRegistry(Mutex<State>);

    impl FakeToolRegistry {
        /// Tools with these names, each asking first.
        pub fn new(names: &[&str]) -> Self {
            let fake = Self::default();
            fake.offer(names);
            fake
        }

        /// From now on only these, each asking first.
        pub fn offer(&self, names: &[&str]) {
            self.state().tools = Self::named(names);
        }

        /// From now on only these, once they were prepared for this long.
        pub fn offer_prepared(&self, names: &[&str], takes: Duration) {
            let mut state = self.state();
            state.tools.clear();
            state.unprepared = Some((Self::named(names), takes));
        }

        /// The choice of the chat whose tools were last asked for.
        pub fn chat(&self) -> ToolOverrides {
            self.state().chat.clone()
        }

        fn named(names: &[&str]) -> Vec<ToolDef> {
            names
                .iter()
                .map(|name| ToolDef {
                    spec: ToolSpec {
                        name: (*name).into(),
                        description: format!("Runs {name}"),
                        input_schema: json!({
                            "type": "object",
                            "properties": {"q": {"type": "string"}},
                        }),
                    },
                    approval: Approval::Ask,
                    display_name: format!("Fake: {name}"),
                    origin: "fake".into(),
                })
                .collect()
        }

        /// Another one has the names now.
        pub fn set_origin(&self, origin: &str) {
            for tool in &mut self.state().tools {
                origin.clone_into(&mut tool.origin);
            }
        }

        /// The next one of this tool.
        pub fn answer(&self, name: &str, answer: impl Into<Answer>) {
            let mut state = self.state();
            let answers = state.answers.entry(name.into()).or_default();
            answers.push_back(answer.into());
        }

        /// The calls so far, also those that were cancelled.
        pub fn calls(&self) -> Vec<(String, Value)> {
            self.state().calls.clone()
        }

        fn state(&self) -> MutexGuard<'_, State> {
            self.0.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    #[async_trait::async_trait]
    impl ToolRegistry for FakeToolRegistry {
        fn tools(&self, chat: &ToolOverrides) -> Arc<[ToolDef]> {
            let mut state = self.state();
            state.chat = chat.clone();
            state.tools.clone().into()
        }

        fn must_prepare(&self, _chat: &ToolOverrides) -> bool {
            self.state().unprepared.is_some()
        }

        async fn prepare(&self, _chat: &ToolOverrides) {
            let takes = self.state().unprepared.as_ref().map(|(_, takes)| *takes);
            tokio::time::sleep(takes.unwrap_or_default()).await;
            let mut state = self.state();
            if let Some((tools, _)) = state.unprepared.take() {
                state.tools = tools;
            }
        }

        async fn call(
            &self,
            _session: SessionId,
            name: &str,
            _origin: &str,
            input: Value,
        ) -> Result<ToolOutput, ToolError> {
            let answer = {
                let mut state = self.state();
                state.calls.push((name.into(), input.clone()));
                let answers = state.answers.get_mut(name);
                answers.and_then(VecDeque::pop_front)
            };
            let answer = answer.unwrap_or_else(|| Ok(ToolOutput::text(input.to_string())).into());
            tokio::time::sleep(answer.delay).await;
            answer.result
        }

        fn set_approval(&self, name: &str, _origin: &str, approval: Approval) {
            let mut state = self.state();
            for tool in state.tools.iter_mut().filter(|t| t.spec.name == name) {
                tool.approval = approval;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;
    use tokio::time::Instant;

    use super::*;

    #[test]
    fn valid_names() {
        for (name, expected) in [
            ("a", true),
            ("files__read-File_2", true),
            (&"a".repeat(64), true),
            ("", false),
            (&"a".repeat(65), false),
            ("a b", false),
            ("a.b", false),
            ("ä", false),
        ] {
            let spec = ToolSpec {
                name: name.into(),
                description: String::new(),
                input_schema: json!({}),
            };
            assert_eq!(spec.has_valid_name(), expected, "{name:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_fake_follows_its_script() {
        let fake = FakeToolRegistry::new(&["a", "b"]);
        let session = SessionId::generate();
        let failed = ToolError::Failed("no".into());
        fake.answer("a", Ok(ToolOutput::text("one")));
        fake.answer("a", Err(failed.clone()));
        fake.answer(
            "b",
            Answer {
                delay: Duration::from_secs(3),
                result: Ok(ToolOutput::text("late")),
            },
        );
        let call = |name| fake.call(session, name, "fake", json!({"q": 1}));
        assert_eq!(call("a").await, Ok(ToolOutput::text("one")));
        assert_eq!(call("a").await, Err(failed));
        assert_eq!(call("a").await, Ok(ToolOutput::text(r#"{"q":1}"#)));
        let start = Instant::now();
        assert_eq!(call("b").await, Ok(ToolOutput::text("late")));
        assert_eq!(start.elapsed(), Duration::from_secs(3));
        assert_eq!(fake.calls().len(), 4);
        fake.set_approval("b", "fake", Approval::AlwaysAllow);
        let approvals: Vec<_> = fake
            .tools(&ToolOverrides::default())
            .iter()
            .map(|t| t.approval)
            .collect();
        assert_eq!(approvals, [Approval::Ask, Approval::AlwaysAllow]);
    }
}
