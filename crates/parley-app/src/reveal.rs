//! Scrolls a list to a widget in it.

use iced::advanced::widget::operation::scrollable::scroll_to;
use iced::advanced::widget::operation::{Outcome, Scrollable};
use iced::advanced::widget::{Id, Operation, operate};
use iced::widget::operation::Animation;
use iced::widget::operation::scrollable::AbsoluteOffset;
use iced::{Rectangle, Size, Task, Vector};

/// Where the widget should be afterwards.
#[derive(Debug, Clone, Copy)]
pub enum Place {
    /// This far below the top edge.
    Top(f32),
    /// Anywhere in view: scrolls no further than needed.
    InView,
}

/// `target` is a container in the scrollable `list`. Without it nothing happens.
pub fn reveal<T: Send + 'static>(
    list: &'static str,
    target: &'static str,
    place: Place,
) -> Task<T> {
    operate(operation(list, target, place))
}

fn operation<T: 'static>(
    list: &'static str,
    target: &'static str,
    place: Place,
) -> impl Operation<T> {
    Reveal {
        list: list.into(),
        target: target.into(),
        place,
        viewport: None,
        to: None,
    }
}

struct Viewport {
    /// The top of the content.
    top: f32,
    offset: f32,
    height: f32,
    /// The offset of the end.
    end: f32,
}

struct Reveal {
    list: Id,
    target: Id,
    place: Place,
    viewport: Option<Viewport>,
    to: Option<f32>,
}

impl<T: 'static> Operation<T> for Reveal {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        if self.to.is_none() {
            operate(self);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Size,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&self.list) {
            self.viewport = Some(Viewport {
                top: bounds.y,
                offset: translation.y,
                height: bounds.height,
                end: (content.height - bounds.height).max(0.0),
            });
        }
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle, _viewport: &Rectangle) {
        if id == Some(&self.target)
            && let Some(viewport) = &self.viewport
        {
            let top = bounds.y - viewport.top;
            let to = match self.place {
                Place::Top(margin) => (top - margin).max(0.0),
                Place::InView => {
                    let bottom = top + bounds.height;
                    viewport.offset.max(bottom - viewport.height).min(top)
                }
            };
            // iced would go on to a place beyond the end as the content grows.
            self.to = Some(to.min(viewport.end));
        }
    }

    fn finish(&self) -> Outcome<T> {
        match self.to {
            Some(y) => {
                let offset = AbsoluteOffset {
                    x: None,
                    y: Some(y),
                };
                Outcome::Chain(Box::new(scroll_to(
                    self.list.clone(),
                    offset,
                    Animation::Instant,
                )))
            }
            None => Outcome::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::shell;
    use iced::widget::{Column, container, scrollable, space};
    use iced::{Element, Event, Renderer, Theme, Widget, mouse, window};
    use iced_test::runtime::UserInterface;
    use iced_test::runtime::user_interface::Cache;

    use super::*;

    /// Reads the offset.
    #[derive(Default)]
    struct Offset(f32);

    impl Operation for Offset {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn scrollable(
            &mut self,
            _id: Option<&Id>,
            _bounds: Rectangle,
            _content: Size,
            translation: Vector,
            _state: &mut dyn Scrollable,
        ) {
            self.0 = translation.y;
        }
    }

    /// Ten rows of 50 in a list of 100.
    fn rows<'a>(target: usize) -> Element<'a, ()> {
        let rows = (0..10).map(|row| {
            let item = container(space().height(50.0));
            if row == target {
                item.id("target").boxed()
            } else {
                item.boxed()
            }
        });
        scrollable(Column::with_children(rows)).id("list").boxed()
    }

    #[tokio::test]
    async fn scrolls_to_the_place() {
        let mut renderer = crate::testing::renderer().await;
        let mut cache = Cache::default();
        let mut offset_after = |target, place| {
            let mut ui: UserInterface<'_, (), Theme, Renderer> = UserInterface::build(
                rows(target),
                Size::new(100.0, 100.0),
                std::mem::take(&mut cache),
                &mut renderer,
            );
            let mut next: Option<Box<dyn Operation>> =
                Some(Box::new(operation("list", "target", place)));
            while let Some(mut current) = next.take() {
                ui.operate(&renderer, current.as_mut());
                if let Outcome::Chain(chained) = current.finish() {
                    next = Some(chained);
                }
            }
            // iced moves the content only with the next frame.
            let frame = window::Event::RedrawRequested(std::time::Instant::now());
            let _ = ui.update(
                &window::Headless,
                &shell::Waker::noop(),
                &[Event::Window(frame)],
                mouse::Cursor::Unavailable,
                &mut renderer,
                &mut shell::Bus::new(),
            );
            let mut offset = Offset::default();
            ui.operate(&renderer, &mut offset);
            cache = ui.into_cache();
            offset.0
        };
        for (target, place, expected) in [
            (0, Place::InView, 0.0),
            (1, Place::InView, 0.0),
            (2, Place::InView, 50.0),
            (2, Place::InView, 50.0),
            (1, Place::InView, 50.0),
            (0, Place::InView, 0.0),
            (4, Place::Top(12.0), 188.0),
            (0, Place::Top(12.0), 0.0),
            // Not further than the end.
            (9, Place::Top(12.0), 400.0),
            // There is no such row.
            (10, Place::InView, 400.0),
        ] {
            let offset = offset_after(target, place);
            assert!((offset - expected).abs() < 0.01, "{target}: {offset}");
        }
    }
}
