//! Settings → MCP Servers: the list, the form and the import.

use iced::widget::{
    Column, checkbox, column, container, pick_list, radio, row, rule, text, text_editor, text_input,
};
use iced::{Alignment, Element, Font, Length, Widget};
use parley_core::Redacted;
use parley_core::mcp::{McpServer, McpTool, SamplingPolicy, StartPolicy, Transport};
use parley_core::settings::Settings;
use parley_core::text::{shortened, visible, visible_line};
use parley_core::tools::Approval;
use parley_mcp::ServerStatus;

use super::{STYLE, action, browser_wait, confirm_removal, labeled, line, section};
use crate::app;
use crate::models::Models;
use crate::servers::form::{Form, FormMessage, Kind, Row as FormRow};
use crate::servers::import::{Import, ImportMessage};
use crate::servers::{Details, Message, Page, Place, Servers, address, status_text, tool_count};
use crate::ui::map_events::{editor_without_shortcuts, without_shortcuts, without_wheel};
use crate::ui::models::short_picker;
use crate::ui::style::{
    body, disclosure, muted, scrolled, scrolled_box, slot, small, small_button,
};

const FORM_WIDTH: f32 = 560.0;
const NAME_WIDTH: f32 = 170.0;
const TIMEOUT_WIDTH: f32 = 80.0;
const LOG_HEIGHT: f32 = 200.0;
/// Of its output, below the error of a failed server; the log has more.
const FAILED_LINES: usize = 5;
const IMPORT_HEIGHT: f32 = 180.0;
/// Of descriptions, which servers write for models.
const DESCRIPTION_CHARS: usize = 200;

pub fn view<'a>(
    servers: &'a Servers,
    settings: &'a Settings,
    models: &Models,
) -> Element<'a, app::Message> {
    let content = match &servers.page {
        Page::List => list(servers, settings),
        Page::Form(form) => form_view(form, settings, models),
        Page::Import(import) => import_view(import),
    };
    let error = servers.error.as_deref().map(|error| small(visible(error)));
    let content = column![slot(error, STYLE.spacing), content];
    section("MCP servers")
        .push(content.map(app::Message::Servers).boxed())
        .boxed()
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

fn server_view<'a>(servers: &'a Servers, server: &'a McpServer) -> Element<'a, Message> {
    let id = || server.id.clone();
    let mcp = servers.mcp();
    let status = mcp.status(&server.id);
    let is_signed_in = mcp.is_signed_in(&server.id);
    let cache = mcp.cache(&server.id);
    let kind = match server.transport {
        Transport::Stdio { .. } => "Local",
        Transport::Http { .. } => "HTTP",
    };
    let state = status_text(server, &status);
    let count = cache.as_ref().map(|cache| tool_count(cache.tools.len()));
    let signed_in = is_signed_in.then(|| "Signed in".to_owned());
    let parts = [
        Some(kind.to_owned()),
        Some(state.to_owned()),
        signed_in,
        count,
    ];
    let details = parts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let toggle = checkbox(server.enabled)
        .label(visible_line(&server.name))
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
        // The status is newer than the result of a check.
        match (&status, servers.check_result(&server.id)) {
            (ServerStatus::Failed(error), _) => Some(failure(error)),
            (_, Some(Ok(found))) => Some(small(format!("Connected: {found}"))),
            (ServerStatus::Running, _) | (_, None) => None,
            (_, Some(Err(error))) => Some(failure(error)),
        }
    };
    let shown = servers.shown.as_ref().filter(|(of, _)| *of == server.id);
    let shown = shown.map(|(_, details)| *details);
    let has_failed = matches!(status, ServerStatus::Failed(_));
    let last_output = (has_failed && shown != Some(Details::Log)).then(|| {
        let lines = mcp.output(&server.id);
        let last = lines[lines.len().saturating_sub(FAILED_LINES)..].join("\n");
        (!last.is_empty()).then(|| small(visible(&last).into_owned()).font(Font::MONOSPACE))
    });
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
        servers
            .is_signing_in(&server.id)
            .then(|| sign_in_view(servers, server)),
        last_output,
        actions(servers, server, &status, is_signed_in, is_checking, shown),
        below,
    ]
    .spacing(STYLE.spacing / 2.0)
    .boxed()
}

/// While the browser is open.
fn sign_in_view<'a>(servers: &'a Servers, server: &McpServer) -> Element<'a, Message> {
    let cancel = Message::CancelSignIn(server.id.clone(), None);
    let copy = Message::CopySignInPage(server.id.clone());
    browser_wait(servers.sign_in_page(&server.id), copy, cancel)
}

fn failure<'a>(error: &str) -> text::Text<'a> {
    small(visible(error).into_owned()).style(text::danger)
}

fn actions<'a>(
    servers: &Servers,
    server: &McpServer,
    status: &ServerStatus,
    is_signed_in: bool,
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
        let buttons = (Message::ConfirmRemove, Message::CancelRemove);
        return confirm_removal(question, buttons.0, buttons.1).boxed();
    }
    let show = |label: &'static str, details| {
        disclosure(label, shown == Some(details))
            .on_press(Message::Show(id(), details))
            .boxed()
    };
    let wants_sign_in = match status {
        ServerStatus::SignInRequired | ServerStatus::SignedOut => true,
        _ => servers.mcp().wants_sign_in(&server.id) || (has_client(server) && !is_signed_in),
    };
    let sign_in = (wants_sign_in && !servers.is_signing_in(&server.id))
        .then(|| action("Sign in", Message::SignIn(id(), Place::Settings)).boxed());
    let can_sign_out = servers.mcp().can_sign_out(&server.id);
    let sign_out = can_sign_out.then(|| action("Sign out", Message::SignOut(id())).boxed());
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
    let buttons = sign_in.into_iter().chain(sign_out).chain(buttons);
    line(buttons).wrap().boxed()
}

/// The user entered something for the sign-in, so there is one.
fn has_client(server: &McpServer) -> bool {
    let client = server.sign_in_client();
    client.is_some_and(|(_, client)| !client.is_default())
}

fn tools_view<'a>(server: &'a McpServer, tools: &[McpTool]) -> Element<'a, Message> {
    let identity = server.identity();
    let is_allowed =
        |tool: &McpTool| server.approval(&tool.name, &identity) == Approval::AlwaysAllow;
    let all_allowed = tools.iter().all(is_allowed);
    let id = server.id.clone();
    let allow_all = (!tools.is_empty()).then(|| {
        let label = if all_allowed {
            "Ask for all"
        } else {
            "Allow all"
        };
        small_button(label).on_press(Message::AllowAll(id, !all_allowed))
    });
    let tools = tools
        .iter()
        .map(|tool| tool_view(server, tool, is_allowed(tool)));
    let tools = Column::with_children(tools).spacing(STYLE.spacing);
    container(column![allow_all, tools].spacing(STYLE.spacing))
        .padding(iced::Padding::ZERO.left(STYLE.padding))
        .boxed()
}

fn tool_view<'a>(server: &McpServer, tool: &McpTool, is_allowed: bool) -> Element<'a, Message> {
    let (id, name) = (server.id.clone(), tool.name.clone());
    let enabled = checkbox(server.is_tool_enabled(&tool.name))
        .label(visible_line(&tool.name).into_owned())
        .text_size(STYLE.text_size)
        .on_toggle(move |on| Message::EnableTool(id.clone(), name.clone(), on));
    let (id, name) = (server.id.clone(), tool.name.clone());
    let allowed = checkbox(is_allowed)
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
    let description = shortened(&tool.description, DESCRIPTION_CHARS);
    column![
        line(items).wrap(),
        (!description.is_empty()).then(|| muted(visible(&description).into_owned())),
    ]
    .spacing(2)
    .boxed()
}

fn log_view<'a>(lines: &[String]) -> Element<'a, Message> {
    if lines.is_empty() {
        return muted("The server wrote nothing.").boxed();
    }
    let lines = small(visible(&lines.join("\n")).into_owned()).font(Font::MONOSPACE);
    scrolled_box(scrolled(lines).anchor_bottom(), LOG_HEIGHT)
}

// Form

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

fn form_view<'a>(form: &'a Form, settings: &Settings, models: &Models) -> Element<'a, Message> {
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
            client_view(form, idle),
            row![
                column![small("Start"), without_wheel(start)].spacing(2),
                labeled("Time limit of a call (seconds)", timeout),
            ]
            .spacing(STYLE.padding),
            new_chats,
            requests_view(form, idle, settings, models),
            form.error
                .as_deref()
                .map(|error| body(visible(error)).style(text::danger)),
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

/// What the server may ask for while it works.
fn requests_view<'a>(
    form: &'a Form,
    idle: bool,
    settings: &Settings,
    models: &Models,
) -> Element<'a, Message> {
    let policy = pick_list(
        Some(form.sampling),
        SamplingPolicy::ALL,
        SamplingPolicy::to_string,
    )
    .on_select(|policy| Message::Form(FormMessage::Sampling(policy)))
    .text_size(STYLE.text_size);
    let details = (form.sampling != SamplingPolicy::Off).then(|| {
        let model = short_picker(
            models,
            settings,
            (form.sampling_endpoint.as_ref(), &form.sampling_model),
            Some("Automatic"),
            |endpoint| Message::Form(FormMessage::SamplingEndpoint(endpoint)),
            |model| Message::Form(FormMessage::SamplingModel(model)),
        );
        let tokens = field("", &form.max_tokens, idle, FormMessage::MaxTokens);
        column![
            column![small("Model for these requests"), model].spacing(2),
            labeled("Max tokens of a reply", tokens.width(TIMEOUT_WIDTH)),
        ]
        .spacing(STYLE.spacing)
    });
    let unasked = (form.sampling == SamplingPolicy::AlwaysAllow).then(|| {
        small("The server uses the model without asking, and you pay for it.").style(text::warning)
    });
    let elicitation = checkbox(form.elicitation)
        .label("May ask you for input (forms and web pages)")
        .text_size(STYLE.text_size)
        .on_toggle(|on| Message::Form(FormMessage::Elicitation(on)));
    column![
        column![
            small("Use of your models by the server (sampling)"),
            without_wheel(policy)
        ]
        .spacing(2),
        unasked,
        details,
        elicitation,
    ]
    .spacing(STYLE.spacing)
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

/// For the sign-in, which servers with headers do not have.
fn client_view(form: &Form, idle: bool) -> Option<Element<'_, Message>> {
    let has_client = !form.client_id.is_empty()
        || !form.client_secret.expose().is_empty()
        || form.has_client_secret
        || !form.scopes.is_empty();
    if form.kind != Kind::Http || !(form.rows().is_empty() || has_client) {
        return None;
    }
    let hint = if form.has_client_secret {
        "Stored; type to replace it"
    } else {
        "Only if the client ID has one"
    };
    let secret = field(hint, form.client_secret.expose(), idle, |secret| {
        FormMessage::ClientSecret(Redacted::new(secret))
    });
    let remove = form.has_client_secret.then(|| {
        let remove = Message::Form(FormMessage::RemoveClientSecret);
        small_button("Remove").on_press_maybe(idle.then_some(remove))
    });
    let secret = row![without_shortcuts(secret.secure(true)), remove]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center);
    let id = field("", &form.client_id, idle, FormMessage::ClientId);
    let scopes = field(
        "Those the server asks for",
        &form.scopes,
        idle,
        FormMessage::Scopes,
    );
    let fields = column![
        small("Sign-in in the browser (most servers need nothing here)"),
        labeled("Client ID", id),
        labeled("Client secret (kept in the keychain)", secret),
        labeled("Scopes", scopes),
    ];
    Some(fields.spacing(STYLE.spacing / 2.0).boxed())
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
    let error = error.map(|error| body(visible(error)).style(text::danger));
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
                        .label(visible_line(&server.name))
                        .text_size(STYLE.text_size)
                        .on_toggle(move |chosen| {
                            Message::ImportPage(ImportMessage::Choose(index, chosen))
                        });
                    let secrets = server.secret_names();
                    let secrets = (!secrets.is_empty()).then(|| {
                        let names = secrets.join(", ");
                        muted(format!("Kept in the keychain: {}", visible_line(&names)))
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
                        .label(visible_line(&entry.name))
                        .text_size(STYLE.text_size),
                    small(format!("Skipped: {}", visible_line(reason))),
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
