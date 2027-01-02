//! Scales images down for models and for the screen.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, ImageResult, Rgb, RgbImage, RgbaImage,
};
use tokio::task::spawn_blocking;

use super::{AttachError, WORKERS};

pub(super) const MAX_PIXELS: u64 = 40_000_000;
/// Of stored images: models see no more detail in larger ones.
pub const MAX_EDGE: u32 = 2048;
/// Some providers reject larger files.
const MAX_STORED: usize = 5_000_000;
const JPEG_QUALITY: u8 = 85;

/// Leaves an image that is small enough as it is. A GIF becomes a PNG of its
/// first frame: not every provider accepts GIF.
pub(super) fn prepare(
    bytes: Vec<u8>,
    format: ImageFormat,
) -> Result<(Vec<u8>, &'static str), AttachError> {
    let (width, height) = ImageReader::with_format(Cursor::new(&bytes), format)
        .into_dimensions()
        .map_err(|_| AttachError::BrokenImage)?;
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(AttachError::TooManyPixels);
    }
    if width.max(height) <= MAX_EDGE && bytes.len() <= MAX_STORED && format != ImageFormat::Gif {
        return Ok((bytes, format.to_mime_type()));
    }
    scale(&bytes, format)
        .and_then(|image| encode(image, format == ImageFormat::Gif))
        .map_err(|_| AttachError::BrokenImage)
}

/// At most [`MAX_EDGE`] wide and high.
fn scale(bytes: &[u8], format: ImageFormat) -> ImageResult<DynamicImage> {
    let (mut image, orientation) = decode(bytes, format)?;
    if exceeds(&image, 2 * MAX_EDGE) {
        // Needs much less memory than `resize`, which does the rest.
        image = image.thumbnail(2 * MAX_EDGE, 2 * MAX_EDGE);
    }
    if exceeds(&image, MAX_EDGE) {
        image = image.resize(MAX_EDGE, MAX_EDGE, FilterType::Triangle);
    }
    image.apply_orientation(orientation);
    Ok(image)
}

fn exceeds(image: &DynamicImage, max_edge: u32) -> bool {
    image.width().max(image.height()) > max_edge
}

/// With how to turn it upright, as the metadata of photos says.
fn decode(bytes: &[u8], format: ImageFormat) -> ImageResult<(DynamicImage, Orientation)> {
    let mut decoder = ImageReader::with_format(Cursor::new(bytes), format).into_decoder()?;
    let orientation = decoder.orientation()?;
    Ok((DynamicImage::from_decoder(decoder)?, orientation))
}

/// JPEG, or PNG to keep transparency or if `lossless`, unless that is too large.
fn encode(image: DynamicImage, lossless: bool) -> ImageResult<(Vec<u8>, &'static str)> {
    let mut bytes = Vec::new();
    let rgb = if lossless || image.color().has_alpha() {
        let rgba = image.into_rgba8();
        if lossless || rgba.pixels().any(|pixel| pixel[3] < 255) {
            rgba.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)?;
            if bytes.len() <= MAX_STORED {
                return Ok((bytes, ImageFormat::Png.to_mime_type()));
            }
            bytes.clear();
        }
        on_white(&rgba)
    } else {
        image.into_rgb8()
    };
    JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY).encode_image(&rgb)?;
    Ok((bytes, ImageFormat::Jpeg.to_mime_type()))
}

fn on_white(image: &RgbaImage) -> RgbImage {
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [red, green, blue, alpha] = image[(x, y)].0;
        let alpha = u16::from(alpha);
        let blend = |color: u8| {
            let color = (u16::from(color) * alpha + 255 * (255 - alpha)) / 255;
            u8::try_from(color).unwrap_or(u8::MAX)
        };
        Rgb([blend(red), blend(green), blend(blue)])
    })
}

/// Decodes a stored image, scaled down to at most `max_edge`; `None` if it cannot
/// be read.
pub async fn load_scaled(path: PathBuf, max_edge: u32) -> Option<RgbaImage> {
    let _worker = WORKERS.acquire().await;
    let load = move || scaled(&std::fs::read(path).ok()?, max_edge);
    spawn_blocking(load).await.ok().flatten()
}

/// [`load_scaled`] of an image that is not stored.
pub async fn decode_scaled(bytes: Arc<Vec<u8>>, max_edge: u32) -> Option<RgbaImage> {
    let _worker = WORKERS.acquire().await;
    let load = move || scaled(&bytes, max_edge);
    spawn_blocking(load).await.ok().flatten()
}

pub(super) fn scaled(bytes: &[u8], max_edge: u32) -> Option<RgbaImage> {
    let format = image::guess_format(bytes).ok()?;
    let (mut image, orientation) = decode(bytes, format).ok()?;
    if exceeds(&image, max_edge) {
        image = image.thumbnail(max_edge, max_edge);
    }
    image.apply_orientation(orientation);
    Some(image.into_rgba8())
}

#[cfg(test)]
mod tests {
    use image::{GenericImageView, Rgba};

    use super::*;

    fn encoded(image: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Vec::new();
        let image: DynamicImage = image.into();
        image
            .write_to(&mut Cursor::new(&mut bytes), format)
            .unwrap();
        bytes
    }

    fn dimensions(bytes: &[u8]) -> (u32, u32) {
        image::load_from_memory(bytes).unwrap().dimensions()
    }

    /// Cannot be compressed.
    fn noise(width: u32, height: u32, alpha: u8) -> RgbaImage {
        let mut state = 1_u32;
        RgbaImage::from_fn(width, height, |_, _| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let [red, green, blue, _] = state.to_le_bytes();
            Rgba([red, green, blue, alpha])
        })
    }

    #[test]
    fn small_images_stay_as_they_are() {
        for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP] {
            let bytes = encoded(RgbImage::new(MAX_EDGE, 2), format);
            let (stored, media_type) = prepare(bytes.clone(), format).unwrap();
            assert_eq!(stored, bytes);
            assert_eq!(media_type, format.to_mime_type());
        }
    }

    #[test]
    fn large_images_are_scaled_down() {
        let photo = encoded(RgbImage::new(4032, 3024), ImageFormat::Jpeg);
        let (stored, media_type) = prepare(photo, ImageFormat::Jpeg).unwrap();
        assert_eq!(
            (dimensions(&stored), media_type),
            ((2048, 1536), "image/jpeg")
        );

        for (alpha, expected) in [(255, "image/jpeg"), (100, "image/png")] {
            let image = RgbaImage::from_pixel(10, 4096, Rgba([1, 2, 3, alpha]));
            let (stored, media_type) =
                prepare(encoded(image, ImageFormat::Png), ImageFormat::Png).unwrap();
            assert_eq!((dimensions(&stored), media_type), ((5, 2048), expected));
        }
    }

    #[test]
    fn large_files_shrink_without_scaling() {
        for alpha in [255, 254] {
            let large = encoded(noise(1300, 1300, alpha), ImageFormat::Png);
            assert!(large.len() > MAX_STORED);
            let (stored, media_type) = prepare(large, ImageFormat::Png).unwrap();
            assert!(stored.len() <= MAX_STORED);
            assert_eq!(
                (dimensions(&stored), media_type),
                ((1300, 1300), "image/jpeg")
            );
        }
    }

    #[test]
    fn gif_becomes_its_first_frame() {
        use image::codecs::gif::GifEncoder;
        let mut gif = Vec::new();
        let frames = [[9, 0, 0, 255], [0, 9, 0, 255]]
            .map(|color| image::Frame::new(RgbaImage::from_pixel(3, 2, Rgba(color))));
        GifEncoder::new(&mut gif).encode_frames(frames).unwrap();
        let (stored, media_type) = prepare(gif, ImageFormat::Gif).unwrap();
        assert_eq!(media_type, "image/png");
        let image = image::load_from_memory(&stored).unwrap();
        assert_eq!(image.dimensions(), (3, 2));
        assert_eq!(image.get_pixel(0, 0), Rgba([9, 0, 0, 255]));
    }

    /// Only the header is read, so the pixels need not exist.
    #[test]
    fn too_many_pixels() {
        let mut png = encoded(RgbImage::new(1, 1), ImageFormat::Png);
        let resize = |png: &mut Vec<u8>, width: u32, height: u32| {
            png[16..20].copy_from_slice(&width.to_be_bytes());
            png[20..24].copy_from_slice(&height.to_be_bytes());
            let mut crc = u32::MAX;
            for byte in &png[12..29] {
                crc ^= u32::from(*byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xedb8_8320 * (crc & 1));
                }
            }
            png[29..33].copy_from_slice(&(!crc).to_be_bytes());
        };
        resize(&mut png, 8000, 5001);
        let error = prepare(png.clone(), ImageFormat::Png).unwrap_err();
        assert!(matches!(error, AttachError::TooManyPixels));
        // Allowed, but the rest of the file does not fit.
        resize(&mut png, 8000, 5000);
        let error = prepare(png, ImageFormat::Png).unwrap_err();
        assert!(matches!(error, AttachError::BrokenImage));
        let error = prepare(b"\x89PNG\r\n\x1a\n".to_vec(), ImageFormat::Png).unwrap_err();
        assert!(matches!(error, AttachError::BrokenImage));
    }

    #[test]
    fn transparent_pixels_turn_white() {
        let image = RgbaImage::from_fn(3, 1, |x, _| match x {
            0 => Rgba([10, 20, 30, 255]),
            1 => Rgba([0, 0, 0, 0]),
            _ => Rgba([0, 0, 0, 128]),
        });
        let pixels: Vec<_> = on_white(&image).pixels().map(|pixel| pixel.0).collect();
        assert_eq!(pixels, [[10, 20, 30], [255; 3], [127; 3]]);
    }

    #[tokio::test]
    async fn thumbnails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        std::fs::write(&path, encoded(RgbImage::new(400, 100), ImageFormat::Png)).unwrap();
        let small = load_scaled(path.clone(), 200).await.unwrap();
        assert_eq!(small.dimensions(), (200, 50));
        assert_eq!(load_scaled(path.clone(), 1000).await.unwrap().width(), 400);
        std::fs::write(&path, "text").unwrap();
        assert!(load_scaled(path, 200).await.is_none());
        assert!(load_scaled(dir.path().join("missing"), 200).await.is_none());
    }
}
