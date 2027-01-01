//! MCP servers: starts them, lists their tools and calls them.

mod connection;
mod content;
mod import;
mod manager;
mod names;
mod output;
mod path;
mod process;
mod secrets;

pub use import::{ImportEntry, check_url, looks_secret, parse_import, unique_name};
pub use manager::{Event, Mcp, Pending, ServerStatus};
pub use secrets::{SecretSource, Secrets};
