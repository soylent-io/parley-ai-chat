//! Settings → MCP Servers: the list, the form and the import.

use iced::widget::{
    Column, Row, button, checkbox, column, container, pick_list, radio, row, rule, text,
    text_editor, text_input,
};
use iced::{Alignment, Element, Font, Length, Widget};
use parley_core::Redacted;
use parley_core::mcp::{McpServer, McpTool, StartPolicy, Transport};
use parley_core::settings::Settings;
use parley_core::tools::Approval;
use parley_mcp::{ServerStatus, escaped};

use super::{STYLE, section};
use crate::app;
use crate::servers::form::{Form, FormMessage, Kind, Row as FormRow};
use crate::servers::import::{Import, ImportMessage};
use crate::servers::{Details, Message, Page, Servers, address, tool_count};
use crate::ui::map_events::{editor_without_shortcuts, without_shortcuts, without_wheel};
use crate::ui::style::{body, muted, scrolled, slot, small, small_button, weak_box};

const FORM_WIDTH: f32 = 560.0;
const NAME_WIDTH: f32 = 170.0;
const TIMEOUT_WIDTH: f32 = 80.0;
const LOG_HEIGHT: f32 = 200.0;
const IMPORT_HEIGHT: f32 = 180.0;
/// Of descriptions, which servers write for models.
const DESCRIPTION_CHARS: usize = 200;

pub fn view<'a>(servers: &'a Servers, settings: &'a Settings) -> Element<'a, app::Message> {
    let content = match &servers.page {
        Page::List => list(servers, settings),
        Page::Form(form) => form_view(form),
        Page::Import(import) => import_view(import),
    };
    let error = servers.error.as_deref().map(small);
    let content = column![slot(error, STYLE.spacing), content];
    section("MCP servers")
        .push(content.map(app::Message::Servers).boxed())
        .boxed()
}

fn action(
    label: &str,
    message: impl Into<Option<Message>>,
) -> button::Button<'_, Message, text::Text<'_>> {
    button(body(label)).on_press_maybe(message.into())
}

fn line<'a>(items: impl IntoIterator<Item = Element<'a, Message>>) -> Row<Element<'a, Message>> {
    Row::with_children(items)
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center)
}

// List

fn list<'a>(servers: &'a Servers, settings: &'a Settings) -> Element<'a, Message> {
    let hint = settings.mcp_servers.is_empty().then(|| {
        body("MCP servers give models tools, for example to read files or to search the web.")
    });
    let all = settings.mcp_servers.iter().map(|server| {
        column![server_view(servers, server), rule::horizontal(1)]
            .spacing(STYLE.spacing)
            .boxed()
    });
    column![
        hint,
        Column::with_children(all).spacing(STYLE.spacing),
        line([
            action("Add a server…", Message::Add).boxed(),
            action("Import…", Message::Import).boxed(),
        ]),
    ]
    .spacing(STYLE.spacing)
    .boxed()
}

pub fn status_text(status: &ServerStatus) -> String {
    match status {
        ServerStatus::Stopped => "Stopped".into(),
        ServerStatus::Starting => "Starting…".into(),
        ServerStatus::Running => "Running".into(),
        ServerStatus::Failed(_) => "Failed".into(),
    }
}

fn server_view<'a>(servers: &'a Servers, server: &'a McpServer) -> Element<'a, Message> {
    let id = || server.id.clone();
    let mcp = servers.mcp();
    let status = mcp.status(&server.id);
    let cache = mcp.cache(&server.id);
    let kind = match server.transport {
        Transport::Stdio { .. } => "Local",
        Transport::Http { .. } => "HTTP",
    };
    let state = if server.enabled {
        status_text(&status)
    } else {
        "Off".into()
    };
    let count = cache.as_ref().map(|cache| tool_count(cache.tools.len()));
    let parts = [Some(kind.to_owned()), Some(state), count];
    let details = parts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let toggle = checkbox(server.enabled)
        .label(escaped(&server.name))
        .text_size(STYLE.text_size)
        .on_toggle(move |enabled| Message::Enable(id(), enabled));

    let is_checking = servers.is_checking(&server.id);
    let check = if is_checking {
        let waits = servers
            .question()
            .is_some_and(|question| question.server.id == server.id);
        Some(muted(if waits {
            "Waiting for you to confirm the command…"
        } else {
            "Connecting…"
        }))
    } else {
        servers.check_result(&server.id).map(|result| match result {
            Ok(found) => small(format!("Connected: {found}")),
            Err(error) => small(escaped_lines(error)).style(text::danger),
        })
    };
    // Else the line above says the same.
    let failure = match &status {
        ServerStatus::Failed(error) if check.is_none() => {
            Some(small(escaped_lines(error)).style(text::danger))
        }
        _ => None,
    };
    let shown = servers.shown.as_ref().filter(|(of, _)| *of == server.id);
    let shown = shown.map(|(_, details)| *details);
    let below = shown.map(|details| match details {
        Details::Tools => match &cache {
            Some(cache) => tools_view(server, &cache.tools),
            None => muted("Test the connection to see its tools.").boxed(),
        },
        Details::Log => log_view(&mcp.output(&server.id)),
    });
    column![
        line([toggle.boxed(), muted(details).boxed()]),
        small(address(server)).font(Font::MONOSPACE),
        check,
        failure,
        actions(servers, server, is_checking, shown),
        below,
    ]
    .spacing(STYLE.spacing / 2.0)
    .boxed()
}

/// The lines stay, other characters without a width are written out.
fn escaped_lines(text: &str) -> String {
    text.lines().map(escaped).collect::<Vec<_>>().join("\n")
}

fn actions<'a>(
    servers: &Servers,
    server: &McpServer,
    is_checking: bool,
    shown: Option<Details>,
) -> Element<'a, Message> {
    let id = || server.id.clone();
    if servers.removing.as_ref() == Some(&server.id) {
        let question = if server.secret_names().is_empty() {
            "Remove this server?"
        } else {
            "Remove this server and its secrets?"
        };
        return line([
            body(question).boxed(),
            action("Remove", Message::ConfirmRemove)
                .style(button::danger)
                .boxed(),
            action("Keep", Message::CancelRemove).boxed(),
        ])
        .boxed();
    }
    let show = |label: &'static str, details| {
        let arrow = if shown == Some(details) { "▾" } else { "▸" };
        small_button(format!("{arrow} {label}"))
            .style(button::text)
            .on_press(Message::Show(id(), details))
            .boxed()
    };
    let buttons = [
        action("Edit", Message::Edit(id())).boxed(),
        action(
            "Test connection",
            (!is_checking).then(|| Message::Test(id())),
        )
        .boxed(),
        action(
            "Restart",
            (!is_checking && server.enabled).then(|| Message::Restart(id())),
        )
        .boxed(),
        action("Remove…", Message::Remove(id())).boxed(),
        show("Tools", Details::Tools),
        show("Log", Details::Log),
    ];
    line(buttons).wrap().boxed()
}

fn tools_view<'a>(server: &'a McpServer, tools: &[McpTool]) -> Element<'a, Message> {
    let all_allowed = tools
        .iter()
        .all(|tool| server.approval(&tool.name) == Approval::AlwaysAllow);
    let id = server.id.clone();
    let allow_all = (!tools.is_empty()).then(|| {
        let label = if all_allowed {
            "Ask for all"
        } else {
            "Allow all"
        };
        small_button(label).on_press(Message::AllowAll(id, !all_allowed))
    });
    let tools = tools.iter().map(|tool| tool_view(server, tool));
    let tools = Column::with_children(tools).spacing(STYLE.spacing);
    container(column![allow_all, tools].spacing(STYLE.spacing))
        .padding(iced::Padding::ZERO.left(STYLE.padding))
        .boxed()
}

fn tool_view<'a>(server: &McpServer, tool: &McpTool) -> Element<'a, Message> {
    let (id, name) = (server.id.clone(), tool.name.clone());
    let enabled = checkbox(server.is_tool_enabled(&tool.name))
        .label(escaped(&tool.name))
        .text_size(STYLE.text_size)
        .on_toggle(move |on| Message::EnableTool(id.clone(), name.clone(), on));
    let (id, name) = (server.id.clone(), tool.name.clone());
    let allowed = checkbox(server.approval(&tool.name) == Approval::AlwaysAllow)
        .label("Always allow")
        .text_size(STYLE.small_text_size)
        .on_toggle(move |on| Message::AlwaysAllow(id.clone(), name.clone(), on));
    let badges = [
        (tool.read_only, "says it only reads"),
        (tool.destructive, "says it may delete or overwrite"),
    ];
    let badges = badges.into_iter().filter(|(is, _)| *is == Some(true));
    let badges = badges.map(|(_, label)| muted(label).boxed());
    let items = [enabled.boxed(), allowed.boxed()].into_iter().chain(badges);
    let mut description: String = tool.description.chars().take(DESCRIPTION_CHARS).collect();
    if description.len() < tool.description.len() {
        description.push('…');
    }
    column![
        line(items).wrap(),
        (!description.is_empty()).then(|| muted(escaped_lines(&description))),
    ]
    .spacing(2)
    .boxed()
}

fn log_view<'a>(lines: &[String]) -> Element<'a, Message> {
    if lines.is_empty() {
        return muted("The server wrote nothing.").boxed();
    }
    let lines = small(escaped_lines(&lines.join("\n"))).font(Font::MONOSPACE);
    container(scrolled(lines).anchor_bottom().width(Length::Fill))
        .height(Length::Fit.max(LOG_HEIGHT))
        .padding(STYLE.spacing)
        .style(|theme| weak_box(theme, 6))
        .boxed()
}

// Form

fn labeled<'a>(label: &'a str, content: impl Widget<Message> + 'a) -> Element<'a, Message> {
    column![small(label), without_shortcuts(content)]
        .spacing(2)
        .boxed()
}

fn field<'a>(
    hint: &'a str,
    value: &'a str,
    enabled: bool,
    message: impl Fn(String) -> FormMessage + 'a,
) -> text_input::TextInput<'a, Message> {
    text_input(hint, value)
        .size(STYLE.text_size)
        .on_input_maybe(enabled.then_some(move |text| Message::Form(message(text))))
}

fn form_view(form: &Form) -> Element<'_, Message> {
    let idle = !form.is_saving;
    let on = |message: FormMessage| idle.then_some(Message::Form(message));
    let is_new = form.id.is_none();
    let kinds = is_new.then(|| {
        let kind = |label, kind| {
            radio(label, kind, Some(form.kind), |kind| {
                Message::Form(FormMessage::Kind(kind))
            })
            .text_size(STYLE.text_size)
            .boxed()
        };
        line([kind("Local command", Kind::Stdio), kind("HTTP", Kind::Http)])
    });
    let command = |text| FormMessage::Command(Redacted::new(text));
    let target = match form.kind {
        Kind::Stdio => column![
            labeled(
                "Command",
                field("npx -y some-mcp-server", &form.command, idle, command)
            ),
            labeled(
                "Folder to run it in",
                field("Your home folder", &form.folder, idle, FormMessage::Folder)
            ),
        ],
        Kind::Http => column![labeled(
            "URL",
            field("https://example.com/mcp", &form.url, idle, FormMessage::Url)
        )],
    };
    let start = pick_list(Some(form.start), StartPolicy::ALL, StartPolicy::to_string)
        .on_select(|start| Message::Form(FormMessage::Start(start)))
        .text_size(STYLE.text_size);
    let timeout = field("", &form.timeout, idle, FormMessage::Timeout).width(TIMEOUT_WIDTH);
    let new_chats = checkbox(form.in_new_chats)
        .label("Enabled in chats unless they say otherwise")
        .text_size(STYLE.text_size)
        .on_toggle(|on| Message::Form(FormMessage::NewChats(on)));
    let save = if form.is_saving { "Saving…" } else { "Save" };
    container(
        column![
            body(if is_new {
                "Add a server"
            } else {
                "Edit the server"
            }),
            labeled("Name", field("", &form.name, idle, FormMessage::Name)),
            kinds,
            target.spacing(STYLE.spacing),
            rows_view(form, idle),
            row![
                column![small("Start"), without_wheel(start)].spacing(2),
                labeled("Time limit of a call (seconds)", timeout),
            ]
            .spacing(STYLE.padding),
            new_chats,
            form.error
                .as_deref()
                .map(|error| body(error).style(text::danger)),
            line([
                action(save, on(FormMessage::Save)).boxed(),
                action("Cancel", on(FormMessage::Cancel)).boxed(),
            ]),
        ]
        .spacing(STYLE.spacing),
    )
    .width(Length::Fit.max(FORM_WIDTH))
    .boxed()
}

fn rows_view(form: &Form, idle: bool) -> Element<'_, Message> {
    let is_http = form.kind == Kind::Http;
    let (title, add) = if is_http {
        (
            "Headers (the values are kept in the keychain)",
            "Add a header",
        )
    } else {
        ("Environment variables", "Add a variable")
    };
    let rows = form.rows().iter().enumerate();
    let rows = rows.map(|(index, row)| row_view(index, row, is_http, idle));
    column![
        small(title),
        Column::with_children(rows).spacing(STYLE.spacing / 2.0),
        small_button(add).on_press_maybe(idle.then_some(Message::Form(FormMessage::AddRow))),
    ]
    .spacing(STYLE.spacing / 2.0)
    .boxed()
}

fn row_view(index: usize, row: &FormRow, is_http: bool, idle: bool) -> Element<'_, Message> {
    let name = field("Name", &row.name, idle, move |name| {
        FormMessage::RowName(index, name)
    });
    let hint = if row.is_stored() {
        "Stored; type to replace it"
    } else {
        "Value"
    };
    let value = field(hint, row.value.expose(), idle, move |value| {
        FormMessage::RowValue(index, Redacted::new(value))
    });
    let secret = (!is_http).then(|| {
        checkbox(row.is_secret)
            .label("Secret")
            .text_size(STYLE.small_text_size)
            .on_toggle(move |on| Message::Form(FormMessage::RowSecret(index, on)))
    });
    let remove = Message::Form(FormMessage::RemoveRow(index));
    row![
        without_shortcuts(name.width(NAME_WIDTH)),
        without_shortcuts(value.secure(row.is_secret)),
        secret,
        small_button("Remove").on_press_maybe(idle.then_some(remove)),
    ]
    .spacing(STYLE.spacing)
    .align_y(Alignment::Center)
    .boxed()
}

// Import

fn import_view(import: &Import) -> Element<'_, Message> {
    let on = |message: ImportMessage| (!import.is_saving).then_some(Message::ImportPage(message));
    let error = import.error.as_deref();
    let error = error.map(|error| body(error).style(text::danger));
    let content = match &import.entries {
        None => {
            let editor = text_editor(&import.text)
                .placeholder("{\"mcpServers\": {…}}")
                .font(Font::MONOSPACE)
                .size(STYLE.small_text_size)
                .height(IMPORT_HEIGHT)
                .on_action(|action| {
                    Message::ImportPage(ImportMessage::Edit(Redacted::new(action)))
                });
            column![
                body(
                    "Paste the configuration of Claude Desktop or another app, or choose its file."
                ),
                editor_without_shortcuts(editor),
                error,
                line([
                    action("Continue", on(ImportMessage::Preview)).boxed(),
                    action("Choose a file…", on(ImportMessage::PickFile)).boxed(),
                    action("Cancel", on(ImportMessage::Cancel)).boxed(),
                ]),
            ]
        }
        Some(entries) => {
            let entries = entries.iter().enumerate();
            let entries = entries.map(|(index, (entry, is_chosen))| match &entry.server {
                Ok((server, _)) => {
                    let chosen = checkbox(*is_chosen)
                        .label(escaped(&server.name))
                        .text_size(STYLE.text_size)
                        .on_toggle(move |chosen| {
                            Message::ImportPage(ImportMessage::Choose(index, chosen))
                        });
                    let secrets = server.secret_names();
                    let secrets = (!secrets.is_empty()).then(|| {
                        let names = escaped(&secrets.join(", "));
                        muted(format!("Kept in the keychain: {names}"))
                    });
                    column![
                        chosen,
                        small(address(server)).font(Font::MONOSPACE),
                        secrets
                    ]
                    .spacing(2)
                    .boxed()
                }
                Err(reason) => column![
                    checkbox(false)
                        .label(escaped(&entry.name))
                        .text_size(STYLE.text_size),
                    small(format!("Skipped: {reason}")),
                ]
                .spacing(2)
                .boxed(),
            });
            let count = import.chosen().count();
            let add = (count > 0).then(|| on(ImportMessage::Add)).flatten();
            let label = if import.is_saving {
                "Saving…"
            } else {
                "Add the selected"
            };
            column![
                body("Nothing runs before you confirm its command."),
                Column::with_children(entries).spacing(STYLE.spacing),
                error,
                line([
                    action(label, add).boxed(),
                    action("Back", on(ImportMessage::Back)).boxed(),
                    action("Cancel", on(ImportMessage::Cancel)).boxed(),
                ]),
            ]
        }
    };
    container(content.spacing(STYLE.spacing))
        .width(Length::Fit.max(FORM_WIDTH))
        .boxed()
}
