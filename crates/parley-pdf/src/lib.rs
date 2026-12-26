//! Chats as PDF files, typeset with Typst.
//!
//! What messages say never becomes Typst code: the template is fixed and reads
//! the content as JSON. Formulas are the exception, see [`parley_typst::math`].

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use parley_core::domain::Attachment;
use parley_core::export::{Block, Inline, PdfDocument};
use parley_core::format;
pub use parley_typst::fonts::Fonts;
use parley_typst::math;
use parley_typst::world::FixedWorld;
use serde_json::Value;
use typst::foundations::{Bytes, Datetime, Smart};
use typst::visualize::{ExchangeFormat, RasterImage};
use typst_pdf::PdfOptions;

/// A finished PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pdf {
    pub bytes: Vec<u8>,
    /// Some characters are in no font.
    pub has_missing_characters: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// So many messages are prepared.
    Messages {
        done: usize,
        total: usize,
    },
    Typesetting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfError {
    Cancelled,
    Failed,
}

impl fmt::Display for PdfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "The export was cancelled.",
            Self::Failed => "The PDF could not be typeset.",
        })
    }
}

impl std::error::Error for PdfError {}

/// Typesets the document. Takes up to seconds, and only stops for `cancelled`
/// before the last phase.
///
/// `read` gets the contents of an image; those without are shown as files.
pub fn render(
    document: PdfDocument,
    read: impl Fn(&Attachment) -> Option<Vec<u8>> + Send,
    fonts: Fonts,
    cancelled: &AtomicBool,
    progress: impl FnMut(Progress) + Send,
) -> Result<Pdf, PdfError> {
    let job = move || {
        let mut prepared = prepare(document, read, fonts, cancelled, progress)?;
        // It may panic; only the first try has formulas.
        let first = catch_unwind(AssertUnwindSafe(|| prepared.typeset()));
        let mut result = first.unwrap_or(Err(PdfError::Failed));
        let is_cancelled = || cancelled.load(Ordering::Relaxed);
        if result.is_err() && !is_cancelled() {
            // Formulas are deeper in the document than when they were tried.
            prepared.show_formulas_as_source();
            result = prepared.typeset();
        }
        if is_cancelled() {
            return Err(PdfError::Cancelled);
        }
        result
    };
    parley_typst::run(job).unwrap_or(Err(PdfError::Failed))
}

const DATA: &str = "/data.json";

/// Of each [`Inline::Math`].
fn remove_typst(data: &mut Value) {
    match data {
        Value::Array(values) => values.iter_mut().for_each(remove_typst),
        Value::Object(fields) => {
            if let Some(typst) = fields.get_mut("typst") {
                *typst = Value::Null;
            }
            fields.values_mut().for_each(remove_typst);
        }
        _ => {}
    }
}

/// What is ready to be typeset.
struct Prepared {
    world: FixedWorld,
    data: Value,
    timestamp: Option<Datetime>,
    has_missing_characters: bool,
}

fn prepare(
    mut document: PdfDocument,
    read: impl Fn(&Attachment) -> Option<Vec<u8>>,
    fonts: Fonts,
    cancelled: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Result<Prepared, PdfError> {
    let fonts = Arc::new(fonts);
    let mut images = Vec::new();
    for image in &document.images {
        if cancelled.load(Ordering::Relaxed) {
            return Err(PdfError::Cancelled);
        }
        images.push(read(image).map(Bytes::new).filter(is_image));
    }
    let mut converter = Converter {
        fonts: &fonts,
        images: &images,
        attachments: &document.images,
        formulas: HashMap::new(),
        cancelled,
    };
    let total = document.entries.len();
    for (index, entry) in document.entries.iter_mut().enumerate() {
        progress(Progress::Messages { done: index, total });
        converter.blocks(&mut entry.blocks)?;
    }
    converter.check_cancelled()?;
    progress(Progress::Typesetting);

    let data = serde_json::to_value(&document).map_err(|_| PdfError::Failed)?;
    let json = data.to_string();
    let characters: BTreeSet<char> = json.chars().collect();
    let has_missing_characters = !fonts.uncovered(&characters).is_empty();
    let timestamp = datetime(document.timestamp);
    let mut world = FixedWorld::new(fonts, "/export.typ", include_str!("../assets/export.typ"))
        .with_file(DATA, Bytes::from_string(json));
    for (index, image) in images.into_iter().enumerate() {
        if let Some(image) = image {
            world = world.with_file(&format!("/att/{index}"), image);
        }
    }
    Ok(Prepared {
        world,
        data,
        timestamp,
        has_missing_characters,
    })
}

impl Prepared {
    fn show_formulas_as_source(&mut self) {
        remove_typst(&mut self.data);
        let json = Bytes::from_string(self.data.to_string());
        self.world.set_file(DATA, json);
    }

    fn typeset(&self) -> Result<Pdf, PdfError> {
        let compiled = typst::compile::<typst_layout::PagedDocument>(&self.world);
        // Their texts may quote the chat.
        tracing::debug!(warnings = compiled.warnings.len(), "PDF typeset");
        let document = compiled.output.map_err(|errors| {
            tracing::error!(errors = errors.len(), "the PDF template failed");
            PdfError::Failed
        })?;
        let options = PdfOptions {
            // Writing the tags can panic, e.g. for a link in a link.
            tagged: false,
            creator: Smart::Custom(Some("Parley".into())),
            timestamp: self.timestamp.map(typst_pdf::Timestamp::new_utc),
            ..PdfOptions::default()
        };
        let bytes = typst_pdf::pdf(&document, &options).map_err(|errors| {
            tracing::error!(errors = errors.len(), "writing the PDF failed");
            PdfError::Failed
        })?;
        Ok(Pdf {
            bytes,
            has_missing_characters: self.has_missing_characters,
        })
    }
}

/// Fills in what the model leaves open: formulas, and images that cannot be
/// shown.
struct Converter<'a> {
    fonts: &'a Arc<Fonts>,
    images: &'a [Option<Bytes>],
    attachments: &'a [Attachment],
    /// By source and kind; checking one takes milliseconds.
    formulas: HashMap<(String, bool), Option<String>>,
    cancelled: &'a AtomicBool,
}

impl Converter<'_> {
    fn check_cancelled(&self) -> Result<(), PdfError> {
        if self.cancelled.load(Ordering::Relaxed) {
            Err(PdfError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn blocks(&mut self, blocks: &mut [Block]) -> Result<(), PdfError> {
        self.check_cancelled()?;
        for block in blocks {
            match block {
                Block::Paragraph { content } | Block::Heading { content, .. } => {
                    self.inlines(content)?;
                }
                Block::Quote { blocks } => self.blocks(blocks)?,
                Block::List { items, .. } => {
                    for item in items {
                        self.blocks(item)?;
                    }
                }
                Block::Table { header, rows, .. } => {
                    for cell in header.iter_mut().chain(rows.iter_mut().flatten()) {
                        self.inlines(cell)?;
                    }
                }
                Block::Image { index, name } if self.images[*index].is_none() => {
                    *block = Block::File {
                        name: std::mem::take(name),
                        size: format::size(self.attachments[*index].byte_size),
                    };
                }
                Block::Plain { .. }
                | Block::Code { .. }
                | Block::Rule
                | Block::Image { .. }
                | Block::File { .. } => {}
            }
        }
        Ok(())
    }

    fn inlines(&mut self, content: &mut [Inline]) -> Result<(), PdfError> {
        for inline in content {
            match inline {
                Inline::Strong { content }
                | Inline::Emphasis { content }
                | Inline::Strikethrough { content }
                | Inline::Link { content, .. } => self.inlines(content)?,
                Inline::Math {
                    display,
                    latex,
                    typst,
                } => {
                    self.check_cancelled()?;
                    *typst = self.formula(latex, *display);
                }
                Inline::Text { .. } | Inline::Code { .. } | Inline::Break => {}
            }
        }
        Ok(())
    }

    /// Compiled on its own: a bad one must not fail the document.
    fn formula(&mut self, latex: &str, display: bool) -> Option<String> {
        let key = (latex.to_owned(), display);
        let checked = self.formulas.entry(key).or_insert_with(|| {
            let formula = math::check(latex).and_then(|formula| {
                math::compile(&formula, display, self.fonts)?;
                Ok(formula.as_str().to_owned())
            });
            formula
                .inspect_err(|error| tracing::debug!(%error, "a formula is shown as source"))
                .ok()
        });
        checked.clone()
    }
}

/// Typst can show it.
fn is_image(bytes: &Bytes) -> bool {
    ExchangeFormat::detect(bytes)
        .is_some_and(|format| RasterImage::plain(bytes.clone(), format).is_ok())
}

fn datetime(seconds: i64) -> Option<Datetime> {
    let at = Timestamp::from_second(seconds)
        .ok()?
        .to_zoned_datetime(TimeZone::UTC);
    let part = |value: i8| u8::try_from(value).ok();
    Datetime::from_ymd_hms(
        at.year().into(),
        part(at.month())?,
        part(at.day())?,
        part(at.hour())?,
        part(at.minute())?,
        part(at.second())?,
    )
}

#[cfg(test)]
mod tests;
