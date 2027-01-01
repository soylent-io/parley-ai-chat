//! The Tools panel: which servers and tools the chat uses.

use iced::widget::{Column, button, checkbox, column, container, row};
use iced::{Alignment, Element, Length, Widget};
use parley_core::mcp::{McpServer, ToolOverrides};
use parley_mcp::escaped;

use crate::app::Message;
use crate::chat::{Action, OpenChat};
use crate::servers::tool_count;
use crate::ui::MainView;
use crate::ui::settings::servers::status_text;
use crate::ui::style::{STYLE, muted, scrolled, small, small_button};

/// More tools make many models choose worse, and each request larger.
const MANY_TOOLS: usize = 64;
/// Higher panels scroll.
const MAX_HEIGHT: f32 = 260.0;

/// Nothing until the chat is loaded.
pub fn view<'a>(view: &MainView<'a>, open: &'a OpenChat) -> Option<Element<'a, Message>> {
    let chosen = open.tool_choice()?;
    let count = view.chat.chosen_tools(open).len();
    let warning = (count > MANY_TOOLS).then(|| {
        small(format!(
            "More than {MANY_TOOLS} tools make requests large, and many models choose worse among them."
        ))
    });
    let servers = view.settings.mcp_servers.iter();
    let servers = servers.map(|server| server_view(view, chosen, server));
    let servers = Column::with_children(servers).spacing(STYLE.spacing / 2.0);
    let content = column![
        small(format!("This chat uses {}.", tool_count(count))),
        warning,
        container(scrolled(servers).width(Length::Fill)).height(Length::Fit.max(MAX_HEIGHT)),
    ];
    Some(content.spacing(STYLE.spacing).boxed())
}

fn server_view<'a>(
    view: &MainView<'a>,
    chosen: &ToolOverrides,
    server: &'a McpServer,
) -> Element<'a, Message> {
    let id = &server.id;
    let mcp = view.servers.mcp();
    let cache = mcp.cache(id);
    let is_used = server.enabled && chosen.uses(server);
    let toggle = checkbox(is_used)
        .label(escaped(&server.name))
        .text_size(STYLE.text_size);
    let toggle = if server.enabled {
        let id = id.clone();
        toggle.on_toggle(move |used| Message::Chat(Action::Use(id.clone(), None, used)))
    } else {
        toggle
    };
    let status = if server.enabled {
        status_text(&mcp.status(id))
    } else {
        "Turned off in Settings".into()
    };
    let is_expanded = view.chat.expanded.contains(id);
    let expand = cache.as_ref().map(|cache| {
        let arrow = if is_expanded { "▾" } else { "▸" };
        small_button(format!("{arrow} {}", tool_count(cache.tools.len())))
            .style(button::text)
            .on_press(Message::Chat(Action::ExpandServer(id.clone())))
    });
    let tools = cache.filter(|_| is_expanded).map(|cache| {
        let tools = cache.tools.iter().map(|tool| {
            let toggle = checkbox(chosen.uses_tool(server, &tool.name))
                .label(escaped(&tool.name))
                .text_size(STYLE.small_text_size);
            if !is_used {
                return toggle.boxed();
            }
            let (id, name) = (id.clone(), tool.name.clone());
            let toggle = toggle.on_toggle(move |used| {
                Message::Chat(Action::Use(id.clone(), Some(name.clone()), used))
            });
            toggle.boxed()
        });
        let tools = Column::with_children(tools).spacing(STYLE.spacing / 2.0);
        container(tools).padding(iced::Padding::ZERO.left(STYLE.padding))
    });
    column![
        row![toggle, muted(status), expand]
            .spacing(STYLE.spacing)
            .align_y(Alignment::Center),
        tools,
    ]
    .spacing(STYLE.spacing / 2.0)
    .boxed()
}
