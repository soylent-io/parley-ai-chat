//! Settings window: one function or module per section.

mod new_chats;
mod providers;
pub(crate) mod servers;

use std::path::Path;

use iced::Widget;
use iced::widget::{Column, Row, button, checkbox, column, pick_list, row, slider, stack, text};
use iced::{Alignment, Element, Length};
use parley_core::settings::{FontSettings, Settings, ThemePreference, ToolSettings};
use parley_core::text::visible;

use super::map_events::{without_shortcuts, without_wheel};
use super::style::{STYLE, body, scrolled, slot, small};
use super::{about, fonts, question, updates};
use crate::app::{Message, WindowKind};
use crate::downloads::Downloads;
use crate::models::Models;
use crate::providers::Providers;
use crate::servers::{Question, Servers};
use crate::ui::HAS_APP_MENU;
use crate::updates::Updates;

/// Window title.
pub const TITLE: &str = "Settings";

pub const KEEP_RUNNING_LABEL: &str = "Keep running when the window is closed";
pub const NO_TRAY_HINT: &str = "No system tray found, so Parley quits when its window is closed. \
     On GNOME, install the \"AppIndicator and KStatusNotifierItem Support\" extension and restart Parley.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowSection {
    /// The [`KEEP_RUNNING_LABEL`] setting.
    KeepRunning,
    /// Linux: how to get a tray icon.
    NoTray,
    Hidden,
}

/// What the window shows.
pub struct SettingsView<'a> {
    pub settings: &'a Settings,
    pub providers: &'a Providers,
    pub servers: &'a Servers,
    /// Covers everything else.
    pub question: Option<&'a Question>,
    pub models: &'a Models,
    pub downloads: &'a Downloads,
    pub updates: &'a Updates,
    pub log_dir: &'a Path,
    pub save_error: Option<&'a str>,
    pub window_section: WindowSection,
}

pub fn view<'a>(view: &SettingsView<'a>) -> Element<'a, Message> {
    let save_error = view
        .save_error
        .map(|e| text(format!("Could not save settings: {e}")).size(STYLE.small_text_size));

    let sections = scrolled(
        column![
            slot(save_error, STYLE.padding),
            slot(Some(appearance(view.settings)), STYLE.padding),
            slot(Some(window(view)), STYLE.padding),
            slot(new_chats::view(view), STYLE.padding),
            column![
                providers::view(view.providers, view.settings),
                servers::view(view.servers, view.settings, view.models),
                tools(view.settings),
                downloads(view),
                updates_section(view),
                diagnostics(view.log_dir),
                (!HAS_APP_MENU).then(about_section),
            ]
            .spacing(STYLE.padding),
        ]
        .padding(STYLE.padding),
    )
    .width(Length::Fill)
    .height(Length::Fill);
    // Always a stack, so the sections keep their state.
    stack![sections, view.question.map(question::view)].boxed()
}

fn section(title: &str) -> Column<Element<'_, Message>> {
    column![text(title).size(STYLE.heading_size)].spacing(STYLE.spacing)
}

// Used by several sections

fn action<M>(label: &str, message: impl Into<Option<M>>) -> button::Button<'_, M, text::Text<'_>> {
    button(body(label)).on_press_maybe(message.into())
}

fn line<'a, M: 'a>(items: impl IntoIterator<Item = Element<'a, M>>) -> Row<Element<'a, M>> {
    Row::with_children(items)
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center)
}

fn labeled<'a, M: 'a>(label: &'a str, content: impl Widget<M> + 'a) -> Element<'a, M> {
    column![small(label), without_shortcuts(content)]
        .spacing(2)
        .boxed()
}

/// While a sign-in waits for the browser. `url`: of its page.
fn browser_wait<'a, M: Clone + 'a>(url: Option<&'a str>, copy: M, cancel: M) -> Element<'a, M> {
    let address = url.map(|url| {
        column![
            small("If no browser opens, visit this address:"),
            small(visible(url)),
            action("Copy", copy),
        ]
        .spacing(STYLE.spacing)
    });
    let waiting = line([
        body("Waiting for the browser…").boxed(),
        action("Cancel sign-in", cancel).boxed(),
    ]);
    column![waiting, address].spacing(STYLE.spacing).boxed()
}

fn confirm_removal<'a, M: Clone + 'a>(
    question: &'a str,
    remove: M,
    keep: M,
) -> Row<Element<'a, M>> {
    line([
        body(question).boxed(),
        action("Remove", remove).style(button::danger).boxed(),
        action("Keep", keep).boxed(),
    ])
}

/// Of the labels in front of the lists.
const LABEL_WIDTH: f32 = 100.0;
/// Fixed, or iced measures every font on each redraw.
const FONT_LIST_WIDTH: f32 = 260.0;
const FONT_LIST_HEIGHT: f32 = 300.0;

fn appearance(settings: &Settings) -> Column<Element<'_, Message>> {
    let line = |label, list: Element<'static, Message>| {
        row![text(label).size(STYLE.text_size).width(LABEL_WIDTH), list]
            .spacing(STYLE.spacing)
            .align_y(Alignment::Center)
    };
    let theme = pick_list(
        Some(settings.theme),
        ThemePreference::ALL,
        ThemePreference::to_string,
    )
    .on_select(Message::ThemeChanged)
    .text_size(STYLE.text_size);
    let choices = fonts::choices();
    let current = settings.fonts.clone();
    let chat = pick_list(
        fonts::chosen(&choices.chat, current.chat.as_deref()),
        &choices.chat[..],
        fonts::Choice::to_string,
    )
    .on_select({
        let current = current.clone();
        move |choice| {
            Message::FontsChanged(FontSettings {
                chat: choice.name,
                ..current.clone()
            })
        }
    })
    .width(FONT_LIST_WIDTH)
    .menu_height(Length::Fit.max(FONT_LIST_HEIGHT))
    .text_size(STYLE.text_size);
    let code = pick_list(
        fonts::chosen(&choices.code, current.code.as_deref()),
        &choices.code[..],
        fonts::Choice::to_string,
    )
    .on_select(move |choice| {
        Message::FontsChanged(FontSettings {
            code: choice.name,
            ..current.clone()
        })
    })
    .width(FONT_LIST_WIDTH)
    .menu_height(Length::Fit.max(FONT_LIST_HEIGHT))
    .text_size(STYLE.text_size);
    section("Appearance")
        .push(line("Theme", without_wheel(theme)).boxed())
        .push(line("Chat font", without_wheel(chat)).boxed())
        .push(line("Code font", without_wheel(code)).boxed())
}

fn window<'a>(view: &SettingsView<'a>) -> Option<Column<Element<'a, Message>>> {
    let content: Element<'a, Message> = match view.window_section {
        WindowSection::KeepRunning => checkbox(view.settings.keep_running)
            .label(KEEP_RUNNING_LABEL)
            .text_size(STYLE.text_size)
            .on_toggle(Message::KeepRunningChanged)
            .boxed(),
        WindowSection::NoTray => text(NO_TRAY_HINT).size(STYLE.small_text_size).boxed(),
        WindowSection::Hidden => return None,
    };
    Some(section("Window").push(content))
}

const LIMIT_WIDTH: f32 = 200.0;

fn tools(settings: &Settings) -> Column<Element<'_, Message>> {
    let limit = settings.tools.max_calls_per_turn;
    let limit_row = row![
        text("Most tool calls per message").size(STYLE.text_size),
        slider(ToolSettings::CALLS, limit, Message::ToolCallLimitChanged).width(LIMIT_WIDTH),
        text(limit).size(STYLE.text_size),
    ];
    let limit_row = limit_row.spacing(STYLE.spacing).align_y(Alignment::Center);
    section("Tools").push(without_wheel(limit_row))
}

fn downloads<'a>(view: &SettingsView<'a>) -> Column<Element<'a, Message>> {
    let folder = view.downloads.folder(view.settings);
    section("Downloads").push(super::downloads::settings(
        view.settings.downloads.mode,
        folder,
    ))
}

fn updates_section<'a>(view: &SettingsView<'a>) -> Option<Column<Element<'a, Message>>> {
    let updates = updates::settings(view.updates, view.settings)?;
    Some(section("Updates").push(updates))
}

fn diagnostics(log_dir: &Path) -> Column<Element<'_, Message>> {
    section("Diagnostics")
        .push(text("Log folder").size(STYLE.text_size).boxed())
        .push(
            text(log_dir.to_string_lossy())
                .size(STYLE.small_text_size)
                .wrapping(text::Wrapping::WordOrGlyph)
                .boxed(),
        )
}

fn about_section<'a>() -> Column<Element<'a, Message>> {
    section("About")
        .push(text(about::VERSION_LABEL).size(STYLE.text_size).boxed())
        .push(text(about::COPYRIGHT).size(STYLE.small_text_size).boxed())
        .push(
            button(text(about::TITLE).size(STYLE.text_size))
                .on_press(Message::ShowWindow(WindowKind::About))
                .boxed(),
        )
}
