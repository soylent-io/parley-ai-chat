//! A small image in a long list.

use iced::advanced::image::{Handle, Image, Renderer as _};
use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::renderer::Style;
use iced::advanced::widget::Tree;
use iced::advanced::{Widget, mouse};
use iced::{Element, Length, Rectangle, Renderer, Size, Theme};

/// Fits an image into the space there is, without enlarging it.
///
/// iced's own widget converts all pixels at each layout if the image is out of
/// view, that is, for every word of a streamed reply.
pub struct Thumbnail<'a>(&'a Handle);

impl<'a> Thumbnail<'a> {
    pub fn new(handle: &'a Handle) -> Self {
        Self(handle)
    }

    /// Only decoded images have a known size.
    fn size(&self, space: Size) -> Size {
        let &Handle::Rgba { width, height, .. } = self.0 else {
            return Size::ZERO;
        };
        #[allow(clippy::cast_precision_loss)]
        let (width, height) = (width as f32, height as f32);
        let scale = (space.width / width).min(space.height / height).min(1.0);
        Size::new(width * scale, height * scale)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Thumbnail<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &Renderer, limits: &Limits) -> Node {
        Node::new(Self::size(self, limits.max()))
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if let Some(visible) = bounds.intersection(viewport) {
            renderer.draw_image(Image::new(self.0.clone()), bounds, visible);
        }
    }
}

impl<'a, Message> From<Thumbnail<'a>> for Element<'a, Message> {
    fn from(thumbnail: Thumbnail<'a>) -> Self {
        Self::new(thumbnail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_not_enlarged() {
        let space = Size::new(160.0, 160.0);
        for (width, height, expected) in [
            (320, 80, Size::new(160.0, 40.0)),
            (80, 320, Size::new(40.0, 160.0)),
            (10, 20, Size::new(10.0, 20.0)),
        ] {
            let handle = Handle::from_rgba(width, height, vec![]);
            assert_eq!(Thumbnail::new(&handle).size(space), expected);
        }
    }
}
