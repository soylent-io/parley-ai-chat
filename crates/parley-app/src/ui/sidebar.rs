//! Left sidebar: the session list, its row menu and the Settings button.

use iced::border::rounded;
use iced::widget::{
    Column, Stack, button, column, container, hover, mouse_area, opaque, pin, row, scrollable,
    sensor, space, stack, text, text_input,
};
use iced::{Alignment, Element, Length, Theme, mouse};
use parley_core::os::Os;
use parley_core::session_list::{Group, Item};
use parley_core::store::{SessionFilter, SessionSummary};

use super::map_events::{with_ctrl_click, without_shortcuts};
use super::style::STYLE;
use crate::app::Message;
use crate::sidebar::{
    Action, Event, HEADER_HEIGHT, LIST_ID, RENAME_ID, ROW_HEIGHT, Rename, Sidebar, items_height,
    title,
};

/// Logical pixels.
const WIDTH: f32 = 260.0;
const PADDING: f32 = 10.0;
/// New chat button or the header of the archived view.
const TOP_HEIGHT: f32 = 32.0;
const LIST_TOP: f32 = PADDING + TOP_HEIGHT + STYLE.spacing;
/// Keeps the "⋯" buttons clear of the scroll bar.
const SCROLLBAR: f32 = 8.0;
const MENU_WIDTH: f32 = 130.0;
const MENU_ITEM_HEIGHT: f32 = 28.0;
const MENU_PADDING: f32 = 4.0;

pub fn view(sidebar: &Sidebar) -> Element<'_, Message> {
    let press = |action| sidebar.is_ready().then_some(Message::Sidebar(action));
    let (top, empty): (Element<'_, Message>, _) = match sidebar.shown() {
        SessionFilter::Active => (
            button(text("+ New chat").size(STYLE.text_size))
                .width(Length::Fill)
                .on_press_maybe(press(Action::NewChat))
                .into(),
            "No chats yet",
        ),
        SessionFilter::Archived => (
            row![
                button(text("← Back").size(STYLE.text_size))
                    .style(button::text)
                    .on_press(Message::Sidebar(Action::Show(SessionFilter::Active))),
                text("Archived").size(STYLE.heading_size),
            ]
            .spacing(STYLE.spacing)
            .align_y(Alignment::Center)
            .into(),
            "No archived chats",
        ),
    };
    let list = if sidebar.is_empty() {
        container(text(empty).size(STYLE.text_size))
            .padding([STYLE.spacing, 0.0])
            .into()
    } else {
        items(sidebar)
    };
    let list = scrollable(list)
        .id(LIST_ID)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(SCROLLBAR - 2.0)
                .scroller_width(SCROLLBAR - 2.0),
        ))
        .on_scroll(|viewport| Message::SidebarEvent(Event::Scrolled(viewport.absolute_offset().y)))
        .width(Length::Fill)
        .height(Length::Fill);
    let list = sensor(list).on_resize(|size| Message::SidebarEvent(Event::Resized(size.height)));
    let list = match Os::current() {
        Os::MacOs => with_ctrl_click(list),
        Os::Windows | Os::Linux => list.into(),
    };

    let error = sidebar.error().map(|error| {
        text(error)
            .size(STYLE.small_text_size)
            .style(text::danger)
            .wrapping(text::Wrapping::WordOrGlyph)
    });
    let footer = |label, message| {
        button(text(label).size(STYLE.text_size))
            .style(button::text)
            .on_press_maybe(message)
    };
    let archived = (sidebar.shown() == SessionFilter::Active).then(|| {
        let label = match sidebar.archived_count() {
            Some(count) => format!("Archived ({count})"),
            None => "Archived".into(),
        };
        footer(label, press(Action::Show(SessionFilter::Archived)))
    });
    column![
        container(top).height(TOP_HEIGHT),
        list,
        error,
        column![
            archived,
            footer("⚙ Settings".into(), Some(Message::OpenSettings)),
        ],
    ]
    .width(WIDTH)
    .spacing(STYLE.spacing)
    .padding(PADDING)
    .into()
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
            .then(|| column![gap(&items[..index]), title_field(rename)].into())
    });
    Stack::with_children(std::iter::once(rows.into()).chain(title_field)).into()
}

fn header<'a>(group: Group) -> Element<'a, Message> {
    container(
        text(group.title())
            .size(STYLE.small_text_size)
            .style(text::secondary),
    )
    .align_bottom(HEADER_HEIGHT)
    .padding([4.0, 8.0])
    .into()
}

fn title_field(rename: &Rename) -> Element<'_, Message> {
    let field = text_input("New chat", &rename.text)
        .id(RENAME_ID)
        .size(STYLE.text_size)
        .padding([4.0, 7.0])
        .on_input(|text| Message::Sidebar(Action::RenameInput(text)))
        .on_submit(Message::Sidebar(Action::RenameSubmit));
    container(without_shortcuts(field))
        .center_y(ROW_HEIGHT)
        .padding(iced::Padding::ZERO.right(SCROLLBAR))
        .into()
}

fn session_row<'a>(sidebar: &'a Sidebar, session: &'a SessionSummary) -> Element<'a, Message> {
    let id = session.id;
    let selected = sidebar.is_selected(id);
    let menu_open = sidebar.is_menu_open(id);
    let label = container(
        text(title(session))
            .size(STYLE.text_size)
            .wrapping(text::Wrapping::None),
    )
    .width(Length::Fill)
    .center_y(ROW_HEIGHT)
    .padding([0.0, 8.0])
    .clip(true)
    .style(move |theme: &Theme| {
        let background = theme.extended_palette().background;
        let pair = if selected {
            theme.extended_palette().primary.weak
        } else if menu_open {
            background.weak
        } else {
            return container::Style::default();
        };
        container::Style {
            text_color: Some(pair.text),
            ..highlight(pair.color)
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
    .style(|theme: &Theme| {
        highlight(
            theme
                .extended_palette()
                .background
                .strong
                .color
                .scale_alpha(0.25),
        )
    });
    container(hover(label, actions))
        .padding(iced::Padding::ZERO.right(SCROLLBAR))
        .into()
}

fn highlight(color: iced::Color) -> container::Style {
    container::background(color).border(rounded(6))
}

/// The open row menu; covers the window.
pub fn menu(sidebar: &Sidebar) -> Option<Element<'_, Message>> {
    let (session, y) = sidebar.menu()?;
    let id = session.id;
    let actions = if session.archived_at.is_none() {
        vec![
            ("Rename", Action::StartRename(id)),
            ("Archive", Action::Archive(id)),
            ("Delete", Action::Delete(id)),
        ]
    } else {
        vec![
            ("Unarchive", Action::Unarchive(id)),
            ("Delete", Action::Delete(id)),
        ]
    };
    let y = LIST_TOP + menu_top(y, menu_height(actions.len()), sidebar.height());
    let entries = actions.into_iter().map(|(label, action)| {
        button(text(label).size(STYLE.text_size))
            .style(menu_item)
            .width(Length::Fill)
            .height(MENU_ITEM_HEIGHT)
            .on_press(Message::Sidebar(action))
            .into()
    });
    let menu = container(Column::with_children(entries))
        .width(MENU_WIDTH)
        .padding(MENU_PADDING)
        .style(container::bordered_box);
    let outside = mouse_area(space().width(Length::Fill).height(Length::Fill))
        .on_press(Message::Sidebar(Action::Dismiss))
        .on_right_press(Message::Sidebar(Action::Dismiss));
    let x = WIDTH - PADDING - SCROLLBAR - MENU_WIDTH;
    Some(stack![opaque(outside), pin(opaque(menu)).x(x).y(y)].into())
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
