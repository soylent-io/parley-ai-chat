//! Window icons on Windows; elsewhere they come from the app bundle or the desktop entry.

use iced::{Task, window};

use crate::app::Message;

/// The app icon for window creation: the window shows before
/// [`crate::app::Effect::SetWindowIcon`] runs.
#[cfg(windows)]
pub fn at_creation() -> Option<window::Icon> {
    let asset = parley_platform::tray::icons::Asset {
        png: include_bytes!("../../../packaging/icons/hicolor/32x32/apps/io.soylent.parley.png"),
        template: false,
    };
    asset
        .decode()
        .and_then(|rgba| {
            window::icon::from_rgba(rgba.pixels, rgba.width, rgba.height).map_err(|e| e.to_string())
        })
        .inspect_err(|e| tracing::warn!("window icon: {e}"))
        .ok()
}

/// Gives window `id` the exe's embedded icon (see
/// [`parley_platform::windows::set_window_icon`]).
#[cfg(windows)]
pub fn set(id: window::Id) -> Task<Message> {
    use window::raw_window_handle::RawWindowHandle;
    window::run(id, |w| {
        if let Ok(RawWindowHandle::Win32(h)) = w.window_handle().map(|h| h.as_raw()) {
            if let Err(e) = parley_platform::windows::set_window_icon(h.hwnd.get()) {
                tracing::warn!("window icon: {e}");
            }
        } else {
            tracing::warn!("window icon: no Win32 window handle");
        }
    })
    .discard()
}

#[cfg(not(windows))]
pub fn set(_: window::Id) -> Task<Message> {
    Task::none()
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn creation_icon_decodes() {
        assert!(super::at_creation().is_some());
    }
}
