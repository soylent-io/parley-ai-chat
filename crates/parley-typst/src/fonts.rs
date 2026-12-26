//! Embedded fonts and those of the system.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use typst::foundations::Bytes;
use typst::text::{Font, FontBook, FontInfo};
use typst::utils::LazyHash;
use typst_kit::fonts::{self, FontPath, FontStore};

/// Fonts for one document. Their files are read when first used and dropped with
/// this.
pub struct Fonts(FontStore);

/// Where the system's fonts are and what they cover, without their contents.
static SYSTEM: OnceLock<Vec<(FontPath, FontInfo)>> = OnceLock::new();

impl Fonts {
    /// Text, math and code fonts that come with the app.
    pub fn embedded() -> Self {
        let mut store = FontStore::new();
        store.extend(fonts::embedded());
        Self(store)
    }

    /// Also those of the system. The first call searches for them, which takes a
    /// moment.
    pub fn with_system() -> Self {
        let mut all = Self::embedded();
        let system = SYSTEM.get_or_init(|| {
            let fonts = fonts::system();
            fonts.filter(|(_, info)| is_usable(&info.family)).collect()
        });
        for (FontPath { path, index }, info) in system {
            let path = FontPath {
                path: path.clone(),
                index: *index,
            };
            all.0.push((path, info.clone()));
        }
        all
    }

    /// Adds the fonts of a font file.
    #[must_use]
    pub fn with_file(mut self, file: Vec<u8>) -> Self {
        let fonts = Font::iter(Bytes::new(file)).map(|font| {
            let info = font.info().clone();
            (font, info)
        });
        self.0.extend(fonts);
        self
    }

    /// The characters no font has.
    pub fn uncovered(&self, characters: &BTreeSet<char>) -> BTreeSet<char> {
        let book = self.0.book();
        let visible = characters.iter().filter(|c| !is_invisible(**c));
        let mut left: BTreeSet<char> = visible.copied().collect();
        for info in (0..).map_while(|index| book.info(index)) {
            if left.is_empty() {
                break;
            }
            for c in info.coverage.iter().filter_map(char::from_u32) {
                left.remove(&c);
            }
        }
        left
    }

    pub(crate) fn book(&self) -> &LazyHash<FontBook> {
        self.0.book()
    }

    pub(crate) fn font(&self, index: usize) -> Option<Font> {
        self.0.font(index)
    }
}

/// Not for the inside of macOS only. One of those has a "?" for every character.
fn is_usable(family: &str) -> bool {
    !family.starts_with('.') && family != "LastResort"
}

/// Needs no glyph: spaces, joiners, direction marks and variation selectors.
fn is_invisible(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c,
            '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}'
            | '\u{E0000}'..='\u{E0FFF}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_fonts_are_not_used() {
        assert!(is_usable("Hiragino Sans"));
        assert!(!is_usable(".LastResort") && !is_usable("LastResort"));
    }

    #[test]
    fn characters_without_a_font() {
        let fonts = Fonts::embedded();
        let characters = "aé\u{200D}\u{FE0F} \n∑中😀".chars().collect();
        let uncovered = fonts.uncovered(&characters);
        assert_eq!(uncovered.into_iter().collect::<String>(), "中😀");
        assert!(SYSTEM.get().is_none(), "tests do not search the system");
    }
}
