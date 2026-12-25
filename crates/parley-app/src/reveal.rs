//! Scrolls a list to a widget in it.

use iced::advanced::widget::operation::scrollable::scroll_to;
use iced::advanced::widget::operation::{Outcome, Scrollable};
use iced::advanced::widget::{Id, Operation, operate};
use iced::widget::operation::AbsoluteOffset;
use iced::{Rectangle, Task, Vector};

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
        content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&self.list) {
            self.viewport = Some(Viewport {
                top: content_bounds.y,
                offset: translation.y,
                height: bounds.height,
                end: (content_bounds.height - bounds.height).max(0.0),
            });
        }
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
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
                Outcome::Chain(Box::new(scroll_to(self.list.clone(), offset)))
            }
            None => Outcome::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::{Column, container, scrollable, space};
    use iced::{Element, Renderer, Size, Theme};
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
            _content_bounds: Rectangle,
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
                item.id("target").into()
            } else {
                item.into()
            }
        });
        scrollable(Column::with_children(rows)).id("list").into()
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
