//! A button that opens a list of things to do.

use std::fmt;

use iced::widget::{container, pick_list};
use iced::{Background, Border, Color, Element, Theme};

use super::map_events::without_wheel;
use super::style::{SMALL_BUTTON_PADDING, STYLE};

/// Of the button: a line, as high as iced makes it, and the padding.
pub const MENU_HEIGHT: f32 = STYLE.small_text_size * 1.3 + 2.0 * SMALL_BUTTON_PADDING[0];

/// Tests find it by `id`.
pub fn menu<'a, M: Clone + 'a, T: Clone + PartialEq + fmt::Display + 'a, const N: usize>(
    id: &'static str,
    label: &str,
    entries: [T; N],
    on_pick: impl Fn(T) -> M + 'a,
) -> Element<'a, M> {
    let list = pick_list(entries, None::<T>, on_pick)
        .placeholder(label)
        .handle(pick_list::Handle::None)
        .text_size(STYLE.small_text_size)
        .padding(SMALL_BUTTON_PADDING)
        .style(|theme: &Theme, status| {
            let palette = theme.extended_palette();
            let background = match status {
                pick_list::Status::Active => Color::TRANSPARENT,
                _ => palette.background.weak.color,
            };
            pick_list::Style {
                text_color: palette.background.base.text,
                placeholder_color: palette.background.base.text,
                handle_color: palette.background.base.text,
                background: Background::Color(background),
                border: Border::default().rounded(4),
            }
        });
    container(without_wheel(list)).id(id).into()
}

#[cfg(test)]
mod tests {
    use iced::keyboard::{self, Modifiers};
    use iced::{Event, mouse};
    use iced_test::selector::id;

    use super::*;

    #[test]
    fn height() {
        let mut ui = iced_test::simulator(menu("menu", "Export", ["a", "b"], |entry| entry));
        let menu = ui.find(id("menu")).unwrap().visible_bounds().unwrap();
        assert!((menu.height - MENU_HEIGHT).abs() < 0.1, "{menu:?}");
    }

    #[test]
    fn the_wheel_picks_nothing() {
        let mut ui = iced_test::simulator(menu("menu", "Export", ["a", "b"], |entry| entry));
        let menu = ui.find(id("menu")).unwrap().visible_bounds().unwrap();
        ui.point_at(menu.center());
        let delta = mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 };
        ui.simulate([
            Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::COMMAND)),
            Event::Mouse(mouse::Event::WheelScrolled { delta }),
        ]);
        assert_eq!(ui.into_messages().next(), None);
    }
}
