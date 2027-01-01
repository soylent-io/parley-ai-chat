//! Domain model, settings and the core worker. No UI or platform dependencies.

pub mod attachment;
pub mod chat;
pub mod clock;
pub mod dirs;
pub mod domain;
pub mod endpoint;
pub mod export;
pub mod format;
pub mod launch;
pub mod llm;
pub mod markdown;
pub mod math;
pub mod mcp;
pub mod model_list;
pub mod net;
pub mod os;
mod redacted;
#[cfg(any(test, feature = "test-support"))]
pub mod samples;
pub mod schema;
pub mod search;
pub mod session_list;
pub mod settings;
pub mod store;
#[cfg(any(test, feature = "test-support"))]
pub mod test_env;
pub mod text;
pub mod tools;
pub mod version;
pub mod worker;

pub use redacted::Redacted;
