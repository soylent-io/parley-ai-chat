//! Replies as Markdown, in colours that follow the app theme.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, LazyLock};

use iced::Widget;
use iced::advanced::text::{Highlighter, Span};
use iced::theme::palette::Seed;
use iced::widget::markdown::{self, Bullet, HeadingLevel, Settings, Text, Uri, Viewer};
use iced::widget::{button, checkbox, column, container, row, scrollable, space, stack, text};
use iced::{Alignment, Code, Color, Element, Length, Pixels, Theme, border};
use parley_core::domain::{MessageId, SessionId};
use parley_core::math::formula_index;

use super::{LINE_HEIGHT, formula};
use crate::app::Message;
use crate::chat::{Action, CodeTheme, Formula, Formulas, HighlightCache, MessageView};
use crate::downloads::{Subject, save_message};
use crate::ui::fonts;
use crate::ui::selectable::{self, Role};
use crate::ui::style::{STYLE, link_color, thin_bar};

/// Relative to the text around it.
pub const CODE_SIZE: f32 = 0.92;

/// How replies look in a theme.
pub struct ReplyStyle {
    settings: Settings,
    /// Of links and inline code.
    text_theme: &'static Theme,
    code_theme: CodeTheme,
}

impl ReplyStyle {
    pub fn new(theme: &Theme) -> Self {
        let is_dark = theme.palette().is_dark;
        Self {
            settings: settings(),
            text_theme: if is_dark { &DARK_TEXT } else { &LIGHT_TEXT },
            code_theme: if is_dark {
                CodeTheme::Dark
            } else {
                CodeTheme::Light
            },
        }
    }
}

pub fn view<'a>(
    message: &'a MessageView,
    style: &ReplyStyle,
    formulas: &'a Formulas,
) -> Element<'a, Message> {
    let viewer = ReplyViewer {
        message: message.message.id,
        session: message.message.session_id,
        text_theme: style.text_theme,
        code_theme: style.code_theme,
        highlights: &message.highlights,
        formulas: &message.formulas,
        pictures: formulas,
        code_blocks: Cell::new(0),
        tables: Cell::new(0),
        role: Role::Block,
    };
    let items = message.content.items();
    let content = markdown::view_with(items, style.settings, &viewer);
    let open = message.open_formula.as_deref();
    let open = open.filter(|source| !source.is_empty());
    column![content, open.map(formula::source)]
        .spacing(style.settings.spacing)
        .boxed()
}

fn settings() -> Settings {
    let size = |factor| Pixels(STYLE.chat_text_size * factor);
    Settings {
        h1_size: size(1.6),
        h2_size: size(1.4),
        h3_size: size(1.2),
        h4_size: size(1.1),
        code_block_size: size(CODE_SIZE),
        inline_code_size: size(CODE_SIZE),
        spacing: size(1.0),
        font: fonts::CHAT,
        ..Settings::with_text_size(STYLE.chat_text_size)
    }
}

static DARK_TEXT: LazyLock<Theme> = LazyLock::new(|| text_theme("Dark text", &Theme::Dark));
static LIGHT_TEXT: LazyLock<Theme> = LazyLock::new(|| text_theme("Light text", &Theme::Light));

/// iced draws links in the primary colour.
fn text_theme(name: &'static str, theme: &Theme) -> Theme {
    let primary = link_color(theme);
    let seed = theme.seed();
    Theme::custom(name, Seed { primary, ..seed })
}

fn marker<'a>(marker: impl text::IntoFragment<'a>, size: Pixels) -> selectable::Text<'a, Message> {
    selectable::Text::plain(marker, size)
        .line_height(LINE_HEIGHT)
        .role(Role::Marker)
}

struct ReplyViewer<'a> {
    message: MessageId,
    session: SessionId,
    text_theme: &'static Theme,
    code_theme: CodeTheme,
    highlights: &'a RefCell<HighlightCache>,
    /// The displayed ones of this message.
    formulas: &'a [Formula],
    pictures: &'a Formulas,
    /// Blocks drawn so far: their place in the message identifies them.
    code_blocks: Cell<usize>,
    tables: Cell<usize>,
    /// Of the texts.
    role: Role,
}

impl<'a> ReplyViewer<'a> {
    fn spans(&self, text: &Text, settings: Settings) -> Arc<[Span<'static, Uri>]> {
        text.spans(settings, self.text_theme, self.highlighter())
    }

    fn rich(
        &self,
        text: &Text,
        size: Pixels,
        settings: &Settings,
    ) -> selectable::Text<'a, Message> {
        selectable::Text::new(self.spans(text, *settings), size)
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
            .boxed()
    }
}

impl<'a> Viewer<'a, Message> for ReplyViewer<'a> {
    fn theme(&self) -> &Theme {
        self.text_theme
    }

    /// Not used: [`HighlightCache`] colours the code.
    fn highlighter(&self) -> &dyn Highlighter<Code, Theme> {
        &Code::highlight
    }

    fn on_link_click(url: Uri) -> Message {
        Message::Chat(Action::OpenLink(url))
    }

    fn heading(
        &self,
        settings: Settings,
        level: &'a HeadingLevel,
        text: &'a Text,
    ) -> impl Widget<Message> + 'a {
        let size = match level {
            HeadingLevel::H1 => settings.h1_size,
            HeadingLevel::H2 => settings.h2_size,
            HeadingLevel::H3 => settings.h3_size,
            HeadingLevel::H4 => settings.h4_size,
            HeadingLevel::H5 => settings.h5_size,
            HeadingLevel::H6 => settings.h6_size,
        };
        let settings = Settings {
            inline_code_size: size * CODE_SIZE,
            ..settings
        };
        self.rich(text, size, &settings).role(Role::Heading)
    }

    fn paragraph(&self, settings: Settings, text: &Text) -> impl Widget<Message> + 'a {
        self.rich(text, settings.text_size, &settings)
            .line_height(LINE_HEIGHT)
    }

    // The lists look as iced's, with bullets and numbers that can be selected.

    fn unordered_list(
        &self,
        settings: Settings,
        bullets: &'a [Bullet],
    ) -> impl Widget<Message> + 'a {
        let line_height = settings.text_size * LINE_HEIGHT;
        let bullets = bullets.iter().map(|bullet| {
            let marker: Element<'_, _> = match bullet {
                Bullet::Point { .. } => marker("•", settings.text_size).boxed(),
                Bullet::Task { done, .. } => {
                    let copied = if *done { "[x]" } else { "[ ]" };
                    let copied = marker(copied, settings.text_size)
                        .wrapping(text::Wrapping::None)
                        .color(|_| Color::TRANSPARENT);
                    let shown = checkbox(*done).size(settings.text_size);
                    // The first one decides the size.
                    stack![container(shown).center_y(line_height), copied].boxed()
                }
            };
            self.list_item(marker, bullet, &settings)
        });
        column(bullets)
            .spacing(settings.spacing * 0.75)
            .padding([0.0, settings.spacing.0])
    }

    fn ordered_list(
        &self,
        settings: Settings,
        start: u64,
        bullets: &'a [Bullet],
    ) -> impl Widget<Message> + 'a {
        let last = start.saturating_add(bullets.len().saturating_sub(1) as u64);
        // Two digits are about as wide as the text is high.
        let digits = u16::try_from(last.to_string().len()).unwrap_or(u16::MAX);
        let width = settings.text_size.0 * (f32::from(digits.div_ceil(2)) + 1.0);
        let bullets = (start..).zip(bullets).map(|(number, bullet)| {
            let number =
                container(marker(format!("{number}."), settings.text_size)).align_right(width);
            self.list_item(number.boxed(), bullet, &settings)
        });
        column(bullets).spacing(settings.spacing * 0.75)
    }

    fn table(
        &self,
        settings: Settings,
        columns: &'a [markdown::Column],
        rows: &'a [markdown::Row],
    ) -> impl Widget<Message> + 'a {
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
        markdown::table(&cells, settings, columns, rows).boxed()
    }

    /// A formula. Images are not loaded.
    fn image(
        &self,
        settings: Settings,
        url: &'a Uri,
        _title: &'a str,
        alt: &Text,
    ) -> impl Widget<Message> + 'a {
        if let Some(index) = formula_index(url)
            && let Some(formula) = self.formulas.get(index)
        {
            return formula::view(self.message, index, formula, self.pictures);
        }
        let alt = selectable::Text::new(self.spans(alt, settings), settings.text_size)
            .line_height(LINE_HEIGHT);
        if matches!(self.role, Role::Cell { .. }) {
            // A container of its own would look like another cell when copied.
            return alt.role(self.role).boxed();
        }
        container(alt)
            .padding(settings.spacing.0)
            .style(|theme: &Theme| {
                let weak = theme.palette().background.weak;
                container::background(weak.color)
                    .color(weak.text)
                    .border(border::rounded(4))
            })
            .boxed()
    }

    fn code_block(
        &self,
        settings: Settings,
        language: Option<&'a str>,
        code: &'a str,
        _lines: &'a [Text],
    ) -> impl Widget<Message> + 'a {
        let index = self.code_blocks.replace(self.code_blocks.get() + 1);
        let fence = language;
        let language = language.unwrap_or_default();
        let mut highlights = self.highlights.borrow_mut();
        let lines = highlights.lines(index, self.code_theme, language, code);
        let lines = lines.iter().map(|line| {
            selectable::Text::new(line.clone(), settings.code_block_size)
                .font(settings.code_block_font)
                .boxed()
        });
        let bar = scrollable::Scrollbar::new().width(6).scroller_width(6);
        let code_lines = scrollable(container(column(lines)).padding(settings.code_block_size))
            .direction(scrollable::Direction::Horizontal(bar))
            .style(thin_bar)
            .width(Length::Fill);
        let (background, color) = (self.code_theme.background(), self.code_theme.text());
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
        .padding(iced::Padding::ZERO.left(settings.code_block_size.0));
        let is_dark = self.code_theme == CodeTheme::Dark;
        container(column![header, code_lines])
            .width(Length::Fill)
            .style(move |theme: &Theme| {
                let border = border::rounded(6)
                    .color(theme.palette().background.strong.color)
                    .width(if is_dark { 0.0 } else { 1.0 });
                container::background(background)
                    .color(color)
                    .border(border)
            })
            .boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::style::MIN_CONTRAST;

    #[test]
    fn code_theme_follows_the_app_theme() {
        assert_eq!(ReplyStyle::new(&Theme::Dark).code_theme, CodeTheme::Dark);
        assert_eq!(ReplyStyle::new(&Theme::Light).code_theme, CodeTheme::Light);
    }

    #[test]
    fn colors_are_readable_in_both_themes() {
        for theme in [&*LIGHT_TEXT, &*DARK_TEXT] {
            let code = markdown::Catalog::code(theme);
            let iced::Background::Color(background) = code.highlight.background else {
                panic!("not a color");
            };
            assert!(code.color.relative_contrast(background) >= MIN_CONTRAST);
            let link = markdown::Catalog::link_color(theme);
            let background = theme.seed().background;
            assert!(link.relative_contrast(background) >= MIN_CONTRAST);
        }
    }
}
