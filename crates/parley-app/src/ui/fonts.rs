//! The bundled fonts and the ones chosen in Settings.
//!
//! Controls always use the bundled interface font, iced's default sans-serif.
//! [`CHAT`] and iced's monospace font are generic too: which fonts they are can
//! change while the app runs. Characters a font lacks come from the system's fonts.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::OnceLock;

use iced::Font;
use iced::advanced::graphics::text::cosmic_text::fontdb::{
    Database, FaceInfo, Stretch, Style, Weight,
};
use iced::advanced::graphics::text::font_system;
use iced::font::Family;
use iced::widget::Text;
use iced::widget::text::Shaping;
use parley_core::settings::FontSettings;

use super::icons;

/// The chat list, the messages and the message field. Nothing else uses serif.
pub const CHAT: Font = Font {
    family: Family::Serif,
    ..Font::DEFAULT
};

/// Text in the chat font. The user may choose one without Latin letters, and iced
/// looks for those in other fonts only with advanced shaping.
pub fn chat(text: Text<'_>) -> Text<'_> {
    text.font(CHAT).shaping(Shaping::Advanced)
}

const INTERFACE: &str = "Inter";
/// The variant without ligatures: code looks as it is typed.
const CODE: &str = "JetBrains Mono NL";

/// iced's own font for symbols and ours.
const ICONS: [&str; 2] = ["Iced-Icons", icons::FAMILY];

const BUNDLED: [&[u8]; 9] = [
    include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../assets/fonts/Inter-Italic.ttf"),
    include_bytes!("../../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../../assets/fonts/Inter-BoldItalic.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMonoNL-Regular.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMonoNL-Italic.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMonoNL-Bold.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMonoNL-BoldItalic.ttf"),
    include_bytes!("../../assets/fonts/ParleyIcons.ttf"),
];

/// A font collection (tag, version, count) with nothing in it.
const NO_FONTS: &[u8] = b"ttcf\0\x01\0\0\0\0\0\0";

/// Uses these fonts from now on, also for text already shown.
pub fn apply(settings: &FontSettings) {
    let Ok(mut fonts) = font_system().write() else {
        return;
    };
    for font in BUNDLED {
        // Only the first time.
        fonts.load_font(Cow::Borrowed(font));
    }
    let database = fonts.raw().db_mut();
    let chat = installed(database, settings.chat.as_deref(), false).unwrap_or(INTERFACE);
    let code = installed(database, settings.code.as_deref(), true).unwrap_or(CODE);
    // The first one asked for characters that a font lacks. macOS has it as one file
    // for all weights, listed only as regular: bold ones would be drawn in Menlo.
    #[cfg(target_os = "macos")]
    add_missing_styles(database, ".SF NS");
    for family in [chat, code] {
        add_missing_styles(database, family);
    }
    database.set_sans_serif_family(INTERFACE);
    database.set_serif_family(chat);
    database.set_monospace_family(code);
    // iced lays out all text again after loading a font.
    fonts.load_font(Cow::Owned(NO_FONTS.to_vec()));
}

/// The font may have been removed since it was chosen.
fn installed<'a>(fonts: &Database, name: Option<&'a str>, only_code: bool) -> Option<&'a str> {
    let mut faces = fonts.faces();
    name.filter(|&name| faces.any(|face| offered(face, only_code) == Some(name)))
}

/// The name of a face's family if it can be chosen.
fn offered(face: &FaceInfo, only_code: bool) -> Option<&str> {
    // The first name is the English one. A dot hides system fonts.
    let name = face.families.first().map(|(name, _)| name.as_str())?;
    let is_offered = is_regular(face)
        && (face.monospaced || !only_code)
        && !name.starts_with('.')
        && !ICONS.contains(&name);
    is_offered.then_some(name)
}

fn has_name(face: &FaceInfo, name: &str) -> bool {
    face.families.iter().any(|(family, _)| family == name)
}

fn is_regular(face: &FaceInfo) -> bool {
    (face.weight, face.style, face.stretch) == (Weight::NORMAL, Style::Normal, Stretch::Normal)
}

/// Lists the regular face as bold and italic too if the family has no such faces:
/// text in these styles would be drawn in another font.
fn add_missing_styles(fonts: &mut Database, name: &str) {
    let family = fonts.faces().filter(|face| has_name(face, name));
    let family: Vec<_> = family.cloned().collect();
    let Some(regular) = family.iter().find(|face| is_regular(face)) else {
        return;
    };
    for weight in [Weight::NORMAL, Weight::BOLD] {
        for style in [Style::Normal, Style::Italic] {
            let find = |weight, style| {
                family.iter().find(|face| {
                    (face.weight, face.style, face.stretch) == (weight, style, Stretch::Normal)
                })
            };
            if find(weight, style).is_none() {
                let nearest = find(weight, Style::Normal).or(find(Weight::NORMAL, style));
                fonts.push_face_info(FaceInfo {
                    weight,
                    style,
                    ..nearest.unwrap_or(regular).clone()
                });
            }
        }
    }
}

/// An entry of a font list; `None` is the bundled font.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub name: Option<String>,
    bundled: &'static str,
}

impl Choice {
    pub fn chat(name: Option<String>) -> Self {
        Self {
            name,
            bundled: INTERFACE,
        }
    }

    pub fn code(name: Option<String>) -> Self {
        Self {
            name,
            bundled: CODE,
        }
    }
}

impl fmt::Display for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.name {
            Some(name) => f.write_str(name),
            None => write!(f, "{} (default)", self.bundled),
        }
    }
}

/// The fonts to choose from, by name. Read once: listing them takes a while.
pub struct Choices {
    pub chat: Vec<Choice>,
    /// Only fonts with characters of one width.
    pub code: Vec<Choice>,
}

pub fn choices() -> &'static Choices {
    static CHOICES: OnceLock<Choices> = OnceLock::new();
    CHOICES.get_or_init(|| {
        let mut fonts = font_system().write();
        match &mut fonts {
            Ok(fonts) => list(fonts.raw().db()),
            Err(_) => list(&Database::new()),
        }
    })
}

/// The entry in use: the default one if the font is no longer installed.
pub fn chosen(choices: &[Choice], name: Option<&str>) -> Option<Choice> {
    let named = choices.iter().find(|choice| choice.name.as_deref() == name);
    named.or(choices.first()).cloned()
}

fn list(fonts: &Database) -> Choices {
    let names = |only_code, bundled| {
        let names = fonts.faces().filter_map(|face| offered(face, only_code));
        let names: BTreeSet<_> = names.filter(|&name| name != bundled).collect();
        names.into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    let with_default = |names: Vec<String>, choice: fn(Option<String>) -> Choice| {
        let names = names.into_iter().map(Some);
        std::iter::once(None).chain(names).map(choice).collect()
    };
    Choices {
        chat: with_default(names(false, INTERFACE), Choice::chat),
        code: with_default(names(true, CODE), Choice::code),
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::graphics::text::cosmic_text::fontdb::{Family as DbFamily, Query};

    use super::*;

    fn bundled() -> Database {
        let mut fonts = Database::new();
        for font in BUNDLED {
            fonts.load_font_data(font.to_vec());
        }
        fonts
    }

    #[test]
    fn every_style_is_bundled() {
        let fonts = bundled();
        for name in [INTERFACE, CODE] {
            for weight in [Weight::NORMAL, Weight::BOLD] {
                for style in [Style::Normal, Style::Italic] {
                    let query = Query {
                        families: &[DbFamily::Name(name)],
                        weight,
                        style,
                        ..Query::default()
                    };
                    let face = fonts.face(fonts.query(&query).expect(name)).unwrap();
                    assert_eq!((face.weight, face.style), (weight, style), "{name}");
                }
            }
        }
    }

    #[test]
    fn missing_styles_use_the_regular_face() {
        let mut fonts = Database::new();
        fonts.load_font_data(BUNDLED[0].to_vec());
        for _ in 0..2 {
            add_missing_styles(&mut fonts, INTERFACE);
            let styles: Vec<_> = fonts.faces().map(|f| (f.weight.0, f.style)).collect();
            assert_eq!(styles.len(), 4, "{styles:?}");
            for style in [Style::Normal, Style::Italic] {
                assert!(styles.contains(&(400, style)) && styles.contains(&(700, style)));
            }
        }
    }

    /// iced would draw such a font's text in another one.
    #[test]
    fn fonts_without_a_regular_face_are_not_offered() {
        let mut fonts = Database::new();
        fonts.load_font_data(BUNDLED[6].to_vec());
        assert_eq!(list(&fonts).chat.len(), 1);
        assert_eq!(installed(&fonts, Some(CODE), true), None);
    }

    #[test]
    fn lists_start_with_the_default() {
        let choices = list(&bundled());
        let labels = |choices: &[Choice]| choices.iter().map(ToString::to_string).collect();
        let (chat, code): (Vec<_>, Vec<_>) = (labels(&choices.chat), labels(&choices.code));
        assert_eq!(chat, ["Inter (default)", "JetBrains Mono NL"]);
        assert_eq!(code, ["JetBrains Mono NL (default)"]);
    }

    #[test]
    fn icons_are_not_offered() {
        apply(&FontSettings::default());
        let mut fonts = font_system().write().unwrap();
        let fonts = fonts.raw().db();
        let choices = list(fonts).chat;
        for name in ICONS {
            assert!(fonts.faces().any(|face| has_name(face, name)), "{name}");
            assert!(choices.iter().all(|c| c.name.as_deref() != Some(name)));
        }
    }

    #[test]
    fn missing_font_is_not_used() {
        let fonts = bundled();
        assert_eq!(installed(&fonts, Some("Inter"), false), Some("Inter"));
        assert_eq!(installed(&fonts, Some("Gone"), false), None);
        assert_eq!(installed(&fonts, None, false), None);
        // Not of one width.
        assert_eq!(installed(&fonts, Some("Inter"), true), None);
        let choices = list(&fonts).code;
        for name in [None, Some("Gone")] {
            assert_eq!(chosen(&choices, name), Some(Choice::code(None)));
        }
    }

    /// Chosen fonts reach text that is already laid out.
    #[test]
    fn applying_changes_the_version() {
        let version = || font_system().read().unwrap().version();
        apply(&FontSettings::default());
        let before = version();
        apply(&FontSettings::default());
        assert!(version() > before);
    }
}
