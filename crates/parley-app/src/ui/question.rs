//! Asks whether the command of an MCP server may run.

use iced::widget::{button, column, container, row, space, text};
use iced::{Element, Font, Length};
use parley_core::mcp::Transport;
use parley_mcp::escaped;

use super::confirm::{Choice, dialog_button, over_window};
use super::style::{STYLE, body, scrolled, secondary, small, weak_box};
use crate::app::Message;
use crate::servers::{self, Question, address};

const WIDTH: f32 = 560.0;
/// Longer commands scroll.
const COMMAND_HEIGHT: f32 = 160.0;

/// Covers the window.
pub fn view(question: &Question) -> Element<'_, Message> {
    let server = &question.server;
    let button = |label, choice, style| {
        let answer = servers::Message::Answer(choice == Choice::Confirm);
        let is_focused = question.focused == Some(choice);
        dialog_button(label, is_focused, style, Message::Servers(answer))
    };
    let command = body(address(server)).font(Font::MONOSPACE);
    let command = container(scrolled(command).width(Length::Fill))
        .height(Length::Fit.max(COMMAND_HEIGHT))
        .padding(STYLE.spacing)
        .style(|theme| weak_box(theme, 6));
    let (folder, variables) = match &server.transport {
        Transport::Stdio { cwd, env, .. } => {
            let names: Vec<&str> = env.iter().map(|var| var.name.as_str()).collect();
            let folder = cwd.as_ref().map(|cwd| cwd.to_string_lossy());
            (folder, names.join(", "))
        }
        Transport::Http { .. } => (None, String::new()),
    };
    let folder = folder.map(|folder| small(format!("In the folder {}", escaped(&folder))));
    let has_variables = !variables.is_empty();
    let variables = format!("With the environment variables {}", escaped(&variables));
    let card = column![
        text(format!("Run the command of “{}”?", escaped(&server.name)))
            .size(STYLE.heading_size)
            .wrapping(text::Wrapping::WordOrGlyph),
        command,
        folder,
        has_variables.then(|| small(variables)),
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
