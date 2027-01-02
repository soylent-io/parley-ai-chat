//! Icons, from a bundled font with only the ones used here.

use std::time::Duration;

use iced::Widget;
use iced::widget::text::Text;
use iced::widget::{button, center, container, text, tooltip};
use iced::{Element, Font, border};

use super::style::{quiet, small};

/// Lucide icons under a name that no installed font has.
pub const FAMILY: &str = "Parley Icons";
pub const FONT: Font = Font::new(FAMILY);

pub const ATTACH: &str = "\u{e13d}";
pub const COPY: &str = "\u{e09e}";
pub const EDIT: &str = "\u{e1f9}";
pub const EXPAND: char = '\u{e06d}';
pub const MENU: &str = "\u{e0b7}";
pub const MORE: &str = "\u{e0b6}";
pub const PIN: &str = "\u{e259}";
pub const REGENERATE: &str = "\u{e145}";
pub const SAVE: &str = "\u{e0b2}";
pub const SEND: &str = "\u{e04a}";
pub const STOP: &str = "\u{e167}";

pub const SIZE: f32 = 16.0;
/// Width and height of a button.
pub const BUTTON: f32 = 28.0;
const HINT_DELAY: Duration = Duration::from_millis(500);

pub fn icon(icon: &str) -> Text<'_> {
    text(icon).font(FONT).size(SIZE).line_height(1.0)
}

/// `hint` says what it does.
pub fn icon_button<'a, M: Clone + 'a>(
    glyph: &'a str,
    hint: &'a str,
    on_press: Option<M>,
) -> Element<'a, M> {
    styled(glyph, hint, on_press, quiet)
}

/// As [`icon_button`]; the message is made when it is pressed.
pub fn icon_button_with<'a, M: Clone + 'a>(
    glyph: &'a str,
    hint: &'a str,
    on_press: impl Fn() -> M + 'a,
) -> Element<'a, M> {
    with_hint(plain(glyph, quiet).on_press_with(on_press), hint)
}

/// Round and in the accent colour.
pub fn main_button<'a, M: Clone + 'a>(
    glyph: &'a str,
    hint: &'a str,
    on_press: Option<M>,
) -> Element<'a, M> {
    styled(glyph, hint, on_press, |theme, status| button::Style {
        border: border::rounded(BUTTON / 2.0),
        ..button::primary(theme, status)
    })
}

fn styled<'a, M: Clone + 'a>(
    glyph: &'a str,
    hint: &'a str,
    on_press: Option<M>,
    style: impl Fn(&iced::Theme, button::Status) -> button::Style + 'a,
) -> Element<'a, M> {
    with_hint(plain(glyph, style).on_press_maybe(on_press), hint)
}

fn plain<'a, M: 'a>(
    glyph: &'a str,
    style: impl Fn(&iced::Theme, button::Status) -> button::Style + 'a,
) -> button::Button<'a, M, impl Widget<M> + 'a> {
    button(center(icon(glyph)))
        .width(BUTTON)
        .height(BUTTON)
        .padding(0)
        .style(style)
}

pub fn with_hint<'a, M: 'a>(content: impl Widget<M> + 'a, hint: &'a str) -> Element<'a, M> {
    let hint = container(small(hint))
        .padding(6.0)
        .style(container::bordered_box);
    tooltip(content, hint)
        .position(tooltip::Position::Bottom)
        .delay(HINT_DELAY)
        .boxed()
}
