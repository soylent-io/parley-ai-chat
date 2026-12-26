//! Spacing and font sizes per OS, close to each platform's defaults.

use iced::Theme;
use iced::widget::text::{IntoFragment, Text, Wrapping};
use iced::widget::{button, text};
use parley_core::os::Os;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub spacing: f32,
    pub padding: f32,
    pub text_size: f32,
    pub small_text_size: f32,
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
            heading_size: 15.0,
            title_size: 20.0,
        },
        // Fluent: 14 px body, 12 px caption.
        Os::Windows => Style {
            spacing: 8.0,
            padding: 16.0,
            text_size: 14.0,
            small_text_size: 12.0,
            heading_size: 16.0,
            title_size: 20.0,
        },
        // GNOME/KDE: ~14.7 px (11 pt) body.
        Os::Linux => Style {
            spacing: 6.0,
            padding: 18.0,
            text_size: 14.0,
            small_text_size: 12.0,
            heading_size: 16.0,
            title_size: 20.0,
        },
    }
}

pub const STYLE: Style = for_os(Os::current());

/// Below and beside other things.
pub fn small_button<'a, M: 'a>(label: impl IntoFragment<'a>) -> button::Button<'a, M> {
    button(small(label)).padding(SMALL_BUTTON_PADDING)
}

pub const SMALL_BUTTON_PADDING: [f32; 2] = [2.0, 6.0];

/// Of a button that shows whether something is on.
pub fn toggle_style(is_on: bool) -> fn(&Theme, button::Status) -> button::Style {
    if is_on {
        button::primary
    } else {
        button::secondary
    }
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
