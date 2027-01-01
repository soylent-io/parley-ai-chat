//! Spacing and font sizes per OS, close to each platform's defaults.

use iced::widget::text::{IntoFragment, Text, Wrapping};
use iced::widget::{Scrollable, button, container, scrollable, text};
use iced::{Color, Element, Length, Theme, Widget, border};
use parley_core::os::Os;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub spacing: f32,
    pub padding: f32,
    pub text_size: f32,
    pub small_text_size: f32,
    /// Messages and the message field, which are read more than the controls.
    pub chat_text_size: f32,
    /// Section headings.
    pub heading_size: f32,
    pub title_size: f32,
}

pub const fn for_os(os: Os) -> Style {
    match os {
        // AppKit: 13 pt system font, 20 pt window margins.
        Os::MacOs => Style {
            spacing: 8.0,
            padding: 20.0,
            text_size: 13.0,
            small_text_size: 11.0,
            chat_text_size: 16.0,
            heading_size: 15.0,
            title_size: 20.0,
        },
        // Fluent: 14 px body, 12 px caption.
        Os::Windows => Style {
            spacing: 8.0,
            padding: 16.0,
            text_size: 14.0,
            small_text_size: 12.0,
            chat_text_size: 16.0,
            heading_size: 16.0,
            title_size: 20.0,
        },
        // GNOME/KDE: ~14.7 px (11 pt) body.
        Os::Linux => Style {
            spacing: 6.0,
            padding: 18.0,
            text_size: 14.0,
            small_text_size: 12.0,
            chat_text_size: 16.0,
            heading_size: 16.0,
            title_size: 20.0,
        },
    }
}

pub const STYLE: Style = for_os(Os::current());

/// Below and beside other things.
pub fn small_button<'a, M>(label: impl IntoFragment<'a>) -> button::Button<'a, M, Text<'a>> {
    button(small(label)).padding([2.0, 6.0])
}

/// Of buttons beside the main one. iced's own look disabled in the dark theme.
/// Shows or hides what is below it.
pub fn disclosure<'a, M>(label: &str, is_open: bool) -> button::Button<'a, M, Text<'a>> {
    let arrow = if is_open { "▾" } else { "▸" };
    small_button(format!("{arrow} {label}")).style(button::text)
}

/// Text that scrolls in a box of at most this height.
pub fn scrolled_box<'a, M: 'a>(
    content: Scrollable<'a, M, Text<'a>>,
    max_height: f32,
) -> Element<'a, M> {
    container(content.width(Length::Fill))
        .height(Length::Fit.max(max_height))
        .padding(STYLE.spacing)
        .style(|theme| weak_box(theme, 6))
        .boxed()
}

pub fn secondary(theme: &Theme, status: button::Status) -> button::Style {
    let background = theme.palette().background;
    let (pair, alpha) = match status {
        button::Status::Active => (background.weak, 1.0),
        button::Status::Hovered | button::Status::Pressed => (background.strong, 1.0),
        button::Status::Disabled => (background.weak, 0.5),
    };
    button::Style {
        background: Some(pair.color.scale_alpha(alpha).into()),
        text_color: pair.text.scale_alpha(alpha),
        border: border::rounded(6),
        ..button::Style::default()
    }
}

/// Without a background until the mouse is over the button.
pub fn quiet(theme: &Theme, status: button::Status) -> button::Style {
    let text = theme.seed().text;
    let (alpha, background) = match status {
        button::Status::Active => (0.75, None),
        button::Status::Hovered => (1.0, Some(0.1)),
        button::Status::Pressed => (1.0, Some(0.16)),
        button::Status::Disabled => (0.35, None),
    };
    button::Style {
        background: background.map(|alpha| text.scale_alpha(alpha).into()),
        text_color: text.scale_alpha(alpha),
        border: border::rounded(6),
        ..button::Style::default()
    }
}

/// Width; the bar itself is a bit narrower.
const SCROLLBAR: f32 = 8.0;

/// Height of a horizontal one.
pub const SIDE_SCROLLBAR: f32 = 6.0;

/// Scrolls vertically, with a thin bar.
pub fn scrolled<'a, M, W>(content: W) -> Scrollable<'a, M, W> {
    let bar = scrollable::Scrollbar::new()
        .width(SCROLLBAR)
        .scroller_width(SCROLLBAR - 2.0);
    scrollable(content)
        .direction(scrollable::Direction::Vertical(bar))
        .style(thin_bar)
}

/// Scrolls sideways if it is too wide.
pub fn scrolled_sideways<'a, M, W>(content: W) -> Scrollable<'a, M, W> {
    let bar = scrollable::Scrollbar::new()
        .width(SIDE_SCROLLBAR)
        .scroller_width(SIDE_SCROLLBAR);
    scrollable(content)
        .direction(scrollable::Direction::Horizontal(bar))
        .style(thin_bar)
}

/// A box that stands out a bit.
pub fn weak_box(theme: &Theme, radius: u32) -> container::Style {
    let weak = theme.palette().background.weak;
    container::background(weak.color)
        .color(weak.text)
        .border(border::rounded(radius))
}

/// Shows no track.
pub fn thin_bar(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let alpha = match status {
        scrollable::Status::Active { .. } => 0.2,
        scrollable::Status::Hovered { .. } => 0.35,
        scrollable::Status::Dragged { .. } => 0.5,
    };
    let rail = scrollable::Rail {
        background: None,
        border: border::rounded(SCROLLBAR / 2.0),
        scroller: scrollable::Scroller {
            background: theme.seed().text.scale_alpha(alpha).into(),
            border: border::rounded(SCROLLBAR / 2.0),
        },
    };
    scrollable::Style {
        vertical_rail: rail,
        horizontal_rail: rail,
        ..scrollable::default(theme, status)
    }
}

/// Of a button that shows whether something is on.
pub fn toggle_style(is_on: bool) -> fn(&Theme, button::Status) -> button::Style {
    if is_on { button::primary } else { secondary }
}

/// WCAG AA for text.
pub const MIN_CONTRAST: f32 = 4.5;

/// The primary colour, which is hard to read in dark themes, moved towards the
/// text's until it can be read.
pub fn link_color(theme: &Theme) -> Color {
    let seed = theme.seed();
    (0..=20_u8)
        .map(|step| seed.primary.mix(seed.text, f32::from(step) / 20.0))
        .find(|color| color.relative_contrast(seed.background) >= MIN_CONTRAST)
        .unwrap_or(seed.text)
}

/// Has a place among a column's widgets also when it is empty, so that those below
/// keep their state. `space` is below it.
pub fn slot<'a, M: 'a>(content: Option<impl Widget<M> + 'a>, space: f32) -> Element<'a, M> {
    let below = iced::Padding::ZERO.bottom(space);
    container(content.map(|content| container(content).padding(below))).boxed()
}

pub fn body<'a>(content: impl IntoFragment<'a>) -> Text<'a> {
    text(content)
        .size(STYLE.text_size)
        .wrapping(Wrapping::WordOrGlyph)
}

pub fn small<'a>(content: impl IntoFragment<'a>) -> Text<'a> {
    text(content)
        .size(STYLE.small_text_size)
        .wrapping(Wrapping::WordOrGlyph)
}

pub fn muted<'a>(content: impl IntoFragment<'a>) -> Text<'a> {
    small(content).style(text::secondary)
}
