//! Window icons on Windows; elsewhere they come from the app bundle or the desktop entry.

use iced::{Task, window};

use crate::app::Message;

/// The app icon for window creation: the window shows before
/// [`crate::app::Effect::SetWindowIcon`] runs.
#[cfg(windows)]
pub fn at_creation() -> Option<window::Icon> {
    decode(include_bytes!(
        "../../../packaging/icons/hicolor/32x32/apps/io.soylent.parley.png"
    ))
    .inspect_err(|e| tracing::warn!("window icon: {e}"))
    .ok()
}

#[cfg(windows)]
fn decode(png: &[u8]) -> Result<window::Icon, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let size = reader.output_buffer_size().ok_or("icon too large")?;
    let mut pixels = vec![0; size];
    let info = reader.next_frame(&mut pixels).map_err(|e| e.to_string())?;
    pixels.truncate(info.buffer_size());
    window::icon::from_rgba(pixels, info.width, info.height).map_err(|e| e.to_string())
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
