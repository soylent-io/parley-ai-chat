//! Left sidebar: the search field, the session list or what was found, the menu of
//! a row and, without an app menu, the Settings button.

use std::ops::RangeInclusive;

use iced::Widget;
use iced::border::rounded;
use iced::keyboard::key::Named;
use iced::theme::palette::Pair;
use iced::widget::text::Rich;
use iced::widget::{
    Column, Stack, button, column, container, hover, mouse_area, opaque, pin, rich_text, row, rule,
    scrollable, sensor, space, span, stack, text, text_input,
};
use iced::{Alignment, Element, Length, Theme, mouse};
use parley_core::os::Os;
use parley_core::search::{MIN_WORD, Span};
use parley_core::session_list::{Group, Item};
use parley_core::store::{SearchHit, SessionFilter, SessionSummary};

use super::map_events::{with_ctrl_click, with_keys, without_shortcuts};
use super::style::{self, STYLE, body, secondary, small};
use super::{fonts, icons};
use crate::app::{Message, Resize, WindowKind};
use crate::downloads::SessionFormat;
use crate::sidebar::{
    Action, Direction, Event, HEADER_HEIGHT, LIST_ID, RENAME_ID, RESULT_ID, RESULTS_ID, ROW_HEIGHT,
    Rename, Results, SEARCH_ID, Sidebar, items_height, title,
};
use crate::ui::HAS_APP_MENU;

/// Logical pixels.
const WIDTH: f32 = 260.0;
const WIDTHS: RangeInclusive<f32> = 200.0..=400.0;
/// The model picker below the chat needs this much. Leaves the default width in
/// the smallest window.
const MIN_PANE_WIDTH: f32 = 450.0;
/// Easier to hit than the line in it.
pub const DIVIDER_WIDTH: f32 = 7.0;
const PADDING: f32 = 10.0;
/// Of everything but the lists: they go to the edge, with their scroll bars in the
/// padding.
const RIGHT: iced::Padding = iced::Padding {
    right: PADDING,
    ..iced::Padding::ZERO
};
/// New chat button or the header of the archived view.
const TOP_HEIGHT: f32 = 32.0;
const SEARCH_HEIGHT: f32 = 30.0;
const LIST_TOP: f32 = PADDING + SEARCH_HEIGHT + STYLE.spacing + TOP_HEIGHT + STYLE.spacing;
/// Relative to the text size.
const EXCERPT_LINE: f32 = 1.3;
const PIN_SIZE: f32 = 13.0;
const MENU_WIDTH: f32 = 170.0;
const MENU_ITEM_HEIGHT: f32 = 28.0;
const MENU_PADDING: f32 = 4.0;

/// The width to show, given the saved one and the window's.
pub fn width(saved: Option<f32>, window: f32) -> f32 {
    let (min, max) = WIDTHS.into_inner();
    let max = (window - DIVIDER_WIDTH - MIN_PANE_WIDTH).clamp(min, max);
    let saved = saved.filter(|width| width.is_finite());
    saved.unwrap_or(WIDTH).clamp(min, max)
}

/// Between the sidebar and the pane; dragging it changes the sidebar's width.
pub fn divider<'a>() -> Element<'a, Message> {
    mouse_area(
        container(rule::vertical(1))
            .align_right(DIVIDER_WIDTH)
            .style(background),
    )
    .interaction(mouse::Interaction::ResizingHorizontally)
    .on_press(Message::ResizeSidebar(Resize::Start))
    // The app may see a quick click's release only here.
    .on_release(Message::ResizeSidebar(Resize::End))
    .on_double_click(Message::ResizeSidebar(Resize::Reset))
    .boxed()
}

/// Covers the window while the divider is dragged: the mouse may leave it.
pub fn resize_cursor<'a>() -> Element<'a, Message> {
    opaque(
        mouse_area(space().width(Length::Fill).height(Length::Fill))
            .interaction(mouse::Interaction::ResizingHorizontally),
    )
    .boxed()
}

pub fn view<'a>(sidebar: &'a Sidebar, width: f32, theme: &Theme) -> Element<'a, Message> {
    let error = sidebar
        .error()
        .map(|error| container(small(error).style(text::danger)).padding(RIGHT));
    let settings = (!HAS_APP_MENU).then(|| {
        footer(
            "⚙ Settings".into(),
            Some(Message::ShowWindow(WindowKind::Settings)),
        )
    });
    let content = if sidebar.search().is_active() {
        let results = match sidebar.search().results() {
            Some(results) => results_view(sidebar, results, theme),
            None => space().height(Length::Fill).boxed(),
        };
        column![results, error, settings]
    } else {
        let archived = (sidebar.shown() == SessionFilter::Active).then(|| {
            let label = match sidebar.archived_count() {
                Some(count) => format!("Archived ({count})"),
                None => "Archived".into(),
            };
            footer(label, press(sidebar, Action::Show(SessionFilter::Archived)))
        });
        column![
            container(top(sidebar)).height(TOP_HEIGHT).padding(RIGHT),
            list(sidebar),
            error,
            column![archived, settings],
        ]
    };
    let content = column![
        container(search_field(sidebar))
            .height(SEARCH_HEIGHT)
            .padding(RIGHT),
        content.spacing(STYLE.spacing),
    ]
    .width(width)
    .spacing(STYLE.spacing)
    .padding(iced::Padding::new(PADDING).right(0.0));
    container(content)
        .height(Length::Fill)
        .style(background)
        .boxed()
}

/// Sets the sidebar off from the chat.
fn background(theme: &Theme) -> container::Style {
    container::background(theme.palette().background.weakest.color)
}

fn press(sidebar: &Sidebar, action: Action) -> Option<Message> {
    sidebar.is_ready().then_some(Message::Sidebar(action))
}

fn footer<'a>(label: String, message: Option<Message>) -> Element<'a, Message> {
    button(text(label).size(STYLE.text_size))
        .style(button::text)
        .on_press_maybe(message)
        .boxed()
}

fn search_field(sidebar: &Sidebar) -> Element<'_, Message> {
    let field = text_input("Search chats", sidebar.search().text())
        .id(SEARCH_ID)
        .size(STYLE.text_size)
        .padding([5.0, 8.0])
        .on_input_maybe(
            sidebar
                .is_ready()
                .then_some(|text| Message::Sidebar(Action::SearchInput(text))),
        )
        .on_submit(Message::Sidebar(Action::OpenHighlighted));
    let is_empty = sidebar.search().text().is_empty();
    let has_menu = sidebar.menu().is_some();
    with_keys(field, move |key| {
        let action = match key {
            Named::ArrowUp => Action::StepResult(Direction::Previous),
            Named::ArrowDown => Action::StepResult(Direction::Next),
            Named::Escape if has_menu => Action::Dismiss,
            // Otherwise it leaves the field.
            Named::Escape if !is_empty => Action::ClearSearch,
            _ => return None,
        };
        Some(Message::Sidebar(action))
    })
}

/// The new chat button or the header of the archived view.
fn top(sidebar: &Sidebar) -> Element<'_, Message> {
    match sidebar.shown() {
        SessionFilter::Active => button(text("+ New chat").size(STYLE.text_size))
            .style(secondary)
            .width(Length::Fill)
            .on_press_maybe(press(sidebar, Action::NewChat))
            .boxed(),
        SessionFilter::Archived => row![
            button(text("← Back").size(STYLE.text_size))
                .style(button::text)
                .on_press(Message::Sidebar(Action::Show(SessionFilter::Active))),
            text("Archived").size(STYLE.heading_size),
        ]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center)
        .boxed(),
    }
}

fn list(sidebar: &Sidebar) -> Element<'_, Message> {
    let list = if sidebar.is_empty() {
        note(match sidebar.shown() {
            SessionFilter::Active => "No chats yet",
            SessionFilter::Archived => "No archived chats",
        })
    } else {
        items(sidebar)
    };
    let list = scrolled(list, LIST_ID).on_scroll(|scroll| {
        Message::SidebarEvent(Event::Scrolled(scroll.viewport.absolute_offset().y))
    });
    let list = sensor(list).on_resize(|size| Message::SidebarEvent(Event::Resized(size.height)));
    match Os::current() {
        Os::MacOs => with_ctrl_click(list),
        Os::Windows | Os::Linux => list.boxed(),
    }
}

/// Fills the sidebar.
fn scrolled<'a>(
    content: Element<'a, Message>,
    id: &'static str,
) -> scrollable::Scrollable<'a, Message, Element<'a, Message>> {
    style::scrolled(content)
        .id(id)
        // iced adds the rest of an animation to where the app scrolls.
        .smooth_scroll(false)
        .width(Length::Fill)
        .height(Length::Fill)
}

/// What there is to say instead of rows.
fn note<'a>(content: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    container(fonts::chat(body(content)))
        .padding(iced::Padding::from([STYLE.spacing, 0.0]).right(PADDING))
        .boxed()
}

fn results_view<'a>(
    sidebar: &'a Sidebar,
    results: &'a Results,
    theme: &Theme,
) -> Element<'a, Message> {
    let hint = results.titles_only.then(|| {
        let hint = format!(
            "Searching titles only — type {MIN_WORD} or more characters to search messages"
        );
        container(small(hint).style(text::secondary)).padding(RIGHT)
    });
    let rows = if results.hits.is_empty() {
        note(format!("No chats match “{}”", results.text))
    } else {
        let rows = results.hits.iter().enumerate().map(|(index, hit)| {
            let is_highlighted = index == results.highlighted;
            result_row(hit, sidebar.date(&hit.session), is_highlighted, theme)
        });
        Column::with_children(rows).spacing(2.0).boxed()
    };
    column![hint, scrolled(rows, RESULTS_ID)]
        .spacing(STYLE.spacing)
        .boxed()
}

fn result_row<'a>(
    hit: &'a SearchHit,
    date: String,
    is_highlighted: bool,
    theme: &Theme,
) -> Element<'a, Message> {
    // Only `rich_text` can highlight, but tests find only `text`.
    let has_match = hit.title.iter().any(|span| span.is_match);
    let title: Element<'_, _> = if has_match {
        marked(&hit.title, STYLE.text_size, theme)
            .wrapping(text::Wrapping::None)
            .boxed()
    } else {
        fonts::chat(text(title(&hit.session)))
            .size(STYLE.text_size)
            .wrapping(text::Wrapping::None)
            .boxed()
    };
    let archived = hit.session.archived_at.map(|_| {
        container(small("Archived"))
            .padding([0.0, 4.0])
            .style(|theme: &Theme| highlight(theme.palette().background.strong.color))
    });
    let first = row![
        container(title).width(Length::Fill).clip(true),
        archived,
        fonts::chat(small(date)).wrapping(text::Wrapping::None),
    ]
    .spacing(6.0)
    .align_y(Alignment::Center);
    let excerpt = hit.message.as_ref().map(|(_, excerpt)| {
        container(
            marked(excerpt, STYLE.small_text_size, theme)
                .wrapping(text::Wrapping::WordOrGlyph)
                .line_height(EXCERPT_LINE),
        )
        .height(Length::Fit.max(2.0 * EXCERPT_LINE * STYLE.small_text_size))
        .clip(true)
    });
    let mut label = container(column![first, excerpt].spacing(2.0))
        .width(Length::Fill)
        .padding([5.0, 8.0]);
    if is_highlighted {
        label = label.id(RESULT_ID).style(selected);
    }
    let label = mouse_area(label)
        .interaction(mouse::Interaction::Pointer)
        .on_press(Message::Sidebar(Action::OpenResult(hit.session.id)));
    container(label).padding(RIGHT).boxed()
}

/// Text with its matches in a colour.
fn marked<'a>(spans: &'a [Span], size: f32, theme: &Theme) -> Rich<'a, (), Message> {
    let colors = theme.palette().warning.weak;
    let spans = spans.iter().map(|part| {
        let marked = part.is_match.then_some(colors);
        span(part.text.as_str())
            .color_maybe(marked.map(|pair| pair.text))
            .background_maybe(marked.map(|pair| pair.color))
    });
    rich_text(spans.collect::<Vec<_>>())
        .size(size)
        .font(fonts::CHAT)
}

/// Builds only the rows near the viewport; space stands in for the others.
fn items(sidebar: &Sidebar) -> Element<'_, Message> {
    let items = sidebar.items();
    let built = sidebar.built(&items);
    let gap = |items| space().height(items_height(items));
    let rows = items[built.clone()].iter().map(|&item| match item {
        Item::Header(group) => header(group),
        Item::Session(index) => session_row(sidebar, sidebar.row(index)),
    });
    let rows = column![
        gap(&items[..built.start]),
        Column::with_children(rows),
        gap(&items[built.end..]),
    ];
    // Laid over its row: the rows stay the same widgets when renaming ends by a
    // click on one, and the field keeps the focus when rows move.
    let title_field = sidebar.renaming().and_then(|rename| {
        let index = sidebar.item_index(&items, rename.id)?;
        built
            .contains(&index)
            .then(|| column![gap(&items[..index]), title_field(rename)].boxed())
    });
    Stack::with_children(std::iter::once(rows.boxed()).chain(title_field)).boxed()
}

fn header<'a>(group: Group) -> Element<'a, Message> {
    container(
        fonts::chat(text(group.title()))
            .size(STYLE.small_text_size)
            .style(text::secondary),
    )
    .align_bottom(HEADER_HEIGHT)
    .padding([4.0, 8.0])
    .boxed()
}

fn title_field(rename: &Rename) -> Element<'_, Message> {
    let field = text_input("New chat", &rename.text)
        .font(fonts::CHAT)
        .id(RENAME_ID)
        .size(STYLE.text_size)
        .padding([4.0, 7.0])
        .on_input(|text| Message::Sidebar(Action::RenameInput(text)))
        .on_submit(Message::Sidebar(Action::RenameSubmit));
    container(without_shortcuts(field))
        .center_y(ROW_HEIGHT)
        .padding(RIGHT)
        .boxed()
}

fn session_row<'a>(sidebar: &'a Sidebar, session: &'a SessionSummary) -> Element<'a, Message> {
    let id = session.id;
    let is_selected = sidebar.is_selected(id);
    let menu_open = sidebar.is_menu_open(id);
    let title = fonts::chat(text(title(session)))
        .size(STYLE.text_size)
        .wrapping(text::Wrapping::None);
    // The button covers it.
    let pin = session.pinned.then(|| {
        icons::icon(icons::PIN)
            .size(PIN_SIZE)
            .style(text::secondary)
    });
    let label = container(
        row![container(title).width(Length::Fill).clip(true), pin]
            .spacing(6.0)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .center_y(ROW_HEIGHT)
    .padding([0.0, 8.0])
    .style(move |theme: &Theme| {
        if is_selected {
            selected(theme)
        } else if menu_open {
            highlighted(theme.palette().background.weaker)
        } else {
            container::Style::default()
        }
    });
    let label = mouse_area(label)
        .interaction(mouse::Interaction::Pointer)
        .on_press(Message::Sidebar(Action::Select(id)))
        .on_double_click(Message::Sidebar(Action::StartRename(id)))
        .on_right_press(Message::Sidebar(Action::OpenMenu(id)));
    let actions = container(
        button(text("⋯").size(STYLE.text_size))
            .style(button::background)
            .height(Length::Fill)
            .padding([4.0, 10.0])
            .on_press(Message::Sidebar(Action::OpenMenu(id))),
    )
    .align_right(Length::Fill)
    .height(Length::Fill)
    .style(|theme: &Theme| highlight(theme.palette().background.strong.color.scale_alpha(0.25)));
    container(hover(label, actions)).padding(RIGHT).boxed()
}

fn selected(theme: &Theme) -> container::Style {
    highlighted(theme.palette().background.weak)
}

fn highlighted(pair: Pair) -> container::Style {
    container::Style {
        text_color: Some(pair.text),
        ..highlight(pair.color)
    }
}

fn highlight(color: iced::Color) -> container::Style {
    container::background(color).border(rounded(6))
}

/// The open row menu; covers the window.
pub fn menu(sidebar: &Sidebar, width: f32) -> Option<Element<'_, Message>> {
    let (session, y) = sidebar.menu()?;
    let id = session.id;
    let mut actions = if session.archived_at.is_none() {
        let pin = if session.pinned { "Unpin" } else { "Pin" };
        vec![
            (pin.to_owned(), Action::SetPinned(id, !session.pinned)),
            ("Rename".to_owned(), Action::StartRename(id)),
            ("Archive".to_owned(), Action::Archive(id)),
        ]
    } else {
        vec![("Unarchive".to_owned(), Action::Unarchive(id))]
    };
    let export = |format: SessionFormat| (format.export_label(), Action::Export(id, format));
    actions.extend(SessionFormat::ALL.map(export));
    actions.push(("Delete".to_owned(), Action::Delete(id)));
    let y = LIST_TOP + menu_top(y, menu_height(actions.len()), sidebar.height());
    let entries = actions.into_iter().map(|(label, action)| {
        button(text(label).size(STYLE.text_size))
            .style(menu_item)
            .width(Length::Fill)
            .height(MENU_ITEM_HEIGHT)
            .on_press(Message::Sidebar(action))
            .boxed()
    });
    let menu = container(Column::with_children(entries))
        .width(MENU_WIDTH)
        .padding(MENU_PADDING)
        .style(container::bordered_box);
    let outside = mouse_area(space().width(Length::Fill).height(Length::Fill))
        .on_press(Message::Sidebar(Action::Dismiss))
        .on_right_press(Message::Sidebar(Action::Dismiss));
    let x = width - PADDING - MENU_WIDTH;
    Some(stack![opaque(outside), pin(opaque(menu)).x(x).y(y)].boxed())
}

fn menu_item(theme: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Hovered | button::Status::Pressed => button::primary(theme, status),
        _ => button::text(theme, status),
    }
}

#[allow(clippy::cast_precision_loss)]
fn menu_height(items: usize) -> f32 {
    items as f32 * MENU_ITEM_HEIGHT + 2.0 * MENU_PADDING
}

/// Below the row at `row_top`, or above it where the list ends; relative to
/// the list.
fn menu_top(row_top: f32, menu_height: f32, list_height: f32) -> f32 {
    let below = row_top + ROW_HEIGHT;
    if below + menu_height <= list_height {
        below
    } else {
        (row_top - menu_height).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_stays_in_its_limits() {
        let smallest = crate::geometry::MIN_SIZE.width;
        for (saved, window, expected) in [
            (None, 1000.0, WIDTH),
            (None, smallest, WIDTH),
            (Some(300.0), 1000.0, 300.0),
            (Some(10.0), 1000.0, 200.0),
            (Some(4000.0), 1000.0, 400.0),
            (Some(400.0), smallest, 263.0),
            (Some(400.0), 100.0, 200.0),
            (Some(f32::NAN), 1000.0, WIDTH),
        ] {
            assert!((width(saved, window) - expected).abs() < 0.01, "{saved:?}");
        }
    }

    #[test]
    fn menu_stays_inside_the_list() {
        for (row_top, expected) in [
            (0.0, ROW_HEIGHT),
            (300.0, 300.0 + ROW_HEIGHT),
            (370.0, 270.0),
            // Too little space on both sides.
            (50.0, 50.0 + ROW_HEIGHT),
        ] {
            assert!((menu_top(row_top, 100.0, 440.0) - expected).abs() < 0.01);
        }
        assert!(menu_top(50.0, 100.0, 120.0).abs() < 0.01);
    }
}
