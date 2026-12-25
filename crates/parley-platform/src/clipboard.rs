//! Copied files and images. Text goes through iced's clipboard.

use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use parley_core::Redacted;

/// What a paste attaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Clip {
    Files(Vec<PathBuf>),
    /// A PNG file.
    Image(Redacted<Vec<u8>>),
}

pub trait Clipboard: Send + Sync {
    /// Copied files, else a copied image, else `None`. Blocking; not for the main
    /// thread, which may have to provide the contents itself (X11).
    fn read(&self) -> Option<Clip>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn read(&self) -> Option<Clip> {
        let mut clipboard = arboard::Clipboard::new()
            .inspect_err(|error| tracing::warn!(%error, "no access to the clipboard"))
            .ok()?;
        let files = clipboard.get().file_list().unwrap_or_default();
        if !files.is_empty() {
            return Some(Clip::Files(files));
        }
        let image = match clipboard.get().image() {
            Ok(image) => image,
            Err(arboard::Error::ContentNotAvailable) => return None,
            Err(error) => {
                tracing::warn!(%error, "copied image not readable");
                return None;
            }
        };
        to_png(image.width, image.height, &image.bytes)
            .inspect_err(|error| tracing::warn!(%error, "copied image not encoded"))
            .ok()
            .map(|png| Clip::Image(Redacted::new(png)))
    }
}

/// `rgba` has 4 bytes per pixel.
fn to_png(width: usize, height: usize, rgba: &[u8]) -> io::Result<Vec<u8>> {
    let size = |size: usize| u32::try_from(size).map_err(io::Error::other);
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, size(width)?, size(height)?);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()?;
    Ok(bytes)
}

/// Holds what the test puts in.
#[derive(Debug, Default)]
pub struct FakeClipboard {
    pub clip: Mutex<Option<Clip>>,
}

impl Clipboard for FakeClipboard {
    fn read(&self) -> Option<Clip> {
        self.clip.lock().ok()?.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_becomes_png() {
        let rgba = [1, 2, 3, 255, 4, 5, 6, 0];
        let png = to_png(2, 1, &rgba).unwrap();
        let mut reader = png::Decoder::new(io::Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (2, 1));
        assert_eq!(pixels, rgba);
        assert!(to_png(2, 2, &rgba).is_err());
    }
}
