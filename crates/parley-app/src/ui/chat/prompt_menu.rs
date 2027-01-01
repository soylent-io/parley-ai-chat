//! Prompts of MCP servers, above the composer.

use iced::widget::{Column, column, container, mouse_area, text};
use iced::{Element, Length, Theme, Widget, border, mouse};
use parley_core::text::visible_line;

use crate::app::Message;
use crate::chat::{Action, MenuView, PROMPT_ID, PROMPTS_ID, Row, SheetAction};
use crate::ui::style::{body, muted, scrolled, small};

/// Longer menus scroll.
const MAX_HEIGHT: f32 = 260.0;
/// The text finds the others.
const MAX_ROWS: usize = 200;

pub fn view<'a>(menu: MenuView) -> Element<'a, Message> {
    let MenuView {
        rows,
        selected,
        notes,
        ..
    } = menu;
    let rows = rows.into_iter().take(MAX_ROWS).enumerate();
    let rows = rows.map(|(index, row)| row_view(row, index, index == selected));
    let notes = notes.into_iter();
    let notes = notes.map(|note| muted(visible_line(&note).into_owned()).boxed());
    let content = column![
        Column::with_children(rows),
        Column::with_children(notes).padding([0.0, 8.0])
    ];
    container(
        container(scrolled(content).id(PROMPTS_ID).width(Length::Fill))
            .height(Length::Fit.max(MAX_HEIGHT)),
    )
    .padding(4.0)
    .width(Length::Fill)
    .style(container::bordered_box)
    .boxed()
}

fn row_view<'a>(row: Row, index: usize, is_selected: bool) -> Element<'a, Message> {
    let content = match row {
        Row::Prompt { server, prompt } => {
            let name = format!("{}:{}", server.slug, prompt.name);
            let title = prompt.title.as_ref().unwrap_or(&prompt.name);
            let description = prompt.description.as_deref();
            let description = description.map(|text| {
                muted(visible_line(text).into_owned())
                    .wrapping(text::Wrapping::None)
                    .ellipsis(text::Ellipsis::End)
            });
            column![
                body(visible_line(title).into_owned()),
                muted(visible_line(&name).into_owned()),
                description
            ]
        }
        Row::Start(server, error) => {
            let error =
                error.map(|error| small(visible_line(&error).into_owned()).style(text::danger));
            let label = format!("Start {} to load prompts", visible_line(&server.name));
            column![body(label), error]
        }
    };
    let mut content = container(content).width(Length::Fill).padding([4.0, 8.0]);
    if is_selected {
        content = content.id(PROMPT_ID).style(|theme: &Theme| {
            container::background(theme.seed().text.scale_alpha(0.1)).border(border::rounded(6))
        });
    }
    let pick = Action::Sheet(SheetAction::PickRow(Some(index)));
    mouse_area(content)
        .interaction(mouse::Interaction::Pointer)
        .on_press(Message::Chat(pick))
        .boxed()
}
