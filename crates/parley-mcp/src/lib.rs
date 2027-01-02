//! MCP servers: starts them, lists their tools and calls them.

pub mod command_line;
mod connection;
mod content;
pub mod form;
mod import;
mod input;
mod manager;
mod names;
mod oauth;
mod output;
mod path;
mod process;
mod resources;
pub mod sampling;
mod secrets;
mod valid;

/// Log targets that begin with this must be off: they may log tokens and codes. What
/// matters is logged again as `mcp`.
pub const UNSAFE_LOG_TARGET: &str = "rmcp::transport";

pub use import::{ImportEntry, looks_secret, parse_import};
pub use input::{CANCELLED_BY_SERVER, InputAnswer, InputId, InputKind, InputRequest, UrlRequest};
pub use manager::{ChatServer, Event, Mcp, Pending, SearchPath, ServerStatus, SignIn};
pub use resources::{
    Argument, Completed, Completion, Listed, Prompt, PromptContent, PromptMessage, Resource,
    Resources, Template, Variable, file_name,
};
pub use secrets::{SecretSource, Secrets};
pub use valid::check;
