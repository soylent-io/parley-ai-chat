//! About window: version, license and third-party licenses.

use iced::Widget;
use iced::widget::{button, column, text};
use iced::{Element, Length};

use super::APP_NAME;
use super::style::{STYLE, scrolled};
use crate::app::{Message, WindowKind};

/// Window title.
pub const TITLE: &str = "About Parley";

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const VERSION_LABEL: &str = concat!("Version ", env!("CARGO_PKG_VERSION"));
pub(super) const COPYRIGHT: &str = "© soylent.io · MIT License";

/// Main third-party components and their licenses.
const THIRD_PARTY: &[&str] = &[
    "iced — MIT",
    "tokio — MIT",
    "tracing — MIT",
    "rusqlite — MIT",
    "SQLite — public domain",
    "serde — MIT OR Apache-2.0",
    "toml — MIT OR Apache-2.0",
    "directories — MIT OR Apache-2.0",
    "dark-light — MIT OR Apache-2.0",
    "interprocess — 0BSD OR Apache-2.0",
    "tray-icon — MIT OR Apache-2.0",
    "ksni — Unlicense",
    "genai — MIT OR Apache-2.0",
    "reqwest — MIT OR Apache-2.0",
    "rustls — Apache-2.0 OR ISC OR MIT",
    "minisign-verify — MIT",
    "keyring — MIT OR Apache-2.0",
    "opener — MIT OR Apache-2.0",
    "jiff — Unlicense OR MIT",
    "image — MIT OR Apache-2.0",
    "arboard — MIT OR Apache-2.0",
    "rfd — MIT",
    "Inter font — OFL-1.1",
    "JetBrains Mono font — OFL-1.1",
    "Lucide icons — ISC AND MIT",
];

/// These ask for their text in each copy.
const FONT_LICENSES: [&str; 3] = [
    include_str!("../../assets/fonts/Inter-OFL.txt"),
    include_str!("../../assets/fonts/JetBrainsMono-OFL.txt"),
    include_str!("../../assets/fonts/Lucide-LICENSE.txt"),
];

pub fn view<'a>() -> Element<'a, Message> {
    let licenses = THIRD_PARTY.iter().fold(
        column![text("Third-party licenses").size(STYLE.text_size)].spacing(2),
        |col, line| col.push(text(*line).size(STYLE.small_text_size).boxed()),
    );
    let fonts = FONT_LICENSES.iter().fold(
        column![text("Font and icon licenses").size(STYLE.text_size)].spacing(STYLE.spacing),
        |col, license| col.push(text(*license).size(STYLE.small_text_size).boxed()),
    );
    // Scrolls rather than clipping where text is larger than expected.
    scrolled(
        column![
            text(APP_NAME).size(STYLE.title_size),
            text(VERSION_LABEL).size(STYLE.text_size),
            text(COPYRIGHT).size(STYLE.small_text_size),
            licenses,
            button(text("Close").size(STYLE.text_size))
                .on_press(Message::CloseWindow(WindowKind::About)),
            fonts,
        ]
        .spacing(STYLE.spacing)
        .padding(STYLE.padding),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .boxed()
}
