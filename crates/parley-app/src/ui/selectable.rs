//! Text that can be selected with the mouse and copied, across widgets.
//!
//! iced has this only within one text. A [`Text`] draws its own selected part;
//! the [`area`] around the texts decides what that is. It reaches them with an
//! [`Operation`], in the order they are read.

use std::any::Any;
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use iced::Widget as _;
use iced::advanced::graphics::text::Paragraph;
use iced::advanced::graphics::text::cosmic_text::{Affinity, BufferLine, Cursor};
use iced::advanced::mouse::{self, click};
use iced::advanced::svg::{self, Renderer as _};
use iced::advanced::text::{
    self, Difference, LineHeight, Paragraph as _, Renderer as _, Shaping, Span, Wrapping,
};
use iced::advanced::widget::{Id, Meta, Operation, Tree, tree};
use iced::advanced::{Layout, Renderer as _, Shell, Widget, layout, overlay, renderer};
use iced::widget::markdown::Uri;
use parley_core::domain::MessageId;
use parley_core::math::JOINER;
use unicode_segmentation::UnicodeSegmentation;

use super::fonts;

use iced::{
    Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, Vector,
    alignment, keyboard, window,
};

/// Of the selection's background.
const ALPHA: f32 = 0.35;
/// Height of a horizontal scroll bar.
const SCROLL_BAR: f32 = 10.0;
/// The mouse may move this far during a click.
const CLICK_DISTANCE: f32 = 3.0;
/// While text is selected beyond the edge of the view, it scrolls by this many times
/// the distance to the edge each second,
const SCROLL_RATE: f32 = 12.0;
/// but at least and at most by this much.
const SCROLL_SPEED: RangeInclusive<f32> = 120.0..=3000.0;
/// Smaller steps wait for the next frame: the app may take them for none.
const LEAST_STEP: f32 = 2.0;
/// A late frame does not scroll further than this time allows.
const LONGEST_FRAME: Duration = Duration::from_millis(100);
/// Blocks further apart than this, in lines, are copied with a blank line between.
const BLANK_LINE: f32 = 0.6;

/// Decides what separates a text from the next one when both are copied.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    Block,
    Heading,
    /// The bullet or number of a list item.
    Marker,
    /// Of the table with this number in the message.
    Cell {
        message: MessageId,
        table: usize,
    },
}

/// A block of text.
pub struct Text<'a, Message> {
    spans: Box<dyn AsRef<[Span<'a, Uri>]> + 'a>,
    size: Pixels,
    line_height: LineHeight,
    font: Option<Font>,
    wrapping: Wrapping,
    color: Option<fn(&Theme) -> Color>,
    role: Role,
    copied: Option<&'a str>,
    on_link: Option<fn(Uri) -> Message>,
}

impl<'a, Message> Text<'a, Message> {
    pub fn new(spans: impl AsRef<[Span<'a, Uri>]> + 'a, size: impl Into<Pixels>) -> Self {
        Self {
            spans: Box::new(spans),
            size: size.into(),
            line_height: LineHeight::default(),
            font: None,
            wrapping: Wrapping::default(),
            color: None,
            role: Role::Block,
            copied: None,
            on_link: None,
        }
    }

    /// Without formatting. Breaks words that are too long for a line.
    pub fn plain(content: impl text::IntoFragment<'a>, size: impl Into<Pixels>) -> Self {
        let mut content = content.into_fragment();
        // It would be shown as two line breaks.
        if content.contains("\r\n") {
            content = content.replace("\r\n", "\n").into();
        }
        Self {
            wrapping: Wrapping::WordOrGlyph,
            ..Self::new([Span::new(content)], size)
        }
    }

    pub fn line_height(self, line_height: impl Into<LineHeight>) -> Self {
        Self {
            line_height: line_height.into(),
            ..self
        }
    }

    pub fn font(self, font: Font) -> Self {
        Self {
            font: Some(font),
            ..self
        }
    }

    pub fn wrapping(self, wrapping: Wrapping) -> Self {
        Self { wrapping, ..self }
    }

    pub fn color(self, color: fn(&Theme) -> Color) -> Self {
        Self {
            color: Some(color),
            ..self
        }
    }

    pub fn on_link(self, on_link: fn(Uri) -> Message) -> Self {
        Self {
            on_link: Some(on_link),
            ..self
        }
    }

    pub fn role(self, role: Role) -> Self {
        Self { role, ..self }
    }

    /// What is copied if all of it is selected.
    pub fn copied_as(self, copied: &'a str) -> Self {
        Self {
            copied: Some(copied),
            ..self
        }
    }

    fn spans(&self) -> &[Span<'a, Uri>] {
        (*self.spans).as_ref()
    }
}

#[derive(Default)]
struct TextState {
    /// Stays while the text only grows.
    id: u64,
    spans: Vec<Span<'static, Uri>>,
    paragraph: Paragraph,
    role: Role,
    /// The link under the mouse, by its span.
    hovered: Option<usize>,
    pressed: Option<usize>,
    selected: Option<(Cursor, Cursor)>,
    /// What is copied if all of it is selected, if not the text.
    copied: Option<String>,
    /// It is a [`Picture`] and not a text.
    picture: Option<PictureState>,
}

#[derive(Default)]
struct PictureState {
    /// What is copied.
    text: String,
    size: Size,
    line_height: f32,
}

/// Whether this is the state of a text with a selection.
pub fn is_selected(state: &dyn Any) -> bool {
    let state = state.downcast_ref::<TextState>();
    state.is_some_and(|state| state.selected.is_some())
}

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl TextState {
    fn text(&self) -> String {
        match &self.picture {
            Some(picture) => picture.text.clone(),
            None => joined(&self.spans),
        }
    }

    fn line_height(&self) -> f32 {
        let of_text = || self.paragraph.buffer().metrics().line_height;
        self.picture
            .as_ref()
            .map_or_else(of_text, |p| p.line_height)
    }

    /// The end of the last line.
    fn end(&self) -> Cursor {
        if self.picture.is_some() {
            return PICTURE_END;
        }
        let lines = &self.paragraph.buffer().lines;
        let index = lines.last().map_or(0, |line| line.text().len());
        Cursor::new(lines.len().saturating_sub(1), index)
    }

    /// The place nearest to a point relative to the text.
    fn hit(&self, point: Point) -> Cursor {
        if let Some(picture) = &self.picture {
            let is_after = point.x > picture.size.width / 2.0;
            return if is_after {
                PICTURE_END
            } else {
                Cursor::default()
            };
        }
        let size = self.paragraph.min_bounds();
        let y = point.y.clamp(0.0, (size.height - 1.0).max(0.0));
        let hit = self.paragraph.buffer().hit(point.x.max(0.0), y);
        hit.unwrap_or_default()
    }

    /// The word or line at a place.
    fn around(&self, at: Cursor, unit: Unit) -> (Cursor, Cursor) {
        if self.picture.is_some() {
            return match unit {
                Unit::Character => (at, at),
                Unit::Word | Unit::Line => (Cursor::default(), PICTURE_END),
            };
        }
        let lines = &self.paragraph.buffer().lines;
        let Some(line) = lines.get(at.line).map(BufferLine::text) else {
            return (at, at);
        };
        let range = match unit {
            Unit::Character => return (at, at),
            Unit::Word => word(line, at),
            Unit::Line => 0..line.len(),
        };
        (
            Cursor::new_with_affinity(at.line, range.start, Affinity::After),
            Cursor::new(at.line, range.end),
        )
    }

    fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selected?;
        if let Some(picture) = &self.picture {
            return Some(picture.text.clone());
        }
        let place = |at: Cursor| (at.line, at.index);
        if let Some(copied) = &self.copied
            && place(start) == (0, 0)
            && place(end) == place(self.end())
        {
            return Some(copied.clone());
        }
        let lines = self.paragraph.buffer().lines.iter().enumerate();
        let lines = lines.filter_map(|(index, line)| {
            if !(start.line..=end.line).contains(&index) {
                return None;
            }
            let text = line.text();
            let from = if index == start.line { start.index } else { 0 };
            let to = if index == end.line {
                end.index
            } else {
                text.len()
            };
            text.get(from..to.min(text.len()))
        });
        let text = lines.collect::<Vec<_>>().join("\n");
        // Only there for the Markdown parser.
        Some(text.replace(JOINER, ""))
    }
}

/// A picture has two places: before and after it.
const PICTURE_END: Cursor = Cursor::new(0, 1);

fn joined(spans: &[Span<'_, Uri>]) -> String {
    spans.iter().map(|span| &*span.text).collect()
}

/// The word, blanks or punctuation mark that was clicked.
fn word(line: &str, at: Cursor) -> std::ops::Range<usize> {
    let mut words = line
        .split_word_bound_indices()
        .map(|(start, word)| start..start + word.len());
    let last = line.len();
    let clicked = match at.affinity {
        Affinity::Before => words.find(|word| at.index <= word.end),
        Affinity::After => words.find(|word| at.index < word.end || word.end == last),
    };
    clicked.unwrap_or(0..0)
}

impl<Message> Meta for Text<'_, Message> {}

impl<Message> Widget<Message, Theme, Renderer> for Text<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<TextState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(TextState {
            id: next_id(),
            ..TextState::default()
        })
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fit, Length::Fit)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) {
        let state = tree.state.downcast_mut::<TextState>();
        state.role = self.role;
        if state.copied.as_deref() != self.copied {
            state.copied = self.copied.map(str::to_owned);
        }
        tree.size = layout::sized(limits, Length::Fit, Length::Fit, |limits| {
            fn described<C>(
                content: C,
                (bounds, size, line_height): (Size, Pixels, LineHeight),
                font: Font,
                wrapping: Wrapping,
                hint_factor: Option<f32>,
            ) -> text::Text<C> {
                text::Text {
                    content,
                    bounds,
                    size,
                    line_height,
                    font,
                    align_x: text::Alignment::Default,
                    align_y: alignment::Vertical::Top,
                    shaping: Shaping::Advanced,
                    wrapping,
                    ellipsis: text::Ellipsis::None,
                    hint_factor,
                }
            }
            let font = self.font.unwrap_or(fonts::CHAT);
            let sizes = (limits.bounds(), self.size, self.line_height);
            let hint_factor = renderer.hint_factor();
            let spans = self.spans();
            let has_changed = state.spans != spans;
            if has_changed {
                // Text that only grows, as while streaming, keeps its selection.
                if !joined(spans).starts_with(&state.text()) {
                    state.selected = None;
                    state.id = next_id();
                }
                state.spans = spans.iter().cloned().map(Span::to_static).collect();
            }
            let difference = if has_changed {
                Difference::Shape
            } else {
                let text = described((), sizes, font, self.wrapping, hint_factor);
                state.paragraph.compare(text)
            };
            match difference {
                Difference::None => {}
                Difference::Bounds => state.paragraph.resize(sizes.0),
                Difference::Shape => {
                    let text = described(spans, sizes, font, self.wrapping, hint_factor);
                    state.paragraph = Paragraph::with_spans(text);
                }
            }
            state.paragraph.min_bounds()
        });
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        defaults: &renderer::Style,
        layout: Layout,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let state = tree.state.downcast_ref::<TextState>();
        let text_color = self.color.map_or(defaults.text_color, |color| color(theme));
        let origin = bounds.position() - Point::ORIGIN;
        let mut fill = |bounds: Rectangle, border, background: iced::Background| {
            let quad = renderer::Quad {
                bounds: bounds + origin,
                border,
                ..renderer::Quad::default()
            };
            renderer.fill_quad(quad, background);
        };
        for (index, span) in self.spans().iter().enumerate() {
            let is_underlined = span.underline || state.hovered == Some(index);
            if span.highlight.is_none() && !is_underlined && !span.strikethrough {
                continue;
            }
            let size = span.size.unwrap_or(self.size).0;
            let color = span.color.unwrap_or(text_color);
            let lines = state.paragraph.span_bounds(index);
            let last = lines.len().saturating_sub(1);
            for (line, bounds) in lines.into_iter().enumerate() {
                if let Some(highlight) = span.highlight {
                    // iced leaves room for the padding at the ends of the span.
                    let padding = iced::Padding {
                        left: if line == 0 { span.padding.left } else { 0.0 },
                        right: if line == last {
                            span.padding.right
                        } else {
                            0.0
                        },
                        ..span.padding
                    };
                    fill(
                        bounds.expand(padding),
                        highlight.border,
                        highlight.background,
                    );
                }
                if !is_underlined && !span.strikethrough {
                    continue;
                }
                let baseline = baseline(&state.paragraph, bounds);
                let mut line = |up: f32| {
                    let position = Point::new(bounds.x, baseline - up);
                    let line = Rectangle::new(position, Size::new(bounds.width, 1.0));
                    fill(line, iced::Border::default(), color.into());
                };
                if is_underlined {
                    line(size * -0.08);
                }
                if span.strikethrough {
                    line(size * 0.3);
                }
            }
        }
        if let Some((start, end)) = state.selected {
            let color = theme.seed().primary.scale_alpha(ALPHA);
            for run in state.paragraph.buffer().layout_runs() {
                for (x, width) in run.highlight(start, end) {
                    let position = Point::new(x, run.line_top);
                    let line = Rectangle::new(position, Size::new(width, run.line_height));
                    fill(line, iced::Border::default(), color.into());
                }
            }
        }
        renderer.fill_paragraph(&state.paragraph, bounds.position(), text_color, *viewport);
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        _viewport: &Rectangle,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<TextState>();
        operation.text(None, layout.bounds(), &mut state.text());
        operation.custom(None, layout.bounds(), state);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let Some(on_link) = self.on_link else {
            return;
        };
        let state = tree.state.downcast_mut::<TextState>();
        let hovered = cursor.position_in(layout.bounds()).and_then(|position| {
            let span = state.paragraph.hit_span(position)?;
            self.spans().get(span)?.link.is_some().then_some(span)
        });
        if state.hovered != hovered {
            state.hovered = hovered;
            shell.request_redraw();
        }
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.pressed = hovered;
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let pressed = state.pressed.take();
                // Selecting a link's text does not open it.
                if pressed.is_some()
                    && pressed == hovered
                    && state.selected.is_none()
                    && let Some(link) = pressed.and_then(|span| self.spans()[span].link.clone())
                {
                    shell.publish(on_link(link));
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<TextState>();
        if !cursor.is_over(layout.bounds()) {
            mouse::Interaction::None
        } else if state.hovered.is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::Text
        }
    }
}

/// A picture among texts, selected as a whole and copied as text.
pub struct Picture<'a> {
    /// Only its place is there without it.
    svg: Option<svg::Handle>,
    size: Size,
    text: &'a str,
    line_height: f32,
}

impl<'a> Picture<'a> {
    /// `size` is that of the SVG, in logical pixels; `line_height` that of the texts
    /// around it.
    #[allow(clippy::cast_precision_loss)]
    pub fn new(
        svg: Option<svg::Handle>,
        size: (u32, u32),
        text: &'a str,
        line_height: f32,
    ) -> Self {
        Self {
            svg,
            size: Size::new(size.0 as f32, size.1 as f32),
            text,
            line_height,
        }
    }
}

impl Meta for Picture<'_> {}

impl<Message> Widget<Message, Theme, Renderer> for Picture<'_> {
    fn tag(&self) -> tree::Tag {
        // Not that of a text, so neither gets the state of the other.
        tree::Tag::of::<PictureState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(TextState {
            id: next_id(),
            ..TextState::default()
        })
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.size.width.into(), self.size.height.into())
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &Renderer, _limits: &layout::Limits) {
        let state = tree.state.downcast_mut::<TextState>();
        state.role = Role::Block;
        let picture = state.picture.get_or_insert_default();
        if picture.text != self.text {
            self.text.clone_into(&mut picture.text);
            state.selected = None;
            state.id = next_id();
        }
        picture.size = self.size;
        picture.line_height = self.line_height;
        tree.size = self.size;
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _defaults: &renderer::Style,
        layout: Layout,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        if tree.state.downcast_ref::<TextState>().selected.is_some() {
            let quad = renderer::Quad {
                bounds,
                ..renderer::Quad::default()
            };
            renderer.fill_quad(quad, theme.seed().primary.scale_alpha(ALPHA));
        }
        let Some(svg) = &self.svg else {
            return;
        };
        let scale = renderer.scale().map_or(1.0, renderer::Scale::total);
        let snapped = Point::new(snap(bounds.x, scale), snap(bounds.y, scale));
        let picture = svg::Svg::new(svg.clone());
        renderer.draw_svg(picture, Rectangle::new(snapped, self.size), *viewport);
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        _viewport: &Rectangle,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<TextState>();
        operation.text(None, layout.bounds(), &mut state.text());
        operation.custom(None, layout.bounds(), state);
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }
}

/// To the pixels of the screen. iced takes the nearest pixel of the picture for each of
/// them: a bit more keeps its choice clear when it is scrolled by half of one.
fn snap(position: f32, scale: f32) -> f32 {
    ((position * scale).round() + 0.1) / scale
}

/// Lets the user select the [`Text`]s in `content`; Cmd-C or Ctrl-C sends
/// `on_copy`. Another `key` means other content, another `reset` ends the selection.
/// Selecting beyond the edge of the scrollable around it sends `on_scroll` with how far
/// to scroll it; its content has this `padding` around the area.
pub fn area<'a, Message: 'a, Key: PartialEq + Copy + 'static>(
    key: Key,
    reset: u64,
    content: impl Widget<Message, Theme, Renderer> + 'a,
    on_copy: fn(String) -> Message,
    padding: f32,
    on_scroll: fn(f32) -> Message,
) -> Element<'a, Message> {
    Area {
        key,
        reset,
        on_copy,
        padding,
        on_scroll,
        content: content.boxed(),
    }
    .boxed()
}

struct Area<'a, Message, Key> {
    key: Key,
    reset: u64,
    content: Element<'a, Message>,
    on_copy: fn(String) -> Message,
    padding: f32,
    on_scroll: fn(f32) -> Message,
}

/// What a click selects and a drag extends by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Character,
    Word,
    Line,
}

/// The number of a text and a place in it.
type Place = (usize, Cursor);

/// What was selected by the click that started the selection.
#[derive(Clone, Copy)]
struct Anchor {
    /// The text's id: its number changes when texts are added.
    text: u64,
    start: Cursor,
    end: Cursor,
}

/// What is at a point.
struct Found {
    text: u64,
    places: (Place, Place),
    /// The anchor's places, if its text is still there.
    anchor: Option<(Place, Place)>,
}

struct AreaState<Key> {
    key: Key,
    reset: u64,
    anchor: Option<Anchor>,
    unit: Unit,
    /// Where the button was pressed that is still held.
    pressed: Option<Point>,
    /// The mouse has moved since, by more than a click does.
    has_moved: bool,
    /// Where the mouse is in the view, also while the view scrolls.
    pointer: Vector,
    /// When the view last scrolled, or started to.
    last_frame: Option<Instant>,
    last_click: Option<mouse::Click>,
    shift: bool,
}

impl<Key> AreaState<Key> {
    fn new(key: Key, reset: u64) -> Self {
        Self {
            key,
            reset,
            anchor: None,
            unit: Unit::Character,
            pressed: None,
            has_moved: false,
            pointer: Vector::ZERO,
            last_frame: None,
            last_click: None,
            shift: false,
        }
    }
}

/// Calls a function with the [`Text`]s and where they are seen.
struct Visit<'a> {
    text: &'a mut (dyn FnMut(Rectangle, usize, &mut TextState) + Send),
    /// How far the scrollables around are scrolled.
    scrolled: Vector,
    /// Of the scrollable that is entered next.
    entering: Vector,
    /// The number of the innermost container, which is a table's cell for its texts.
    container: usize,
    containers: usize,
    entering_container: Option<usize>,
    /// Horizontal ones, roughly.
    scroll_bars: Vec<Rectangle>,
}

impl Operation for Visit<'_> {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        let outside = (self.scrolled, self.container);
        self.container = self.entering_container.take().unwrap_or(self.container);
        self.scrolled += std::mem::take(&mut self.entering);
        operate(self);
        (self.scrolled, self.container) = outside;
    }

    fn container(&mut self, _id: Option<&Id>, _bounds: Rectangle, _viewport: &Rectangle) {
        self.containers += 1;
        self.entering_container = Some(self.containers);
    }

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        content: Size,
        translation: Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.entering = translation;
        if content.width > bounds.width {
            let bounds = bounds - self.scrolled;
            self.scroll_bars.push(Rectangle {
                y: bounds.y + bounds.height - SCROLL_BAR,
                height: SCROLL_BAR,
                ..bounds
            });
        }
    }

    fn custom(&mut self, _id: Option<&Id>, bounds: Rectangle, state: &mut dyn Any) {
        if let Some(state) = state.downcast_mut() {
            (self.text)(bounds - self.scrolled, self.container, state);
        }
    }
}

/// A selected text.
#[derive(Clone)]
struct Piece {
    bounds: Rectangle,
    /// Texts of one cell have the same.
    container: usize,
    line_height: f32,
    role: Role,
    text: String,
}

/// The texts as they are copied.
fn join(pieces: &[Piece]) -> String {
    let same_table = |a: &Piece, b: &Piece| a.role == b.role && matches!(a.role, Role::Cell { .. });
    let mut joined = String::new();
    let mut last: Option<&Piece> = None;
    for block in pieces.chunk_by(same_table) {
        let first = &block[0];
        if let Some(last) = last {
            let gap = first.bounds.y - (last.bounds.y + last.bounds.height);
            let line_height = first.line_height.min(last.line_height);
            joined.push_str(match last.role {
                // Else its item is empty.
                Role::Marker if first.role != Role::Marker => " ",
                Role::Heading => "\n\n",
                _ if gap > BLANK_LINE * line_height => "\n\n",
                _ => "\n",
            });
        }
        if matches!(first.role, Role::Cell { .. }) {
            joined.push_str(&table(block));
        } else {
            joined.push_str(&first.text);
        }
        last = block.last();
    }
    joined
}

/// Tabs between the columns, also for empty cells, which iced draws without a
/// text. Columns are found by where the texts are.
fn table(texts: &[Piece]) -> String {
    let same_cell = |a: &Piece, b: &Piece| a.container == b.container;
    let cells = texts.chunk_by(same_cell).map(|texts| {
        let bounds = texts.iter().map(|text| text.bounds);
        let contents = texts.iter().map(|text| text.text.trim());
        Piece {
            bounds: bounds.reduce(|a, b| a.union(&b)).unwrap_or_default(),
            text: contents.collect::<Vec<_>>().join(" "),
            ..texts[0].clone()
        }
    });
    let cells: Vec<_> = cells.collect();
    let span = |cell: &Piece| (cell.bounds.x, cell.bounds.x + cell.bounds.width);
    let mut spans: Vec<_> = cells.iter().map(span).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut columns: Vec<(f32, f32)> = Vec::new();
    for (start, end) in spans {
        match columns.last_mut() {
            Some(last) if start < last.1 => last.1 = last.1.max(end),
            _ => columns.push((start, end)),
        }
    }
    let same_row = |a: &Piece, b: &Piece| b.bounds.y < a.bounds.y + a.bounds.height;
    let rows = cells.chunk_by(same_row).map(|row| {
        let columns = columns.iter().map(|&(start, end)| {
            let inside = |cell: &&Piece| (start..=end).contains(&cell.bounds.center_x());
            let texts = row.iter().filter(inside).map(|cell| cell.text.as_str());
            texts.collect::<Vec<_>>().join(" ")
        });
        columns.collect::<Vec<_>>().join("\t")
    });
    rows.collect::<Vec<_>>().join("\n")
}

/// How far `value` is outside of the range.
fn distance(value: f32, range: RangeInclusive<f32>) -> f32 {
    (range.start() - value).max(value - range.end()).max(0.0)
}

/// How fast to scroll, in pixels a second, while the mouse is at `y` and text is selected.
fn scroll_speed(y: f32, viewport: &Rectangle, content: RangeInclusive<f32>) -> f32 {
    let (top, bottom) = (viewport.y, viewport.y + viewport.height);
    let speed = |away: f32| (away * SCROLL_RATE).clamp(*SCROLL_SPEED.start(), *SCROLL_SPEED.end());
    // Offsets are rounded.
    if y < top && top > content.start() + 1.0 {
        -speed(top - y)
    } else if y > bottom && bottom < content.end() - 1.0 {
        speed(y - bottom)
    } else {
        0.0
    }
}

/// How far to scroll now, if that is enough for a step.
fn scroll_step(speed: f32, passed: Duration) -> Option<f32> {
    let step = speed * passed.min(LONGEST_FRAME).as_secs_f32();
    (step.abs() >= LEAST_STEP).then_some(step)
}

impl<Message, Key: 'static> Area<'_, Message, Key> {
    fn visit(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        renderer: &Renderer,
        mut text: impl FnMut(Rectangle, usize, &mut TextState) + Send,
    ) -> Vec<Rectangle> {
        let mut visit = Visit {
            text: &mut text,
            scrolled: Vector::ZERO,
            entering: Vector::ZERO,
            container: 0,
            containers: 0,
            entering_container: None,
            scroll_bars: Vec::new(),
        };
        let viewport = layout.bounds();
        let tree = &mut tree.children[0];
        self.content
            .operate(tree, layout, &viewport, renderer, &mut visit);
        visit.scroll_bars
    }

    /// Of a wide code block or table.
    fn is_on_scroll_bar(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        renderer: &Renderer,
        cursor: mouse::Cursor,
    ) -> bool {
        let bars = self.visit(tree, layout, renderer, |_, _, _| {});
        bars.into_iter().any(|bar| cursor.is_over(bar))
    }

    /// What a click at this point selects: in the text on the same height, else
    /// in the nearest one.
    fn at(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        renderer: &Renderer,
        point: Point,
        unit: Unit,
        anchor: Option<Anchor>,
    ) -> Option<Found> {
        let mut nearest = None;
        let mut anchored = None;
        let mut index = 0;
        self.visit(tree, layout, renderer, |bounds, _, state| {
            if let Some(anchor) = anchor.filter(|anchor| anchor.text == state.id) {
                anchored = Some(((index, anchor.start), (index, anchor.end)));
            }
            let away = (
                distance(point.y, bounds.y..=bounds.y + bounds.height),
                distance(point.x, bounds.x..=bounds.x + bounds.width),
            );
            if nearest.is_none_or(|(least, _)| away < least) {
                let point = Point::ORIGIN + (point - bounds.position());
                let (start, end) = state.around(state.hit(point), unit);
                nearest = Some((away, (state.id, ((index, start), (index, end)))));
            }
            index += 1;
        });
        nearest.map(|(_, (text, places))| Found {
            text,
            places,
            anchor: anchored,
        })
    }

    /// Selects from the start of one to the end of the other.
    fn select(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        renderer: &Renderer,
        one: (Place, Place),
        other: (Place, Place),
    ) {
        let (start, end) = (one.0.min(other.0), one.1.max(other.1));
        let mut index = 0;
        self.visit(tree, layout, renderer, |_, _, state| {
            state.selected = (start.0..=end.0).contains(&index).then(|| {
                let from = if index == start.0 {
                    start.1
                } else {
                    Cursor::default()
                };
                let to = if index == end.0 { end.1 } else { state.end() };
                (from, to)
            });
            // Not a blank line between others, which is copied.
            if index == start.0 || index == end.0 {
                let is_empty =
                    |(from, to): &(Cursor, Cursor)| (from.line, from.index) == (to.line, to.index);
                state.selected = state.selected.filter(|selected| !is_empty(selected));
            }
            index += 1;
        });
    }

    fn clear(&mut self, tree: &mut Tree, layout: Layout, renderer: &Renderer) {
        self.visit(tree, layout, renderer, |_, _, state| state.selected = None);
    }

    fn selected_text(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        renderer: &Renderer,
    ) -> Option<String> {
        let mut pieces = Vec::new();
        self.visit(tree, layout, renderer, |bounds, container, state| {
            if let Some(text) = state.selected_text() {
                pieces.push(Piece {
                    bounds,
                    container,
                    line_height: state.line_height(),
                    role: state.role,
                    text,
                });
            }
        });
        (!pieces.is_empty()).then(|| join(&pieces))
    }

    /// Selects up to the mouse, which was dragged there.
    fn extend(&mut self, tree: &mut Tree, layout: Layout, renderer: &Renderer, point: Point) {
        let state = tree.state.downcast_ref::<AreaState<Key>>();
        let (unit, anchor) = (state.unit, state.anchor);
        let found = self.at(tree, layout, renderer, point, unit, anchor);
        if let Some(found) = found
            && let Some(anchor) = found.anchor
        {
            self.select(tree, layout, renderer, anchor, found.places);
        }
    }

    /// Goes on selecting while the mouse is held beyond the edge.
    fn scroll(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        renderer: &Renderer,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
        now: Instant,
    ) {
        let state = tree.state.downcast_mut::<AreaState<Key>>();
        if !state.has_moved || state.anchor.is_none() {
            return;
        }
        let point = viewport.position() + state.pointer;
        let bounds = layout.bounds();
        let content = bounds.y - self.padding..=bounds.y + bounds.height + self.padding;
        let speed = scroll_speed(point.y, viewport, content);
        let last_frame = state.last_frame.take();
        if speed != 0.0 {
            state.last_frame = Some(now);
            shell.request_redraw();
        }
        // The first frame only starts the clock.
        let Some(last_frame) = last_frame else {
            return;
        };
        // Also after the last step.
        self.extend(tree, layout, renderer, point);
        if speed == 0.0 {
            return;
        }
        let passed = now.saturating_duration_since(last_frame);
        if let Some(step) = scroll_step(speed, passed) {
            shell.publish((self.on_scroll)(step));
        } else {
            let state = tree.state.downcast_mut::<AreaState<Key>>();
            state.last_frame = Some(last_frame);
        }
    }

    /// The left button was pressed.
    fn press(&mut self, tree: &mut Tree, layout: Layout, renderer: &Renderer, point: Point) {
        let state = tree.state.downcast_mut::<AreaState<Key>>();
        let click = mouse::Click::new(point, mouse::Button::Left, state.last_click);
        let extended = state.anchor.filter(|_| state.shift);
        if extended.is_none() {
            state.unit = match click.kind() {
                click::Kind::Single => Unit::Character,
                click::Kind::Double => Unit::Word,
                click::Kind::Triple => Unit::Line,
            };
        }
        state.last_click = Some(click);
        state.pressed = Some(point);
        state.has_moved = false;
        let unit = state.unit;
        let Some(found) = self.at(tree, layout, renderer, point, unit, extended) else {
            return;
        };
        if found.anchor.is_none() {
            let (start, end) = found.places;
            tree.state.downcast_mut::<AreaState<Key>>().anchor = Some(Anchor {
                text: found.text,
                start: start.1,
                end: end.1,
            });
        }
        let anchor = found.anchor.unwrap_or(found.places);
        self.select(tree, layout, renderer, anchor, found.places);
    }
}

impl<Message, Key> Meta for Area<'_, Message, Key> {}

impl<Message, Key: PartialEq + Copy + 'static> Widget<Message, Theme, Renderer>
    for Area<'_, Message, Key>
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<AreaState<Key>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(AreaState::new(self.key, self.reset))
    }

    fn diff(&mut self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<AreaState<Key>>();
        if state.key != self.key {
            *state = AreaState::new(self.key, self.reset);
            tree.children.clear();
        }
        tree.diff_children(std::slice::from_mut(&mut self.content));
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<AreaState<Key>>();
        if state.reset != self.reset {
            state.reset = self.reset;
            state.anchor = None;
            self.clear(tree, layout, renderer);
        }
        self.content.update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            shell,
            viewport,
        );
        let state = tree.state.downcast_mut::<AreaState<Key>>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let point = cursor.position_over(*viewport);
                let is_on_own_bar = matches!(cursor, mouse::Cursor::Obstructed(_))
                    && cursor.observe().is_over(*viewport);
                match point.filter(|_| !shell.is_event_captured()) {
                    Some(point) => self.press(tree, layout, renderer, point),
                    // A button or a text field, which may take the focus: Cmd-C is
                    // for that field then. Not a scroll bar of the area or in it.
                    None if !is_on_own_bar
                        && !self.is_on_scroll_bar(tree, layout, renderer, cursor) =>
                    {
                        let state = tree.state.downcast_mut::<AreaState<Key>>();
                        state.anchor = None;
                        self.clear(tree, layout, renderer);
                    }
                    None => {}
                }
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                // Also outside of the area.
                let (Some(point), Some(pressed), Some(_)) =
                    (cursor.observe().position(), state.pressed, state.anchor)
                else {
                    return;
                };
                state.pointer = point - viewport.position();
                state.has_moved |= pressed.distance(point) > CLICK_DISTANCE;
                if !state.has_moved {
                    return;
                }
                self.extend(tree, layout, renderer, point);
                shell.request_redraw();
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                self.scroll(tree, layout, renderer, shell, viewport, *now);
            }
            // The release may not be seen once another window has the focus.
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Window(window::Event::Unfocused) => {
                state.pressed = None;
                state.has_moved = false;
                state.last_frame = None;
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.shift = modifiers.shift();
            }
            // For a field outside of the area, which has the focus.
            Event::Keyboard(keyboard::Event::KeyPressed { .. }) if shell.is_event_captured() => {
                state.anchor = None;
                self.clear(tree, layout, renderer);
                shell.request_redraw();
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            }) if *modifiers == keyboard::Modifiers::COMMAND
                && key.to_latin(*physical_key) == Some('c') =>
            {
                if let Some(text) = self.selected_text(tree, layout, renderer) {
                    shell.publish((self.on_copy)(text));
                    shell.capture_event();
                }
            }
            // Typed into a field that has the focus now.
            Event::Keyboard(keyboard::Event::KeyPressed {
                text: Some(_),
                modifiers,
                ..
            }) if !modifiers.command() => {
                state.anchor = None;
                self.clear(tree, layout, renderer);
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<AreaState<Key>>().has_moved {
            return mouse::Interaction::Text;
        }
        self.content
            .mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    // The rest is the content's.

    fn size(&self) -> Size<Length> {
        self.content.size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) {
        self.content.layout(&mut tree.children[0], renderer, limits);
        tree.size = tree.children[0].size;
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        viewport: &Rectangle,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .operate(&mut tree.children[0], layout, viewport, renderer, operation);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
        window: Size,
    ) -> Vec<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
            window,
        )
    }
}

/// Of the line of text that has these bounds of a span.
fn baseline(paragraph: &Paragraph, bounds: Rectangle) -> f32 {
    let middle = bounds.center_y();
    let mut lines = paragraph.buffer().layout_runs();
    let line = lines.find(|line| middle < line.line_top + line.line_height);
    line.map_or(bounds.y + bounds.height, |line| line.line_y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_at_a_place() {
        use Affinity::{After, Before};
        for (line, index, affinity, expected) in [
            ("let größe = 1;", 6, After, "größe"),
            ("let größe = 1;", 4, After, "größe"),
            // The right half of the last letter.
            ("one two", 3, Before, "one"),
            ("one two", 3, After, " "),
            ("a  b", 1, After, "  "),
            ("x += 1", 2, After, "+"),
            ("I don't know", 6, After, "don't"),
            ("我们喜欢", 3, After, "们"),
            ("some words", 10, After, "words"),
            ("words", 0, Before, "words"),
            ("", 0, After, ""),
        ] {
            let at = Cursor::new_with_affinity(0, index, affinity);
            assert_eq!(&line[word(line, at)], expected, "{line} {index}");
        }
    }

    #[test]
    fn empty_cells_keep_their_column() {
        let message = MessageId::generate();
        let cell = |x: f32, row: f32, text: &str| Piece {
            bounds: Rectangle::new(Point::new(x, row * 30.0), Size::new(20.0, 18.0)),
            // Each in its own cell.
            container: 0,
            line_height: 18.0,
            role: Role::Cell { message, table: 1 },
            text: text.into(),
        };
        let mut pieces = vec![
            cell(0.0, 0.0, "h1"),
            cell(50.0, 0.0, "h2"),
            cell(100.0, 0.0, "h3"),
            cell(0.0, 1.0, "a"),
            cell(105.0, 1.0, "c"),
            cell(50.0, 2.0, "b"),
        ];
        for (index, piece) in pieces.iter_mut().enumerate() {
            piece.container = index;
        }
        let expected = "h1\th2\th3\na\t\tc\n\tb\t";
        assert_eq!(join(&pieces), expected);
        pieces.push(Piece {
            role: Role::Cell { message, table: 2 },
            ..cell(20.0, 4.0, "other")
        });
        assert_eq!(join(&pieces), format!("{expected}\n\nother"));
    }

    #[test]
    fn empty_items_keep_their_line() {
        let piece = |row: f32, role, text: &str| Piece {
            bounds: Rectangle::new(Point::new(0.0, row * 20.0), Size::new(20.0, 18.0)),
            container: 0,
            line_height: 18.0,
            role,
            text: text.into(),
        };
        let pieces = [
            piece(0.0, Role::Marker, "1."),
            piece(1.0, Role::Marker, "2."),
            piece(1.0, Role::Block, "two"),
        ];
        assert_eq!(join(&pieces), "1.\n2. two");
    }

    #[test]
    fn scrolls_only_beyond_the_edge_and_up_to_the_end() {
        let view = Rectangle::new(Point::new(0.0, 100.0), Size::new(10.0, 200.0));
        let speed = |y| scroll_speed(y, &view, 0.0..=1000.0);
        let is_still = |speed: f32| speed.abs() < f32::EPSILON;
        assert!(is_still(speed(100.0)) && is_still(speed(300.0)));
        assert!(speed(99.0) <= -*SCROLL_SPEED.start() && speed(50.0) < speed(99.0));
        assert!(speed(301.0) >= *SCROLL_SPEED.start() && speed(350.0) > speed(301.0));
        assert!(is_still(scroll_speed(50.0, &view, 100.0..=1000.0)));
        assert!(is_still(scroll_speed(350.0, &view, 0.0..=300.0)));
    }

    #[test]
    fn slow_steps_add_up_and_late_ones_are_limited() {
        let slowest = *SCROLL_SPEED.start();
        assert_eq!(scroll_step(-slowest, Duration::from_millis(8)), None);
        assert!(scroll_step(-slowest, Duration::from_millis(17)).unwrap() <= -LEAST_STEP);
        let (late, longest) = (Duration::from_secs(5), LONGEST_FRAME);
        assert_eq!(scroll_step(slowest, late), scroll_step(slowest, longest));
    }

    #[test]
    fn distance_is_zero_inside() {
        for (value, expected) in [(1.0, 1.0), (2.0, 0.0), (2.5, 0.0), (5.0, 2.0)] {
            assert!((distance(value, 2.0..=3.0) - expected).abs() < f32::EPSILON);
        }
    }
}
