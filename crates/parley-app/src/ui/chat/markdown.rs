//! Replies as Markdown, in colours that follow the app theme.

use std::cell::{Cell, RefCell};

use iced::theme::palette::mix;
use iced::widget::markdown::{self, Highlight, Settings, Style, Text, Uri, Viewer};
use iced::widget::{button, column, container, rich_text, row, scrollable, space, text};
use iced::{Alignment, Color, Element, Length, Pixels, Theme, border};
use iced_highlighter::Theme as CodeTheme;
use parley_core::domain::SessionId;

use crate::app::Message;
use crate::chat::{Action, HighlightCache, MessageView};
use crate::downloads::{Subject, save_message};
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
        session: message.message.session_id,
        code_theme: style.code_theme,
        highlights: &message.highlights,
        code_blocks: Cell::new(0),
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

struct ReplyViewer<'a> {
    session: SessionId,
    code_theme: CodeTheme,
    highlights: &'a RefCell<HighlightCache>,
    /// Blocks drawn so far: their place in the message identifies them.
    code_blocks: Cell<usize>,
}

impl<'a> Viewer<'a, Message> for ReplyViewer<'a> {
    fn on_link_click(url: Uri) -> Message {
        Message::Chat(Action::OpenLink(url))
    }

    /// Images are not loaded.
    fn image(
        &self,
        settings: Settings,
        _url: &'a Uri,
        _title: &'a str,
        alt: &Text,
    ) -> Element<'a, Message> {
        container(rich_text(alt.spans(settings.style)).size(settings.text_size))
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
            rich_text(line.clone())
                .on_link_click(Self::on_link_click)
                .font(settings.style.code_block_font)
                .size(settings.code_size)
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
