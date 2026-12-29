//! Main window geometry: restoring it on open and tracking changes to save.

use iced::window::Position;
use iced::{Point, Rectangle, Size};
use parley_core::settings::WindowGeometry;

pub const DEFAULT_SIZE: Size = Size::new(1000.0, 700.0);
pub const MIN_SIZE: Size = Size::new(720.0, 480.0);
/// Larger sizes are damage in the settings file; X11 fails above 65535
/// physical pixels.
const MAX_SIDE: f32 = 16384.0;

/// Approximate; sizes do not include the title bar.
const TITLE_BAR_HEIGHT: f32 = 32.0;
/// Distance of the probed title-bar points from the window's edges.
const TITLE_BAR_INSET: f32 = 16.0;

/// Windows parks minimized windows at (-32000, -32000) physical pixels; this is
/// that position at the largest display scale (500 %).
const PARKED: f32 = -32000.0 / 5.0;

/// Unlike [`Position::Centered`], keeps the title bar of a window larger than
/// the monitor on it, and clear of a taskbar if the work area is known. On macOS
/// the default position is `AppKit`'s centering; iced's is off when screens have
/// different scales.
fn centered(window: Size, work_area: Option<Rectangle>) -> Position {
    if cfg!(target_os = "macos") {
        return Position::Default;
    }
    work_area.map_or(
        Position::SpecificWith(|window, monitor| {
            centered_in(window, Rectangle::with_size(monitor))
        }),
        |area| Position::Specific(centered_in(window, area)),
    )
}

fn centered_in(window: Size, area: Rectangle) -> Point {
    let height = window.height + TITLE_BAR_HEIGHT;
    Point::new(
        area.x + ((area.width - window.width) / 2.0).max(0.0),
        area.y + ((area.height - height) / 2.0).max(0.0),
    )
}

/// [`DEFAULT_SIZE`], or less where the primary monitor's work area is smaller.
fn default_size(work_area: Option<Rectangle>) -> Size {
    let room = work_area.map_or(DEFAULT_SIZE, |area| {
        Size::new(area.width, area.height - TITLE_BAR_HEIGHT)
    });
    DEFAULT_SIZE.min(room).max(MIN_SIZE)
}

/// What [`restore`] needs to know about the monitors.
#[derive(Debug, Clone, Copy, Default)]
pub struct Desktop {
    /// The primary monitor without taskbars, in logical pixels.
    pub work_area: Option<Rectangle>,
    /// See `parley_platform::display::new_window_scale`.
    pub new_window_scale: Option<f32>,
}

fn scaled(point: Point, scale: f32) -> Point {
    Point::new(point.x * scale, point.y * scale)
}

/// Size and position to open the window with. The window is centered when no
/// position is saved or its title bar would not be visible.
pub fn restore(
    saved: Option<WindowGeometry>,
    desktop: Desktop,
    is_visible: impl Fn(Point) -> bool,
) -> (Size, Position) {
    let Some(saved) = saved else {
        let size = default_size(desktop.work_area);
        return (size, centered(size, desktop.work_area));
    };
    // False for NaN too.
    let size = if saved.width <= MAX_SIDE && saved.height <= MAX_SIDE {
        Size::new(saved.width, saved.height).max(MIN_SIZE)
    } else {
        default_size(desktop.work_area)
    };
    let new_scale = desktop.new_window_scale.unwrap_or(1.0);
    let scale = saved
        .scale
        .filter(|s| desktop.new_window_scale.is_some() && s.is_finite() && *s > 0.0)
        .unwrap_or(new_scale);
    let position = saved
        .x
        .zip(saved.y)
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .map(|(x, y)| Point::new(x, y))
        .filter(|corner| {
            // Either end or the middle: enough of the title bar to drag it.
            [
                TITLE_BAR_INSET,
                size.width / 2.0,
                size.width - TITLE_BAR_INSET,
            ]
            .into_iter()
            .map(|dx| Point::new(corner.x + dx, corner.y + TITLE_BAR_INSET))
            .any(|point| is_visible(scaled(point, scale)))
        })
        .map(|corner| scaled(corner, scale / new_scale));
    let position = position.map_or_else(|| centered(size, desktop.work_area), Position::Specific);
    (size, position)
}

/// Where to move a window, in its own logical pixels, that opened at `actual`
/// because it was created on a monitor (one of `monitor_scales`) whose scale is
/// not `new_window_scale`, which `requested` is meant for. `None` if it is in
/// place or was placed elsewhere (by the user or a tool).
pub fn correction(
    requested: Point,
    new_window_scale: f32,
    monitor_scales: &[f32],
    actual: Point,
    scale: f32,
) -> Option<Point> {
    let wanted = scaled(requested, new_window_scale);
    let opened = scaled(actual, scale);
    // Positions are rounded to physical pixels.
    let opened_at = |point: Point| opened.distance(point) <= 2.0;
    let is_wrongly_scaled = !opened_at(wanted)
        && monitor_scales
            .iter()
            .any(|&other| opened_at(scaled(requested, other)));
    is_wrongly_scaled.then(|| scaled(wanted, 1.0 / scale))
}

/// Follows an open main window's geometry between saves.
#[derive(Debug)]
pub struct Tracker {
    current: WindowGeometry,
    /// Saved with positions; `None` where they do not depend on it.
    scale: Option<f32>,
    unsaved: bool,
}

impl Tracker {
    /// Starts from the first reading after opening, which is not a change to
    /// save: it can differ from `saved` only because of how the window opened.
    /// Without a position (Wayland), the `saved` one is kept.
    pub fn new(
        saved: Option<WindowGeometry>,
        size: Size,
        position: Option<Point>,
        scale: Option<f32>,
    ) -> Self {
        let mut tracker = Self {
            current: saved.unwrap_or(WindowGeometry {
                width: DEFAULT_SIZE.width,
                height: DEFAULT_SIZE.height,
                x: None,
                y: None,
                scale: None,
            }),
            scale,
            unsaved: false,
        };
        tracker.current = tracker.with(Some(size), position);
        tracker
    }

    /// Returns whether there is something new to save.
    pub fn resized(&mut self, size: Size) -> bool {
        self.change(self.with(Some(size), None))
    }

    pub fn width(&self) -> f32 {
        self.current.width
    }

    /// Returns whether there is something new to save.
    pub fn moved(&mut self, position: Point) -> bool {
        self.change(self.with(None, Some(position)))
    }

    /// The window's scale changed; positions reported from now on use it.
    pub fn rescaled(&mut self, scale: Option<f32>) {
        self.scale = scale;
    }

    /// The geometry, if it changed since the last call.
    pub fn take_unsaved(&mut self) -> Option<WindowGeometry> {
        std::mem::take(&mut self.unsaved).then_some(self.current)
    }

    fn change(&mut self, next: WindowGeometry) -> bool {
        let changed = next != self.current;
        self.current = next;
        self.unsaved |= changed;
        changed
    }

    /// The current geometry with the given parts replaced, except for the
    /// values Windows reports for a minimized window.
    fn with(&self, size: Option<Size>, position: Option<Point>) -> WindowGeometry {
        let mut next = self.current;
        if let Some(size) = size.filter(|s| s.width > 0.0 && s.height > 0.0) {
            (next.width, next.height) = (size.width, size.height);
        }
        if let Some(p) = position.filter(|p| p.x > PARKED || p.y > PARKED) {
            (next.x, next.y, next.scale) = (Some(p.x), Some(p.y), self.scale);
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVED: WindowGeometry = WindowGeometry {
        width: 1200.0,
        height: 800.0,
        x: Some(50.0),
        y: Some(60.0),
        scale: None,
    };

    fn with_work_area(area: Size) -> Desktop {
        Desktop {
            work_area: Some(Rectangle::with_size(area)),
            ..Desktop::default()
        }
    }

    fn is_centered(position: Position) -> bool {
        !matches!(position, Position::Specific(_))
    }

    #[test]
    fn default_size_fits_the_work_area() {
        for (area, expected) in [
            (Size::new(1920.0, 1040.0), DEFAULT_SIZE),
            // 1366x768 at 125 %, minus the taskbar.
            (Size::new(1093.0, 574.0), Size::new(1000.0, 542.0)),
            (Size::new(640.0, 400.0), MIN_SIZE),
        ] {
            assert_eq!(restore(None, with_work_area(area), |_| true).0, expected);
        }
    }

    #[test]
    fn missing_geometry_opens_default_size_centered() {
        let (size, position) = restore(None, Desktop::default(), |_| true);
        assert_eq!(size, DEFAULT_SIZE);
        assert!(is_centered(position));
    }

    #[test]
    fn centering_keeps_the_title_bar_in_the_area() {
        let area = Rectangle::with_size(Size::new(1093.0, 614.0));
        assert_eq!(centered_in(DEFAULT_SIZE, area), Point::new(46.5, 0.0));
        assert_eq!(centered_in(MIN_SIZE, area), Point::new(186.5, 51.0));
        assert_eq!(centered_in(Size::new(2400.0, 1300.0), area), Point::ORIGIN);
    }

    #[test]
    fn first_window_does_not_overlap_the_taskbar() {
        // Taskbar at the bottom, top and left.
        for (x, y, width, height) in [
            (0.0, 0.0, 1280.0, 672.0),
            (0.0, 40.0, 1366.0, 728.0),
            (60.0, 0.0, 1306.0, 768.0),
        ] {
            let area = Rectangle::new(Point::new(x, y), Size::new(width, height));
            let size = default_size(Some(area));
            let corner = centered_in(size, area);
            assert!(corner.x >= x && corner.y >= y, "{area:?}: {corner:?}");
            assert!(corner.x + size.width <= x + width, "{area:?}");
            let bottom = corner.y + TITLE_BAR_HEIGHT + size.height;
            assert!(bottom <= y + height, "{area:?}: {bottom}");
        }
    }

    #[test]
    fn position_is_saved_with_the_scale_it_was_reported_in() {
        let mut tracker = Tracker::new(None, MIN_SIZE, Some(Point::new(1400.0, 100.0)), Some(1.5));
        assert_eq!(tracker.current.scale, Some(1.5));
        tracker.rescaled(Some(1.0));
        assert_eq!(
            tracker.current.scale,
            Some(1.5),
            "the position is still old"
        );
        tracker.moved(Point::new(300.0, 90.0));
        assert_eq!(
            (tracker.current.x, tracker.current.scale),
            (Some(300.0), Some(1.0))
        );
    }

    #[test]
    fn scaled_position_keeps_its_physical_place() {
        // Physical (2100, 150) on a 150 % monitor right of the primary one.
        let saved = WindowGeometry {
            x: Some(1400.0),
            y: Some(100.0),
            scale: Some(1.5),
            ..SAVED
        };
        for (primary, expected) in [(1.0, 2100.0), (1.5, 1400.0), (2.0, 1050.0)] {
            let desktop = Desktop {
                new_window_scale: Some(primary),
                ..Desktop::default()
            };
            let on_right_monitor = |p: Point| p.x >= 1920.0;
            let (_, position) = restore(Some(saved), desktop, on_right_monitor);
            assert!(
                matches!(position, Position::Specific(p) if (p.x - expected).abs() < 0.01),
                "{position:?}"
            );
        }
    }

    #[test]
    fn title_bar_is_looked_up_in_physical_pixels() {
        // Fully on an unplugged 100 % monitor left of a 200 % primary one.
        let saved = WindowGeometry {
            x: Some(-1500.0),
            scale: Some(1.0),
            ..SAVED
        };
        let desktop = Desktop {
            new_window_scale: Some(2.0),
            ..Desktop::default()
        };
        assert!(is_centered(restore(Some(saved), desktop, |p| p.x >= 0.0).1));
    }

    #[test]
    fn wrongly_scaled_position_is_corrected() {
        let requested = Point::new(300.0, 90.0);
        let at = |x, y, scale| correction(requested, 1.0, &[1.0, 1.5], Point::new(x, y), scale);
        assert_eq!(at(300.4, 89.6, 1.0), None);
        // Created on a 150 % monitor: opened at physical (450, 135).
        assert_eq!(at(300.0, 90.0, 1.5), Some(Point::new(200.0, 60.0)));
        // Moved elsewhere by the user or a window tool.
        assert_eq!(at(300.0, 400.0, 1.0), None);
        assert_eq!(at(600.0, 180.0, 1.0), None, "no monitor has 200 %");
        assert_eq!(at(0.0, 0.0, 1.0), None);
    }

    #[test]
    fn valid_geometry_is_kept() {
        let (size, position) = restore(Some(SAVED), Desktop::default(), |_| true);
        assert_eq!(size, Size::new(1200.0, 800.0));
        assert!(matches!(position, Position::Specific(p) if p == Point::new(50.0, 60.0)));
    }

    #[test]
    fn size_is_at_least_the_minimum() {
        let small = WindowGeometry {
            width: 10.0,
            height: 900.0,
            ..SAVED
        };
        assert_eq!(
            restore(Some(small), Desktop::default(), |_| true).0,
            Size::new(720.0, 900.0)
        );
    }

    #[test]
    fn invisible_or_missing_position_is_centered() {
        let no_position = WindowGeometry { y: None, ..SAVED };
        for (saved, visible) in [(SAVED, false), (no_position, true)] {
            let (size, position) = restore(Some(saved), Desktop::default(), |_| visible);
            assert_eq!(size, Size::new(1200.0, 800.0));
            assert!(is_centered(position), "{saved:?}");
        }
    }

    #[test]
    fn partly_visible_title_bar_is_kept() {
        // Dragged off the left edge: only its right end is on the monitor.
        let saved = WindowGeometry {
            x: Some(-1100.0),
            ..SAVED
        };
        let (_, position) = restore(Some(saved), Desktop::default(), |p| {
            p.x >= 0.0 && p.y >= 0.0
        });
        assert!(matches!(position, Position::Specific(_)));
    }

    #[test]
    fn damaged_values_are_ignored() {
        for width in [f32::NAN, f32::INFINITY, 100_000.0] {
            let broken = WindowGeometry {
                width,
                x: Some(f32::NAN),
                ..SAVED
            };
            let (size, position) = restore(Some(broken), Desktop::default(), |_| true);
            assert_eq!(size, DEFAULT_SIZE);
            assert!(is_centered(position));
        }
    }

    #[test]
    fn placement_is_known_but_not_unsaved() {
        let mut tracker = Tracker::new(None, DEFAULT_SIZE, Some(Point::new(5.0, 6.0)), None);
        assert_eq!(tracker.take_unsaved(), None);

        // Repeating the known values changes nothing.
        assert!(!tracker.resized(DEFAULT_SIZE));
        assert!(!tracker.moved(Point::new(5.0, 6.0)));
        assert_eq!(tracker.take_unsaved(), None);

        assert!(tracker.resized(Size::new(800.0, 600.0)));
        let expected = WindowGeometry {
            width: 800.0,
            height: 600.0,
            x: Some(5.0),
            y: Some(6.0),
            scale: None,
        };
        assert_eq!(tracker.take_unsaved(), Some(expected));
        assert_eq!(tracker.take_unsaved(), None);
    }

    #[test]
    fn placement_without_position_keeps_the_saved_one() {
        let tracker = Tracker::new(Some(SAVED), DEFAULT_SIZE, None, None);
        assert_eq!(tracker.current.x, SAVED.x);
        assert_eq!(tracker.current.y, SAVED.y);
    }

    #[test]
    fn minimizing_on_windows_is_not_a_change() {
        let size = Size::new(SAVED.width, SAVED.height);
        let mut tracker = Tracker::new(Some(SAVED), size, None, None);
        for scale in [1.0, 1.5, 5.0] {
            assert!(!tracker.moved(Point::new(-32000.0 / scale, -32000.0 / scale)));
        }
        assert!(!tracker.resized(Size::ZERO));
        // A monitor far to the left is fine.
        assert!(tracker.moved(Point::new(-7000.0, 10.0)));
    }
}
