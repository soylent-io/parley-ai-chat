//! Whether the message list follows new text.

/// In logical pixels: closer than this counts as at the end.
const END_ZONE: f32 = 24.0;

/// The message list's viewport.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    pub offset: f32,
    /// Of the viewport.
    pub height: f32,
    pub content_height: f32,
}

impl Position {
    /// Distance to the end.
    fn below(&self) -> f32 {
        self.content_height - self.height - self.offset
    }
}

#[derive(Debug, Default)]
pub struct Scroll {
    /// The user scrolled up.
    paused: bool,
    /// A match is being shown: the end, where it may be, does not mean that the
    /// user scrolled there.
    showing: bool,
    /// `None` while everything fits.
    last: Option<Position>,
    list_height: Option<f32>,
    content_height: Option<f32>,
}

impl Scroll {
    /// For another chat in the same list, which reports only new sizes.
    #[must_use]
    pub fn reset(self) -> Self {
        Self {
            list_height: self.list_height,
            content_height: self.content_height,
            ..Self::default()
        }
    }

    pub fn list_resized(&mut self, height: f32) {
        self.list_height = Some(height);
        self.check_fit();
    }

    pub fn content_resized(&mut self, height: f32) {
        self.content_height = Some(height);
        self.check_fit();
    }

    /// Once everything fits there is nothing to scroll, and no
    /// [`Self::moved`] that says so.
    pub fn check_fit(&mut self) {
        if let (Some(list), Some(content)) = (self.list_height, self.content_height)
            && content <= list
        {
            self.paused = false;
            self.last = None;
        }
    }

    pub fn is_following(&self) -> bool {
        !self.paused
    }

    /// Whether to offer "Jump to latest".
    pub fn is_away(&self) -> bool {
        self.paused && self.last.is_some_and(|last| last.below() > END_ZONE)
    }

    pub fn follow(&mut self) {
        self.paused = false;
        self.showing = false;
    }

    /// Stops following to show a match, wherever the list is now.
    pub fn show_match(&mut self) {
        self.paused = true;
        self.showing = true;
    }

    pub fn match_shown(&mut self) {
        self.showing = false;
    }

    /// Stops following, unless everything fits, and returns the offset to stay
    /// at.
    pub fn hold(&mut self) -> f32 {
        self.paused = self.last.is_some();
        self.last.map_or(0.0, |last| last.offset)
    }

    /// The offset for a new widget, which starts at the top; `None` for the end.
    pub fn restore(&mut self) -> Option<f32> {
        if !self.paused {
            // The new offset does not mean that the user scrolled up.
            self.last = None;
        }
        self.last.map(|last| last.offset)
    }

    /// The viewport or its content changed. True if following starts.
    ///
    /// New text moves the end away although nobody scrolls, so only the offset
    /// tells what the user did.
    pub fn moved(&mut self, now: Position) -> bool {
        let was_paused = self.paused;
        if let Some(last) = self.last {
            let at_end = now.below() < 1.0;
            let up = now.offset < last.offset - 0.5;
            let down = now.offset > last.offset;
            if up && !at_end {
                self.paused = true;
            } else if !self.showing && (at_end || (down && now.below() <= END_ZONE)) {
                self.paused = false;
            }
        }
        self.last = Some(now);
        was_paused && !self.paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(offset: f32, content_height: f32) -> Position {
        Position {
            offset,
            height: 100.0,
            content_height,
        }
    }

    #[test]
    fn match_near_the_end_is_not_scrolled_away() {
        let mut scroll = Scroll::default();
        scroll.moved(at(200.0, 300.0));
        scroll.show_match();
        // Was on its way.
        assert!(!scroll.moved(at(250.0, 350.0)));
        assert!(!scroll.moved(at(240.0, 340.0)));
        assert!(!scroll.moved(at(240.0, 500.0)));
        scroll.match_shown();
        assert!(!scroll.moved(at(240.0, 600.0)));
        assert!(!scroll.is_following() && scroll.is_away());
        assert!(scroll.moved(at(500.0, 600.0)), "the user scrolls");
    }

    #[test]
    fn follows_until_the_user_scrolls_up() {
        let mut scroll = Scroll::default();
        // The list overflowed; it has not been scrolled yet.
        assert!(!scroll.moved(at(0.0, 300.0)));
        assert!(scroll.is_following());
        scroll.moved(at(200.0, 300.0));
        // New text, then the end again.
        scroll.moved(at(200.0, 500.0));
        assert!(scroll.is_following() && !scroll.is_away());
        scroll.moved(at(400.0, 500.0));

        // A little up already counts, but needs no button.
        scroll.moved(at(390.0, 500.0));
        assert!(!scroll.is_following() && !scroll.is_away());
        scroll.moved(at(300.0, 500.0));
        assert!(scroll.is_away());
        scroll.moved(at(300.0, 900.0));
        assert!(scroll.is_away());

        assert!(!scroll.moved(at(700.0, 900.0)));
        assert!(!scroll.is_following());
        assert!(scroll.moved(at(780.0, 900.0)));
        assert!(scroll.is_following());
    }

    #[test]
    fn shorter_content_is_not_scrolling_up() {
        let mut scroll = Scroll::default();
        scroll.moved(at(400.0, 500.0));
        scroll.moved(at(200.0, 300.0));
        assert!(scroll.is_following());
    }

    #[test]
    fn new_widget_gets_the_old_place() {
        let mut scroll = Scroll::default();
        scroll.moved(at(400.0, 500.0));
        assert_eq!(scroll.restore(), None);
        scroll.moved(at(0.0, 500.0));
        assert!(scroll.is_following());
        scroll.moved(at(400.0, 500.0));

        scroll.moved(at(150.0, 500.0));
        assert_eq!(scroll.restore(), Some(150.0));
        scroll.moved(at(0.0, 500.0));
        scroll.moved(at(150.0, 500.0));
        assert!(!scroll.is_following());
    }

    #[test]
    fn hold_stays_where_it_is() {
        let mut scroll = Scroll::default();
        assert!(scroll.hold().abs() < f32::EPSILON);
        assert!(scroll.is_following(), "everything fits");
        scroll.moved(at(400.0, 500.0));
        assert!((scroll.hold() - 400.0).abs() < f32::EPSILON);
        assert!(!scroll.is_following());
    }

    #[test]
    fn follows_again_once_everything_fits() {
        let away = || {
            let mut scroll = Scroll::default();
            scroll.list_resized(100.0);
            scroll.content_resized(300.0);
            scroll.moved(at(200.0, 300.0));
            scroll.moved(at(0.0, 300.0));
            assert!(scroll.is_away());
            scroll
        };
        for resize in [
            |scroll: &mut Scroll| scroll.content_resized(90.0),
            |scroll: &mut Scroll| scroll.list_resized(300.0),
        ] {
            let mut scroll = away();
            resize(&mut scroll);
            assert!(scroll.is_following() && !scroll.is_away());
        }
        let mut next = away().reset();
        assert!(next.is_following());
        next.moved(at(200.0, 300.0));
        next.moved(at(0.0, 300.0));
        next.content_resized(100.0);
        assert!(next.is_following());
    }
}
