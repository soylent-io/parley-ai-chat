//! An icon that opens a list of things to do.
//!
//! iced's pick list is as wide as its longest entry, and its list as wide as it.

use std::cell::Cell;
use std::fmt;

use iced::Widget as _;
use iced::advanced::graphics::text::Paragraph;
use iced::advanced::overlay::Overlay;
use iced::advanced::text::{self, Paragraph as _, Renderer as _, Shaping, Wrapping};
use iced::advanced::widget::{Meta, Operation, Tree, tree};
use iced::advanced::{Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key};
use iced::overlay::menu::{self, Menu as List};
use iced::widget::{button, center, container};
use iced::{
    Element, Event, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, Vector, alignment,
    border, touch, window,
};

use super::icons::{self, with_hint};
use super::style::{STYLE, quiet};

const PADDING: [f32; 2] = [5.0, 12.0];
#[cfg(test)]
pub const ENTRY_HEIGHT: f32 = STYLE.text_size * 1.375 + 2.0 * PADDING[0];

/// Tests find it by `id`.
pub fn menu<'a, M: 'a, T: Clone + fmt::Display + 'a>(
    id: &'static str,
    icon: &'static str,
    hint: &'a str,
    entries: impl Into<Vec<T>>,
    on_pick: impl Fn(T) -> M + 'a,
) -> Element<'a, M> {
    let icon = center(icons::icon(icon))
        .width(icons::BUTTON)
        .height(icons::BUTTON);
    let menu = Menu {
        icon: with_hint(icon, hint),
        entries: entries.into(),
        on_pick: Box::new(on_pick),
        class: Box::new(style),
        shown: None,
    };
    container(menu).id(id).boxed()
}

fn style(theme: &Theme) -> menu::Style {
    let palette = theme.palette();
    menu::Style {
        border: border::rounded(6)
            .width(1)
            .color(palette.background.strong.color),
        ..menu::default(theme)
    }
}

struct Menu<'a, T, M> {
    /// With its hint, which is not shown over the open list.
    icon: Element<'a, M>,
    entries: Vec<T>,
    on_pick: Box<dyn Fn(T) -> M + 'a>,
    class: menu::StyleFn<'a, Theme>,
    /// What was drawn last.
    shown: Option<button::Status>,
}

#[derive(Default)]
struct State {
    list: menu::State,
    is_open: Cell<bool>,
    hovered: Option<usize>,
}

impl State {
    fn status(&self, is_hovered: bool) -> button::Status {
        if self.is_open.get() {
            button::Status::Pressed
        } else if is_hovered {
            button::Status::Hovered
        } else {
            button::Status::Active
        }
    }
}

fn described(entry: &str, font: iced::Font) -> text::Text<&str> {
    text::Text {
        content: entry,
        bounds: Size::INFINITE,
        size: Pixels(STYLE.text_size),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Center,
        align_y: alignment::Vertical::Center,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::None,
        ellipsis: text::Ellipsis::None,
        hint_factor: None,
    }
}

impl<T, M> Meta for Menu<'_, T, M> {}

impl<T: Clone + fmt::Display, M> Widget<M, Theme, Renderer> for Menu<'_, T, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(icons::BUTTON.into(), icons::BUTTON.into())
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_mut(&mut self.icon));
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) {
        self.icon.layout(&mut tree.children[0], renderer, limits);
        tree.size = layout::atomic(limits, icons::BUTTON, icons::BUTTON);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let icon = &mut tree.children[0];
        self.icon
            .update(icon, event, layout, cursor, renderer, shell, viewport);
        let state = tree.state.downcast_mut::<State>();
        let is_hovered = cursor.is_over(layout.bounds());
        if !shell.is_event_captured()
            && is_hovered
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                    | Event::Touch(touch::Event::FingerPressed { .. })
            )
        {
            state.is_open.set(!state.is_open.get());
            state.hovered = None;
            shell.capture_event();
            shell.request_redraw();
        }
        let status = state.status(is_hovered);
        if matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
            self.shown = Some(status);
        } else if self.shown.is_some_and(|shown| shown != status) {
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<State>();
        let style = quiet(theme, state.status(cursor.is_over(bounds)));
        if let Some(background) = style.background {
            let quad = renderer::Quad {
                bounds,
                border: style.border,
                ..renderer::Quad::default()
            };
            renderer.fill_quad(quad, background);
        }
        let style = renderer::Style {
            text_color: style.text_color,
        };
        let icon = &tree.children[0];
        self.icon
            .draw(icon, renderer, theme, &style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
        window: Size,
    ) -> Vec<overlay::Element<'b, M, Theme, Renderer>> {
        let State {
            list,
            is_open,
            hovered,
        } = tree.state.downcast_mut::<State>();
        let is_open = &*is_open;
        if !is_open.get() {
            let tree = &mut tree.children[0];
            return self
                .icon
                .overlay(tree, layout, renderer, viewport, translation, window);
        }
        let font = renderer.font();
        let widths = self.entries.iter().map(|entry| {
            let entry = entry.to_string();
            Paragraph::with_text(described(&entry, font)).min_width()
        });
        let width = widths.fold(0.0, f32::max).ceil() + 2.0 * PADDING[1] + 1.0;
        let bounds = layout.bounds() + translation;
        // Where it does not fit, its right edge is below the icon's.
        let x = if bounds.x + width > window.width {
            (bounds.x + bounds.width - width).max(0.0)
        } else {
            bounds.x
        };
        let on_pick = &self.on_pick;
        let pick = |entry| {
            is_open.set(false);
            on_pick(entry)
        };
        let list = List::new(
            list,
            &self.entries,
            hovered,
            &T::to_string,
            pick,
            None,
            &self.class,
        )
        .width(width)
        .padding(PADDING)
        .text_size(STYLE.text_size);
        let position = Point::new(x, bounds.y);
        let list = OpenList {
            list: list.overlay(renderer, position, window, bounds.height),
            icon: bounds,
            is_open,
        };
        vec![overlay::Element::new(Box::new(list))]
    }
}

/// Closes on Escape, on scrolling and on clicks beside it, which the rest of the window gets too.
struct OpenList<'a, M> {
    list: overlay::Element<'a, M, Theme, Renderer>,
    /// Its clicks are for the [`Menu`].
    icon: Rectangle,
    is_open: &'a Cell<bool>,
}

impl<M> Overlay<M, Theme, Renderer> for OpenList<'_, M> {
    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        cursor: mouse::Cursor,
    ) {
        self.list.as_overlay().draw(renderer, theme, style, cursor);
    }

    fn operate(&mut self, renderer: &Renderer, operation: &mut dyn Operation) {
        self.list.as_overlay_mut().operate(renderer, operation);
    }

    fn update(
        &mut self,
        event: &Event,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        shell: &mut Shell<'_, M>,
    ) {
        let list = self.list.as_overlay_mut();
        list.update(event, cursor, renderer, shell);
        if shell.is_event_captured() {
            return;
        }
        let is_escape = matches!(
            event,
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Escape),
                ..
            })
        );
        let is_press = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(_))
                | Event::Touch(touch::Event::FingerPressed { .. })
        );
        // The icon may scroll away.
        let is_wheel = matches!(event, Event::Mouse(mouse::Event::WheelScrolled { .. }));
        if is_escape {
            shell.capture_event();
        }
        if is_escape || is_wheel || is_press && !cursor.is_over(self.icon) {
            self.is_open.set(false);
            shell.request_redraw();
        }
    }

    fn mouse_interaction(&self, cursor: mouse::Cursor, renderer: &Renderer) -> mouse::Interaction {
        self.list.as_overlay().mouse_interaction(cursor, renderer)
    }

    fn overlay<'a>(
        &'a mut self,
        renderer: &Renderer,
    ) -> Vec<overlay::Element<'a, M, Theme, Renderer>> {
        self.list.as_overlay_mut().overlay(renderer)
    }

    fn index(&self) -> f32 {
        self.list.as_overlay().index()
    }
}

#[cfg(test)]
mod tests {
    use iced::event::Status;
    use iced::widget::{row, space};
    use iced_test::selector::id;

    use super::*;

    #[test]
    fn escape_closes_the_list() {
        let mut ui = iced_test::simulator(menu("menu", icons::MORE, "More", ["a"], |entry| entry));
        ui.click(id("menu")).unwrap();
        assert_eq!(ui.tap_key(Named::Escape), Status::Captured);
        // It is for the app when no list is open.
        assert_eq!(ui.tap_key(Named::Escape), Status::Ignored);
    }

    #[test]
    fn click_beside_the_list_closes_it() {
        let menus = ["menu", "second"].map(|id| menu(id, icons::MORE, "More", ["a"], move |_| id));
        let [first, second] = menus;
        let far = space().width(300.0);
        let mut ui = iced_test::simulator(row![first, far, second]);
        ui.click(id("menu")).unwrap();
        // One click opens the other menu.
        let button = ui.click(id("second")).unwrap().visible_bounds().unwrap();
        ui.point_at(Point::new(button.x + 5.0, button.y + button.height + 10.0));
        ui.simulate(iced_test::simulator::click());
        assert_eq!(ui.tap_key(Named::Escape), Status::Ignored);
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), ["second"]);
    }

    #[test]
    fn right_click_closes_the_list() {
        let menu = menu("menu", icons::MORE, "More", ["a"], |entry| entry);
        let mut ui = iced_test::simulator(row![menu]);
        ui.click(id("menu")).unwrap();
        ui.point_at(Point::new(500.0, 500.0));
        let press = mouse::Event::ButtonPressed(mouse::Button::Right);
        ui.simulate([Event::Mouse(press)]);
        assert_eq!(ui.tap_key(Named::Escape), Status::Ignored);
    }

    #[test]
    fn entries_are_picked_with_the_mouse() {
        let entries = ["a", "a much longer entry"];
        let mut ui =
            iced_test::simulator(menu("menu", icons::MORE, "More", entries, |entry| entry));
        let button = ui.click(id("menu")).unwrap().visible_bounds().unwrap();
        assert!((button.width - icons::BUTTON).abs() < 0.1, "{button:?}");
        // Right of the icon: the list is as wide as its entries.
        let y = button.y + button.height + 1.5 * ENTRY_HEIGHT;
        let position = Point::new(button.x + 100.0, y);
        ui.point_at(position);
        ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position })]);
        ui.simulate(iced_test::simulator::click());
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [entries[1]]);
    }
}
