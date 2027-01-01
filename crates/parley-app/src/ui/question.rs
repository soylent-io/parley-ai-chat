//! Asks whether the command of an MCP server may run.

use iced::widget::{button, column, row, space, text};
use iced::{Element, Font};
use parley_core::mcp::Transport;
use parley_core::text::visible_line;

use super::confirm::{Choice, dialog_button, over_window};
use super::style::{STYLE, body, scrolled, scrolled_box, secondary, small};
use crate::app::Message;
use crate::servers::{self, Question, address};

const WIDTH: f32 = 560.0;
/// Longer commands scroll.
const COMMAND_HEIGHT: f32 = 160.0;
const VARIABLES_HEIGHT: f32 = 100.0;

/// Covers the window.
pub fn view(question: &Question) -> Element<'_, Message> {
    let server = &question.server;
    let button = |label, choice, style| {
        let answer = servers::Message::Answer(choice == Choice::Confirm);
        let is_focused = question.focused == Some(choice);
        dialog_button(label, is_focused, style, Message::Servers(answer))
    };
    let command = body(address(server)).font(Font::MONOSPACE);
    let (folder, variables) = match &server.transport {
        Transport::Stdio { cwd, env, .. } => {
            let folder = cwd.as_ref().map(|cwd| cwd.to_string_lossy());
            (folder, env.as_slice())
        }
        Transport::Http { .. } => (None, &[][..]),
    };
    let folder = folder.map(|folder| small(format!("In the folder {}", visible_line(&folder))));
    // Some change what runs, as `NODE_OPTIONS` does.
    let variables = variables.iter().map(|var| {
        let text = match &var.value {
            Some(value) => format!("{}={value}", var.name),
            None => format!("{} (secret)", var.name),
        };
        visible_line(&text).into_owned()
    });
    let variables = variables.collect::<Vec<_>>().join("\n");
    let variables = (!variables.is_empty()).then(|| {
        column![
            small("With the environment variables"),
            scrolled_box(
                scrolled(small(variables).font(Font::MONOSPACE)),
                VARIABLES_HEIGHT
            ),
        ]
        .spacing(STYLE.spacing / 2.0)
    });
    let card = column![
        text(format!("Run the command of “{}”?", visible_line(&server.name)))
            .size(STYLE.heading_size)
            .wrapping(text::Wrapping::WordOrGlyph),
        scrolled_box(scrolled(command), COMMAND_HEIGHT),
        folder,
        variables,
        body("It runs with your rights and can read and change your files. Only run commands you trust."),
        row![
            space::horizontal(),
            button("Cancel", Choice::Cancel, secondary),
            button("Run", Choice::Confirm, button::primary),
        ]
        .spacing(STYLE.spacing),
    ]
    .spacing(STYLE.spacing * 1.5);
    over_window(card, WIDTH)
}
