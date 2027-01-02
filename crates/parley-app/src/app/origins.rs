//! macOS: windows opened from the menu bar while another app was in front.

use std::collections::HashMap;
use std::time::Duration;

use iced::{Task, window};
use parley_platform::focus;

/// The app (process ID) each window was opened from, to go back to it when the
/// window closes: macOS would bring Parley's next window to front instead.
#[derive(Debug, Default)]
pub struct Origins(HashMap<window::Id, Origin>);

#[derive(Debug)]
struct Origin {
    app: i32,
    was_focused: bool,
}

impl Origins {
    /// `front`: the other app in front; `None` if that is Parley.
    pub fn shown(&mut self, id: window::Id, front: Option<i32>) {
        if let Some(app) = front {
            let was_focused = false;
            self.0.insert(id, Origin { app, was_focused });
        }
    }

    /// Who goes on in another window stays in Parley. Activating Parley may focus
    /// another window just before the one that is shown: that does not count.
    pub fn focused(&mut self, id: window::Id) {
        self.0
            .retain(|window, origin| *window == id || !origin.was_focused);
        if let Some(origin) = self.0.get_mut(&id) {
            origin.was_focused = true;
        }
    }

    /// Where to go back to when this window closes.
    pub fn take(&mut self, id: window::Id) -> Option<i32> {
        self.0.remove(&id).map(|origin| origin.app)
    }
}

/// Brings `app` to front and waits until Parley is no longer active, at most 300 ms.
pub fn go_back<T: Send + 'static>(app: i32) -> Task<T> {
    Task::future(async move {
        if !focus::bring_to_front(app) {
            return;
        }
        for _ in 0..30 {
            if !focus::is_active() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tracing::debug!("still active");
    })
    .discard()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_goes_back_unless_another_window_was_used() {
        let (about, main) = (window::Id::unique(), window::Id::unique());
        let mut origins = Origins::default();
        origins.shown(about, Some(7));
        origins.focused(about);
        assert_eq!(origins.take(about), Some(7));
        assert_eq!(origins.take(about), None, "once");

        origins.shown(about, Some(7));
        origins.focused(about);
        origins.focused(main);
        assert_eq!(origins.take(about), None);

        // Activating Parley focuses its last window first.
        origins.shown(about, Some(7));
        origins.focused(main);
        origins.focused(about);
        assert_eq!(origins.take(about), Some(7));

        // Opened from Parley itself.
        origins.shown(about, None);
        assert_eq!(origins.take(about), None);
    }
}
