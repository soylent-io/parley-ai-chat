//! Bold text in the macOS system font.

use iced::advanced::graphics::text::font_system;

const FAMILY: &str = ".SF NS";
const BOLD: u16 = 700;

/// The system font is one file for all weights, but is listed only as regular.
/// Bold text would be drawn in Menlo. Lists it as bold too.
pub fn add_bold() {
    let Ok(mut fonts) = font_system().write() else {
        return;
    };
    let fonts = fonts.raw().db_mut();
    let system: Vec<_> = fonts
        .faces()
        .filter(|face| face.families.iter().any(|(name, _)| name == FAMILY))
        .cloned()
        .collect();
    if system.iter().any(|face| face.weight.0 == BOLD) {
        return;
    }
    for mut face in system {
        face.weight.0 = BOLD;
        fonts.push_face_info(face);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_font_is_bold_once() {
        let faces = || {
            let mut fonts = font_system().write().unwrap();
            let faces = fonts.raw().db_mut().faces().filter(|face| {
                face.weight.0 == BOLD && face.families.iter().any(|(name, _)| name == FAMILY)
            });
            faces.count()
        };
        add_bold();
        let count = faces();
        assert!(count > 0);
        add_bold();
        assert_eq!(faces(), count);
    }
}
