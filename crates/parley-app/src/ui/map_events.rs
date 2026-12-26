//! Changes what a widget gets to see of the window's events.

use std::borrow::Cow;

use iced::advanced::widget::operation::{Outcome, black_box, focusable};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key, Modifiers};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, mouse};

/// Wraps a text field: iced's inserts the "n" of Cmd-N on macOS and the comma of
/// Ctrl-, on Linux.
pub fn without_shortcuts<'a, Message: 'a>(
    field: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    with_keys(field, |_| None)
}

/// As [`without_shortcuts`]. These keys, pressed alone while the field has the
/// focus, send their message instead.
pub fn with_keys<'a, Message: 'a>(
    field: impl Into<Element<'a, Message>>,
    keys: impl Fn(Named) -> Option<Message> + 'a,
) -> Element<'a, Message> {
    Element::new(MapEvents {
        content: field.into(),
        map: |event, _| (!types_with_command(event)).then_some(Cow::Borrowed(event)),
        keys: Box::new(keys),
    })
}

/// Ctrl-click is macOS's right-click.
pub fn with_ctrl_click<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(MapEvents {
        content: content.into(),
        map: |event, modifiers| {
            Some(match event {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                    if modifiers.control() =>
                {
                    Cow::Owned(Event::Mouse(mouse::Event::ButtonPressed(
                        mouse::Button::Right,
                    )))
                }
                event => Cow::Borrowed(event),
            })
        },
        keys: Box::new(|_| None),
    })
}

/// With Cmd or Ctrl, the wheel would pick entries of iced's list.
pub fn without_wheel<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(MapEvents {
        content: content.into(),
        map: |event, _| {
            let is_wheel = matches!(event, Event::Mouse(mouse::Event::WheelScrolled { .. }));
            (!is_wheel).then_some(Cow::Borrowed(event))
        },
        keys: Box::new(|_| None),
    })
}

/// The event for the widget, if any, given the modifiers that are held.
type Map = fn(&Event, Modifiers) -> Option<Cow<'_, Event>>;

struct MapEvents<'a, Message> {
    content: Element<'a, Message>,
    map: Map,
    keys: Box<dyn Fn(Named) -> Option<Message> + 'a>,
}

/// Whether a text field would insert the key's text although Cmd or Ctrl is held.
fn types_with_command(event: &Event) -> bool {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        text: Some(text),
        ..
    }) = event
    else {
        return false;
    };
    // AltGr is Ctrl-Alt on Windows.
    (modifiers.logo() || modifiers.control() && !modifiers.alt())
        && text.chars().next().is_some_and(|c| !c.is_control())
        // Select all, copy, paste and cut.
        && !matches!(key.to_latin(*physical_key), Some('a' | 'c' | 'v' | 'x'))
}

impl<Message> Widget<Message, Theme, Renderer> for MapEvents<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Modifiers>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Modifiers::empty())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let held = tree.state.downcast_mut::<Modifiers>();
        if let Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) = event {
            *held = *modifiers;
        }
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(key),
            modifiers,
            ..
        }) = event
            && modifiers.is_empty()
            && let Some(message) = (self.keys)(*key)
        {
            let mut count = focusable::count();
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout,
                renderer,
                &mut black_box(&mut count),
            );
            if matches!(count.finish(), Outcome::Some(count) if count.focused.is_some()) {
                shell.publish(message);
                shell.capture_event();
                return;
            }
        }
        if let Some(event) = (self.map)(event, *held) {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                &event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    // The rest is the widget's.

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key;
    use iced::widget::{mouse_area, text, text_input};

    use super::*;

    /// What the focused field contains after the key was pressed in it.
    fn typed(key: &str, modifiers: Modifiers) -> Option<String> {
        let field = text_input("", "Trip").id("field").on_input(|text| text);
        let mut ui = iced_test::simulator(without_shortcuts(field));
        ui.click(iced_test::selector::id("field")).unwrap();
        let press = keyboard::Event::KeyPressed {
            key: keyboard::Key::Character(key.into()),
            modified_key: keyboard::Key::Character(key.into()),
            physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
            location: keyboard::Location::Standard,
            modifiers,
            text: Some(key.into()),
            repeat: false,
        };
        ui.simulate([
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)),
            Event::Keyboard(press),
        ]);
        ui.into_messages().last()
    }

    #[test]
    fn command_keys_type_nothing() {
        assert_eq!(typed("n", Modifiers::empty()).as_deref(), Some("Tripn"));
        assert_eq!(typed("N", Modifiers::SHIFT).as_deref(), Some("TripN"));
        let alt_gr = Modifiers::CTRL | Modifiers::ALT;
        assert_eq!(typed("@", alt_gr).as_deref(), Some("Trip@"));
        for key in ["n", ",", "z"] {
            assert_eq!(typed(key, Modifiers::LOGO), None, "{key}");
            assert_eq!(typed(key, Modifiers::CTRL), None, "{key}");
        }
    }

    #[test]
    fn editing_keys_reach_the_field() {
        for (key, expected) in [
            ("a", false),
            ("c", false),
            ("v", false),
            ("x", false),
            ("s", true),
        ] {
            let event = Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Character(key.into()),
                modified_key: keyboard::Key::Character(key.into()),
                physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
                location: keyboard::Location::Standard,
                modifiers: Modifiers::LOGO,
                text: Some(key.into()),
                repeat: false,
            });
            assert_eq!(types_with_command(&event), expected, "{key}");
        }
    }

    #[test]
    fn ctrl_click_is_a_right_click() {
        for (modifiers, expected) in [(Modifiers::empty(), "left"), (Modifiers::CTRL, "right")] {
            let area = mouse_area(text("chat"))
                .on_press("left")
                .on_right_press("right");
            let mut ui = iced_test::simulator(with_ctrl_click(area));
            ui.simulate([Event::Keyboard(keyboard::Event::ModifiersChanged(
                modifiers,
            ))]);
            ui.click("chat").unwrap();
            assert_eq!(ui.into_messages().collect::<Vec<_>>(), [expected]);
        }
    }
}
