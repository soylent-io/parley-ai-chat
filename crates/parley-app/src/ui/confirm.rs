//! A dialog that asks before something that cannot be undone.

use iced::Widget;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, center, column, container, opaque, row, space, text};
use iced::{Border, Color, Element, Length, Theme};

use super::style::{STYLE, secondary};
use crate::app::Message;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Cancel,
    Confirm,
}

/// What the keyboard does in the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKey {
    /// Tab or an arrow key: focus the other button.
    Switch,
    /// Enter or Space: press the focused button.
    Press,
}

impl DialogKey {
    pub fn for_key(key: &Key, modifiers: Modifiers) -> Option<Self> {
        let Key::Named(key) = key else {
            return None;
        };
        match key {
            Named::Tab if (modifiers - Modifiers::SHIFT).is_empty() => Some(Self::Switch),
            _ if !modifiers.is_empty() => None,
            Named::ArrowLeft | Named::ArrowRight => Some(Self::Switch),
            Named::Enter | Named::Space => Some(Self::Press),
            _ => None,
        }
    }
}

impl Choice {
    #[must_use]
    pub fn other(self) -> Self {
        match self {
            Self::Cancel => Self::Confirm,
            Self::Confirm => Self::Cancel,
        }
    }
}

/// The open dialog. While it is open the rest of the window does not react.
#[derive(Debug)]
pub struct Confirm {
    pub question: String,
    pub details: &'static str,
    /// Label of the button that goes ahead.
    pub confirm: &'static str,
    /// iced's buttons have no focus of their own.
    pub focused: Choice,
    pub on_confirm: Message,
}

/// Covers the window.
pub fn view(dialog: &Confirm) -> Element<'_, Message> {
    let button = |label, choice, style| {
        let is_focused = dialog.focused == choice;
        dialog_button(label, is_focused, style, Message::DialogChoice(choice))
    };
    let card = column![
        text(&dialog.question)
            .size(STYLE.heading_size)
            .wrapping(text::Wrapping::WordOrGlyph),
        text(dialog.details).size(STYLE.text_size),
        row![
            space::horizontal(),
            button("Cancel", Choice::Cancel, secondary),
            button(dialog.confirm, Choice::Confirm, button::danger),
        ]
        .spacing(STYLE.spacing),
    ]
    .spacing(STYLE.spacing * 2.0);
    over_window(card, 440.0)
}

/// `is_focused`: the keyboard presses it.
pub fn dialog_button(
    label: &str,
    is_focused: bool,
    style: fn(&Theme, button::Status) -> button::Style,
    message: Message,
) -> Element<'_, Message> {
    button(text(label).size(STYLE.text_size))
        .style(move |theme: &Theme, status| {
            let style = style(theme, status);
            let color = if is_focused {
                theme.seed().text
            } else {
                Color::TRANSPARENT
            };
            button::Style {
                border: Border {
                    color,
                    width: 2.0,
                    ..style.border
                },
                ..style
            }
        })
        .on_press(message)
        .boxed()
}

/// In the middle; what is behind it does not react.
pub fn over_window<'a>(card: impl Widget<Message> + 'a, max_width: f32) -> Element<'a, Message> {
    opaque(
        center(
            container(card)
                .width(Length::Fit.max(max_width))
                .padding(STYLE.padding)
                .style(container::bordered_box),
        )
        .padding(STYLE.padding)
        .style(|_| container::background(Color::BLACK.scale_alpha(0.5))),
    )
    .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_keys() {
        let (none, shift) = (Modifiers::empty(), Modifiers::SHIFT);
        for (key, modifiers, expected) in [
            (Named::Enter, none, Some(DialogKey::Press)),
            (Named::Space, none, Some(DialogKey::Press)),
            (Named::Enter, shift, None),
            (Named::Tab, none, Some(DialogKey::Switch)),
            (Named::Tab, shift, Some(DialogKey::Switch)),
            (Named::Tab, Modifiers::ALT, None),
            (Named::ArrowLeft, none, Some(DialogKey::Switch)),
            (Named::ArrowRight, none, Some(DialogKey::Switch)),
            (Named::Escape, none, None),
        ] {
            assert_eq!(DialogKey::for_key(&Key::Named(key), modifiers), expected);
        }
    }
}
