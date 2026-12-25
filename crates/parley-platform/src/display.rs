//! Connected monitors. Points are in desktop coordinates: physical pixels on
//! Windows, logical ones elsewhere.

#[cfg(target_os = "macos")]
pub use crate::macos::{point_visible, work_area};
#[cfg(windows)]
pub use crate::windows::{monitor_scales, new_window_scale, point_visible, work_area};

/// Always `true`: X11 window managers move off-screen windows back and Wayland
/// ignores positions.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn point_visible(_x: f32, _y: f32) -> bool {
    true
}

/// A rectangle in logical pixels, from the primary monitor's top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The primary monitor without taskbars and docks; `None` if unknown.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn work_area() -> Option<Area> {
    None
}

/// The scale winit applies to a new window's logical position, where that is
/// not the scale the position was reported with. `None` where positions do not
/// depend on it (macOS) or it is unknown (X11: the scale of the monitor under
/// the mouse pointer, so positions are off when monitors differ in scale).
#[cfg(not(windows))]
pub fn new_window_scale() -> Option<f32> {
    None
}

/// Scales of all monitors; empty where [`new_window_scale`] is `None`.
#[cfg(not(windows))]
pub fn monitor_scales() -> Vec<f32> {
    Vec::new()
}

#[cfg(all(test, not(any(target_os = "macos", windows))))]
mod tests {
    #[test]
    fn every_point_counts_as_visible() {
        assert!(super::point_visible(-1.0e6, 1.0e6));
    }
}
