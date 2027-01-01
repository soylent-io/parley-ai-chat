//! MCP servers: starts them, lists their tools and calls them.

pub mod command_line;
mod connection;
mod content;
mod import;
mod manager;
mod names;
mod oauth;
mod output;
mod path;
mod process;
mod secrets;
mod valid;

/// Logs of these may have tokens, codes and what servers repeat of them. They must never
/// be written; what matters of them is logged again as `mcp`.
pub const UNSAFE_LOG_TARGET: &str = "rmcp::transport";

pub use import::{ImportEntry, looks_secret, parse_import};
pub use manager::{Event, Mcp, Pending, SearchPath, ServerStatus, SignIn};
pub use secrets::{SecretSource, Secrets};
pub use valid::check;
