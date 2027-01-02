//! App activation, and focus hand-back for background launches: record the active app before a
//! window opens, re-activate it afterwards unless it is this app.

#[cfg(target_os = "macos")]
pub use crate::macos::{
    activate_app, bring_to_front, is_active, other_app_in_front, remember_frontmost_app,
    request_attention, restore_frontmost_app,
};
#[cfg(windows)]
pub use crate::windows::{remember_frontmost_app, restore_frontmost_app};

/// No-op: focusing a window activates the app.
#[cfg(not(target_os = "macos"))]
pub fn activate_app() {}

/// `None`: the system picks the next window well when one closes.
#[cfg(not(target_os = "macos"))]
pub fn other_app_in_front() -> Option<i32> {
    None
}

/// No-op, see [`other_app_in_front`].
#[cfg(not(target_os = "macos"))]
pub fn bring_to_front(_: i32) -> bool {
    false
}

/// Not known, see [`other_app_in_front`].
#[cfg(not(target_os = "macos"))]
pub fn is_active() -> bool {
    false
}

/// No-op: only windows can ask for attention.
#[cfg(not(target_os = "macos"))]
pub fn request_attention() {}

/// No-op: the window manager decides about focus, and we never request it.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn remember_frontmost_app() {}

/// No-op, see [`remember_frontmost_app`].
#[cfg(not(any(target_os = "macos", windows)))]
pub fn restore_frontmost_app() {}
