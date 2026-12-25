//! OS integrations behind small, testable interfaces.

pub mod clipboard;
pub mod dialogs;
pub mod display;
pub mod focus;
pub mod loopback;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod opener;
pub mod secrets;
pub mod single_instance;
pub mod tray;
#[cfg(windows)]
pub mod windows;
