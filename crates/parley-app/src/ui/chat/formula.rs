//! A displayed formula: its picture, or its source until there is one.

use iced::Widget;
use iced::widget::{column, container, hover, row, scrollable, sensor, space, text};
use iced::{Alignment, Element, Font, Length, Theme, border};
use parley_core::domain::MessageId;
use parley_typst::math::MathError;

use super::LINE_HEIGHT;
use super::markdown::CODE_SIZE;
use crate::app::Message;
use crate::chat::{Action, Event, Formula, Formulas};
use crate::ui::icons::{self, icon_button_with, with_hint};
use crate::ui::selectable;
use crate::ui::style::{STYLE, thin_bar};

/// Formulas are typeset before they can be seen, if the user does not scroll too fast.
const ANTICIPATE: f32 = 600.0;
/// Above and below the picture: room for the scroll bar.
const MARGIN: f32 = 7.0;
const SCROLL_BAR: f32 = 6.0;

/// The formula with this number in the message.
pub fn view<'a>(
    message: MessageId,
    index: usize,
    formula: &'a Formula,
    formulas: &Formulas,
) -> Element<'a, Message> {
    let content = match (formulas.picture(formula), formula.known) {
        (Some(picture), _) => {
            let picture = selectable::Picture::new(
                picture.svg.clone(),
                picture.size,
                &formula.raw,
                STYLE.chat_text_size * LINE_HEIGHT,
            );
            centered(container(picture).padding([MARGIN, 0.0]))
        }
        // It was shown before: the rest stays where it is.
        (None, Some(Ok((_, height)))) => {
            #[allow(clippy::cast_precision_loss)]
            let height = height as f32 + 2.0 * MARGIN;
            centered(space().height(height))
        }
        (None, Some(Err(error))) => failed(&formula.source, error),
        (None, None) => source(&formula.source).boxed(),
    };
    let copy = icon_button_with(icons::COPY, "Copy LaTeX", || {
        Message::Chat(Action::Copy(formula.source.to_string()))
    });
    let copy = container(copy).align_right(Length::Fill);
    let content = hover(container(content).width(Length::Fill), copy);
    sensor(content)
        .key((message, index, formulas.color()))
        .on_show(move |_| Message::ChatEvent(Event::FormulaShown(message, index)))
        // Else `on_show` is sent only once.
        .on_hide(Message::ChatEvent(Event::FormulaHidden))
        .anticipate(ANTICIPATE)
        .boxed()
}

/// The source so far of a formula that is still being written.
pub fn source(latex: &str) -> selectable::Text<'_, Message> {
    code(latex).color(|theme| theme.palette().secondary.base.color)
}

fn code(latex: &str) -> selectable::Text<'_, Message> {
    selectable::Text::plain(latex, STYLE.chat_text_size * CODE_SIZE)
        .font(Font::MONOSPACE)
        .line_height(LINE_HEIGHT)
}

/// Scrolls if it is too wide. The button beside it has the same room on both sides.
fn centered<'a>(content: impl Widget<Message> + 'a) -> Element<'a, Message> {
    let bar = scrollable::Scrollbar::new()
        .width(SCROLL_BAR)
        .scroller_width(SCROLL_BAR);
    let content = scrollable(content)
        .direction(scrollable::Direction::Horizontal(bar))
        .style(thin_bar);
    container(content)
        .center_x(Length::Fill)
        .padding([0.0, icons::BUTTON])
        .boxed()
}

fn failed(source: &str, error: MathError) -> Element<'_, Message> {
    let mark = text("!")
        .size(STYLE.chat_text_size)
        .style(text::danger)
        .line_height(LINE_HEIGHT);
    let mark = with_hint(mark, reason(error));
    let source = container(
        row![container(code(source)).width(Length::Fill), mark]
            .align_y(Alignment::Start)
            .spacing(STYLE.spacing),
    );
    let source = source
        .padding([4.0, 8.0])
        .width(Length::Fill)
        .style(|theme: &Theme| {
            let weak = theme.palette().background.weak;
            container::background(weak.color)
                .color(weak.text)
                .border(border::rounded(4))
        });
    column![source]
        .padding(iced::Padding::ZERO.right(icons::BUTTON))
        .boxed()
}

fn reason(error: MathError) -> &'static str {
    match error {
        MathError::TooLong => "This formula is too large to be shown.",
        MathError::Unsupported => "This formula has an error or an unsupported command.",
        MathError::Rejected => "This formula has a command that is not allowed.",
        MathError::Typesetting => "This formula could not be typeset.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_are_short_sentences() {
        for error in [
            MathError::TooLong,
            MathError::Unsupported,
            MathError::Rejected,
            MathError::Typesetting,
        ] {
            let reason = reason(error);
            assert!(reason.ends_with('.') && reason.len() < 60, "{reason}");
        }
    }
}
