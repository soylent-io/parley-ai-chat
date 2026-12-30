//! Changes what a widget gets to see of the window's events.

use std::borrow::Cow;
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher, Hash};

use iced::Widget as _;
use iced::advanced::widget::Meta;
use iced::advanced::widget::operation::{Outcome, black_box, focusable};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Layout, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key, Modifiers};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, mouse};

/// Wraps a text field: iced's inserts the "n" of Cmd-N on macOS and the comma of
/// Ctrl-, on Linux.
pub fn without_shortcuts<'a, Message: 'a>(
    field: impl Widget<Message, Theme, Renderer> + 'a,
) -> Element<'a, Message> {
    with_keys(field, |_| None)
}

/// [`without_shortcuts`] for a text editor, which leaves Escape to the app.
pub fn editor_without_shortcuts<'a, Message: 'a>(
    field: impl Widget<Message, Theme, Renderer> + 'a,
) -> Element<'a, Message> {
    map_events(field, without_command_text).boxed()
}

fn without_command_text(event: &Event, _: Modifiers) -> Option<Cow<'_, Event>> {
    (!types_with_command(event)).then_some(Cow::Borrowed(event))
}

/// Also without undo: iced's text input crashes when it undoes what was typed
/// before the app changed the text. And without the wheel, which it would keep from
/// the list around it.
fn for_one_line(event: &Event, held: Modifiers) -> Option<Cow<'_, Event>> {
    if matches!(event, Event::Mouse(mouse::Event::WheelScrolled { .. })) {
        return None;
    }
    if let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        ..
    }) = event
        && modifiers.command()
        && matches!(key.to_latin(*physical_key), Some('y' | 'z'))
    {
        return None;
    }
    without_command_text(event, held)
}

/// As [`without_shortcuts`]. These keys, pressed alone while the field has the
/// focus, send their message instead.
pub fn with_keys<'a, Message: 'a>(
    field: impl Widget<Message, Theme, Renderer> + 'a,
    keys: impl Fn(Named) -> Option<Message> + 'a,
) -> Element<'a, Message> {
    MapEvents {
        keys: Box::new(keys),
        uses_escape: true,
        ..map_events(field, for_one_line)
    }
    .boxed()
}

/// Ctrl-click is macOS's right-click.
pub fn with_ctrl_click<'a, Message: 'a>(
    content: impl Widget<Message, Theme, Renderer> + 'a,
) -> Element<'a, Message> {
    map_events(content, |event, modifiers| {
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
    })
    .boxed()
}

/// With Cmd or Ctrl, the wheel would pick entries of iced's list.
pub fn without_wheel<'a, Message: 'a>(
    content: impl Widget<Message, Theme, Renderer> + 'a,
) -> Element<'a, Message> {
    map_events(content, |event, _| {
        let is_wheel = matches!(event, Event::Mouse(mouse::Event::WheelScrolled { .. }));
        (!is_wheel).then_some(Cow::Borrowed(event))
    })
    .boxed()
}

/// Under another key the content starts with new state. (iced's keyed column keeps
/// that of an only child.)
pub fn keyed<'a, Message: 'a>(
    key: impl Hash,
    content: impl Widget<Message, Theme, Renderer> + 'a,
) -> Element<'a, Message> {
    MapEvents {
        key: BuildHasherDefault::<DefaultHasher>::default().hash_one(key),
        ..map_events(content, |event, _| Some(Cow::Borrowed(event)))
    }
    .boxed()
}

fn map_events<'a, Message: 'a>(
    content: impl Widget<Message, Theme, Renderer> + 'a,
    map: Map,
) -> MapEvents<'a, Message> {
    MapEvents {
        content: content.boxed(),
        map,
        keys: Box::new(|_| None),
        uses_escape: false,
        key: 0,
    }
}

/// The event for the widget, if any, given the modifiers that are held.
type Map = fn(&Event, Modifiers) -> Option<Cow<'_, Event>>;

struct MapEvents<'a, Message> {
    content: Element<'a, Message>,
    map: Map,
    keys: Box<dyn Fn(Named) -> Option<Message> + 'a>,
    /// iced's text input leaves the focus on Escape, but lets the app see the key.
    uses_escape: bool,
    /// Of [`keyed`].
    key: u64,
}

struct State {
    held: Modifiers,
    key: u64,
}

impl<Message> MapEvents<'_, Message> {
    fn has_focus(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> bool {
        let mut count = focusable::count();
        let mut operation = black_box(&mut count);
        self.content
            .operate(tree, layout, viewport, renderer, &mut operation);
        drop(operation);
        matches!(count.finish(), Outcome::Some(count) if count.focused.is_some())
    }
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
        && match key.to_latin(*physical_key) {
            // Select all, copy, paste and cut.
            Some('a' | 'c' | 'v' | 'x') => false,
            // Undo and redo.
            Some('y' | 'z') => !modifiers.command(),
            _ => true,
        }
}

impl<Message> Meta for MapEvents<'_, Message> {}

impl<Message> Widget<Message, Theme, Renderer> for MapEvents<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            held: Modifiers::empty(),
            key: self.key,
        })
    }

    fn diff(&mut self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        if state.key != self.key {
            state.key = self.key;
            tree.children.clear();
        }
        tree.diff_children(std::slice::from_mut(&mut self.content));
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let held = &mut tree.state.downcast_mut::<State>().held;
        if let Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) = event {
            *held = *modifiers;
        }
        let held = *held;
        let content = &mut tree.children[0];
        let pressed = match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(key),
                modifiers,
                ..
            }) if modifiers.is_empty() => Some(*key),
            _ => None,
        };
        let message = pressed.and_then(|key| (self.keys)(key));
        let is_escape = self.uses_escape && pressed == Some(Named::Escape);
        if (message.is_some() || is_escape) && self.has_focus(content, layout, viewport, renderer) {
            shell.capture_event();
            shell.request_redraw();
            if let Some(message) = message {
                shell.publish(message);
                return;
            }
        }
        if let Some(event) = (self.map)(event, held) {
            self.content
                .update(content, &event, layout, cursor, renderer, shell, viewport);
        }
    }

    // The rest is the widget's.

    fn size(&self) -> Size<Length> {
        self.content.size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) {
        self.content.layout(&mut tree.children[0], renderer, limits);
        tree.size = tree.children[0].size;
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.draw(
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
        layout: Layout,
        viewport: &Rectangle,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .operate(&mut tree.children[0], layout, viewport, renderer, operation);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content
            .mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
        window: Size,
    ) -> Vec<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
            window,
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
        for key in ["n", ",", "s"] {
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
            ("y", !Modifiers::LOGO.command()),
            ("z", !Modifiers::LOGO.command()),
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
    fn undo_and_wheel_reach_only_text_editors() {
        let undo = Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character("z".into()),
            modified_key: keyboard::Key::Character("z".into()),
            physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::COMMAND,
            // As on Linux and Windows.
            text: Some("\u{1a}".into()),
            repeat: false,
        });
        let none = Modifiers::empty();
        assert!(for_one_line(&undo, none).is_none());
        assert!(without_command_text(&undo, none).is_some());

        let delta = mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 };
        let wheel = Event::Mouse(mouse::Event::WheelScrolled { delta });
        assert!(for_one_line(&wheel, none).is_none());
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
