//! Replies as Markdown, in colours that follow the app theme.

use std::cell::{Cell, RefCell};

use iced::theme::palette::mix;
use iced::widget::markdown::{
    self, Bullet, HeadingLevel, Highlight, Settings, Style, Text, Uri, Viewer,
};
use iced::widget::{button, checkbox, column, container, row, scrollable, space, stack, text};
use iced::{Alignment, Color, Element, Length, Pixels, Theme, border};
use iced_highlighter::Theme as CodeTheme;
use parley_core::domain::{MessageId, SessionId};

use crate::app::Message;
use crate::chat::{Action, HighlightCache, MessageView};
use crate::downloads::{Subject, save_message};
use crate::ui::fonts;
use crate::ui::selectable::{self, Role};
use crate::ui::style::STYLE;

/// WCAG AA for text.
const MIN_CONTRAST: f32 = 4.5;

/// How replies look in a theme.
pub struct ReplyStyle {
    settings: Settings,
    code_theme: CodeTheme,
}

impl ReplyStyle {
    pub fn new(theme: &Theme) -> Self {
        Self {
            settings: settings(theme),
            code_theme: code_theme(theme),
        }
    }
}

pub fn view<'a>(message: &'a MessageView, style: &ReplyStyle) -> Element<'a, Message> {
    let viewer = ReplyViewer {
        message: message.message.id,
        session: message.message.session_id,
        code_theme: style.code_theme,
        highlights: &message.highlights,
        code_blocks: Cell::new(0),
        tables: Cell::new(0),
        role: Role::Block,
    };
    let items = message.content.items();
    markdown::view_with(items, style.settings, &viewer)
}

fn settings(theme: &Theme) -> Settings {
    let size = |factor| Pixels(STYLE.text_size * factor);
    Settings {
        h1_size: size(1.6),
        h2_size: size(1.4),
        h3_size: size(1.2),
        h4_size: size(1.1),
        code_size: size(0.92),
        ..Settings::with_text_size(STYLE.text_size, markdown_style(theme))
    }
}

/// Inline code and links. iced's own style is made for dark themes.
fn markdown_style(theme: &Theme) -> Style {
    let palette = theme.extended_palette();
    let code = palette.background.weak;
    Style {
        inline_code_color: code.text,
        inline_code_highlight: Highlight {
            background: code.color.into(),
            border: border::rounded(4),
        },
        link_color: readable(
            palette.primary.base.color,
            palette.background.base.color,
            palette.background.base.text,
        ),
        font: fonts::CHAT,
        ..Style::from_palette(theme.palette())
    }
}

/// `color`, moved towards `text` until it can be read on `background`.
fn readable(color: Color, background: Color, text: Color) -> Color {
    (0..=20_u8)
        .map(|step| mix(color, text, f32::from(step) / 20.0))
        .find(|color| color.relative_contrast(background) >= MIN_CONTRAST)
        .unwrap_or(text)
}

fn code_theme(theme: &Theme) -> CodeTheme {
    if theme.extended_palette().is_dark {
        CodeTheme::Base16Ocean
    } else {
        CodeTheme::InspiredGitHub
    }
}

/// The colours the code theme is made for: its background and plain text.
fn code_colors(theme: CodeTheme) -> (Color, Color) {
    if theme.is_dark() {
        (
            Color::from_rgb8(0x2B, 0x30, 0x3B),
            Color::from_rgb8(0xC0, 0xC5, 0xCE),
        )
    } else {
        (
            Color::from_rgb8(0xF6, 0xF8, 0xFA),
            Color::from_rgb8(0x32, 0x32, 0x32),
        )
    }
}

fn marker<'a>(marker: impl text::IntoFragment<'a>, size: Pixels) -> selectable::Text<'a, Message> {
    selectable::Text::plain(marker, size).role(Role::Marker)
}

struct ReplyViewer<'a> {
    message: MessageId,
    session: SessionId,
    code_theme: CodeTheme,
    highlights: &'a RefCell<HighlightCache>,
    /// Blocks drawn so far: their place in the message identifies them.
    code_blocks: Cell<usize>,
    tables: Cell<usize>,
    /// Of the texts.
    role: Role,
}

impl<'a> ReplyViewer<'a> {
    fn rich(
        &self,
        text: &Text,
        size: Pixels,
        settings: &Settings,
    ) -> selectable::Text<'a, Message> {
        selectable::Text::new(text.spans(settings.style), size)
            .role(self.role)
            .on_link(Self::on_link_click)
    }

    fn list_item(
        &self,
        marker: Element<'a, Message>,
        bullet: &'a Bullet,
        settings: &Settings,
    ) -> Element<'a, Message> {
        let (Bullet::Point { items } | Bullet::Task { items, .. }) = bullet;
        let inner = Settings {
            spacing: settings.spacing * 0.6,
            ..*settings
        };
        row![marker, markdown::view_with(items, inner, self)]
            .spacing(settings.spacing)
            .into()
    }
}

impl<'a> Viewer<'a, Message> for ReplyViewer<'a> {
    fn on_link_click(url: Uri) -> Message {
        Message::Chat(Action::OpenLink(url))
    }

    fn heading(
        &self,
        settings: Settings,
        level: &'a HeadingLevel,
        text: &'a Text,
        index: usize,
    ) -> Element<'a, Message> {
        let size = match level {
            HeadingLevel::H1 => settings.h1_size,
            HeadingLevel::H2 => settings.h2_size,
            HeadingLevel::H3 => settings.h3_size,
            HeadingLevel::H4 => settings.h4_size,
            HeadingLevel::H5 => settings.h5_size,
            HeadingLevel::H6 => settings.h6_size,
        };
        let above = if index > 0 {
            settings.text_size.0 / 2.0
        } else {
            0.0
        };
        container(self.rich(text, size, &settings))
            .padding(iced::Padding::ZERO.top(above))
            .into()
    }

    fn paragraph(&self, settings: Settings, text: &Text) -> Element<'a, Message> {
        self.rich(text, settings.text_size, &settings).into()
    }

    // The lists look as iced's, with bullets and numbers that can be selected.

    fn unordered_list(&self, settings: Settings, bullets: &'a [Bullet]) -> Element<'a, Message> {
        let line_height = text::LineHeight::default().to_absolute(settings.text_size);
        let bullets = bullets.iter().map(|bullet| {
            let marker: Element<'_, _> = match bullet {
                Bullet::Point { .. } => marker("•", settings.text_size).into(),
                Bullet::Task { done, .. } => {
                    let copied = if *done { "[x]" } else { "[ ]" };
                    let copied = marker(copied, settings.text_size)
                        .wrapping(text::Wrapping::None)
                        .color(|_| Color::TRANSPARENT);
                    let shown = checkbox(*done).size(settings.text_size);
                    // The first one decides the size.
                    stack![container(shown).center_y(line_height), copied].into()
                }
            };
            self.list_item(marker, bullet, &settings)
        });
        column(bullets)
            .spacing(settings.spacing * 0.75)
            .padding([0.0, settings.spacing.0])
            .into()
    }

    fn ordered_list(
        &self,
        settings: Settings,
        start: u64,
        bullets: &'a [Bullet],
    ) -> Element<'a, Message> {
        let last = start.saturating_add(bullets.len().saturating_sub(1) as u64);
        // Two digits are about as wide as the text is high.
        let digits = u16::try_from(last.to_string().len()).unwrap_or(u16::MAX);
        let width = settings.text_size.0 * (f32::from(digits.div_ceil(2)) + 1.0);
        let bullets = (start..).zip(bullets).map(|(number, bullet)| {
            let number =
                container(marker(format!("{number}."), settings.text_size)).align_right(width);
            self.list_item(number.into(), bullet, &settings)
        });
        column(bullets).spacing(settings.spacing * 0.75).into()
    }

    fn table(
        &self,
        settings: Settings,
        columns: &'a [markdown::Column],
        rows: &'a [markdown::Row],
    ) -> Element<'a, Message> {
        self.tables.set(self.tables.get() + 1);
        let cells = ReplyViewer {
            // Cells have neither.
            code_blocks: Cell::new(0),
            tables: Cell::new(0),
            role: Role::Cell {
                message: self.message,
                table: self.tables.get(),
            },
            ..*self
        };
        markdown::table(&cells, settings, columns, rows)
    }

    /// Images are not loaded.
    fn image(
        &self,
        settings: Settings,
        _url: &'a Uri,
        _title: &'a str,
        alt: &Text,
    ) -> Element<'a, Message> {
        let alt = selectable::Text::new(alt.spans(settings.style), settings.text_size);
        if matches!(self.role, Role::Cell { .. }) {
            // A container of its own would look like another cell when copied.
            return alt.role(self.role).into();
        }
        container(alt)
            .padding(settings.spacing.0)
            .style(|theme: &Theme| {
                let weak = theme.extended_palette().background.weak;
                container::background(weak.color)
                    .color(weak.text)
                    .border(border::rounded(4))
            })
            .into()
    }

    fn code_block(
        &self,
        settings: Settings,
        language: Option<&'a str>,
        code: &'a str,
        _lines: &'a [Text],
    ) -> Element<'a, Message> {
        let index = self.code_blocks.replace(self.code_blocks.get() + 1);
        let fence = language;
        let language = language.unwrap_or_default();
        let mut highlights = self.highlights.borrow_mut();
        let lines = highlights.lines(index, self.code_theme, language, code);
        let lines = lines.iter().map(|line| {
            selectable::Text::new(line.clone(), settings.code_size)
                .font(settings.style.code_block_font)
                .into()
        });
        let bar = scrollable::Scrollbar::new().width(6).scroller_width(6);
        let code_lines = scrollable(container(column(lines)).padding(settings.code_size))
            .direction(scrollable::Direction::Horizontal(bar))
            .width(Length::Fill);
        let (background, color) = code_colors(self.code_theme);
        let action = |label| {
            button(text(label).size(STYLE.small_text_size))
                .style(move |theme, status| button::Style {
                    text_color: match status {
                        button::Status::Hovered | button::Status::Pressed => color,
                        _ => color.scale_alpha(0.8),
                    },
                    ..button::text(theme, status)
                })
                .padding([4.0, 8.0])
        };
        let session = self.session;
        let save = action("Save").on_press_with(move || {
            save_message(Subject::Code {
                session,
                language: fence.map(str::to_owned),
                code: code.to_owned(),
            })
        });
        let copy = action("Copy").on_press_with(|| {
            // Without the line break before the closing fence.
            let code = code.strip_suffix('\n').unwrap_or(code);
            Message::Chat(Action::Copy(code.to_owned()))
        });
        let header = row![
            text(language).size(STYLE.small_text_size),
            space::horizontal(),
            save,
            copy
        ]
        .align_y(Alignment::Center)
        .padding(iced::Padding::ZERO.left(settings.code_size.0));
        let is_dark = self.code_theme.is_dark();
        container(column![header, code_lines])
            .width(Length::Fill)
            .style(move |theme: &Theme| {
                let border = border::rounded(6)
                    .color(theme.extended_palette().background.strong.color)
                    .width(if is_dark { 0.0 } else { 1.0 });
                container::background(background)
                    .color(color)
                    .border(border)
            })
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_theme_follows_the_app_theme() {
        assert_eq!(code_theme(&Theme::Light), CodeTheme::InspiredGitHub);
        assert_eq!(code_theme(&Theme::Dark), CodeTheme::Base16Ocean);
    }

    #[test]
    fn colors_are_readable_in_both_themes() {
        let [light, dark] = [Theme::Light, Theme::Dark].map(|theme| {
            let style = markdown_style(&theme);
            let iced::Background::Color(code) = style.inline_code_highlight.background else {
                panic!("not a color");
            };
            assert!(style.inline_code_color.relative_contrast(code) >= MIN_CONTRAST);
            let background = theme.palette().background;
            assert!(style.link_color.relative_contrast(background) >= MIN_CONTRAST);
            let (code_background, code_text) = code_colors(code_theme(&theme));
            assert!(code_text.relative_contrast(code_background) >= MIN_CONTRAST);
            (style.inline_code_color, code, style.link_color)
        });
        assert_ne!(light.0, dark.0);
        assert_ne!(light.1, dark.1);
        assert_ne!(light.2, dark.2);
        assert!(light.1.relative_luminance() > 0.5, "a light background");
    }
}
