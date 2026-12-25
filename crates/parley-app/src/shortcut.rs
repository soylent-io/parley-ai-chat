//! Keyboard shortcuts.

use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{Key, Modifiers};
use parley_core::os::Os;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    /// Ctrl-Q. On macOS Cmd-Q belongs to the app menu and arrives as a
    /// terminate request.
    Quit,
    /// Cmd-, (macOS) or Ctrl-,.
    Settings,
    /// Cmd-W. Not bound elsewhere: closing the main window quits there.
    CloseWindow,
    Escape,
}

impl Shortcut {
    /// The shortcut for a key press. `physical` finds Q and the comma where the
    /// layout types a non-Latin character on them. (Not where it types other
    /// punctuation: Ctrl-' on Dvorak must not quit).
    pub fn for_key(os: Os, key: &Key, physical: Physical, modifiers: Modifiers) -> Option<Self> {
        if *key == Key::Named(Named::Escape) && modifiers.is_empty() {
            return Some(Self::Escape);
        }
        // Not `Modifiers::COMMAND`, so tests cover every OS on any host.
        let command = match os {
            Os::MacOs => Modifiers::LOGO,
            Os::Windows | Os::Linux => Modifiers::CTRL,
        };
        if modifiers != command {
            return None;
        }
        let is_comma_key = matches!(key, Key::Character(_)) && physical == Code::Comma;
        let character = key.to_latin(physical).or(is_comma_key.then_some(','))?;
        match character.to_ascii_lowercase() {
            'q' if os != Os::MacOs => Some(Self::Quit),
            'w' if os == Os::MacOs => Some(Self::CloseWindow),
            ',' => Some(Self::Settings),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::NativeCode;

    use super::*;

    fn press(os: Os, key: &str, modifiers: Modifiers) -> Option<Shortcut> {
        let unknown = Physical::Unidentified(NativeCode::Unidentified);
        Shortcut::for_key(os, &Key::Character(key.into()), unknown, modifiers)
    }

    #[test]
    fn quit_is_ctrl_q_except_on_macos() {
        for os in [Os::Windows, Os::Linux] {
            assert_eq!(press(os, "q", Modifiers::CTRL), Some(Shortcut::Quit));
            assert_eq!(press(os, "Q", Modifiers::CTRL), Some(Shortcut::Quit));
            assert_eq!(press(os, "q", Modifiers::CTRL | Modifiers::SHIFT), None);
            assert_eq!(press(os, "q", Modifiers::empty()), None);
        }
        for modifiers in [Modifiers::CTRL, Modifiers::LOGO] {
            assert_eq!(press(Os::MacOs, "q", modifiers), None);
        }
    }

    #[test]
    fn close_window_is_cmd_w_only_on_macos() {
        assert_eq!(
            press(Os::MacOs, "w", Modifiers::LOGO),
            Some(Shortcut::CloseWindow)
        );
        for modifiers in [
            Modifiers::empty(),
            Modifiers::CTRL,
            Modifiers::LOGO | Modifiers::SHIFT,
        ] {
            assert_eq!(press(Os::MacOs, "w", modifiers), None);
        }
        for os in [Os::Windows, Os::Linux] {
            for modifiers in [Modifiers::CTRL, Modifiers::LOGO] {
                assert_eq!(press(os, "w", modifiers), None, "{os:?}");
            }
        }
    }

    #[test]
    fn settings_is_cmd_or_ctrl_comma() {
        for os in Os::ALL {
            let (command, other) = match os {
                Os::MacOs => (Modifiers::LOGO, Modifiers::CTRL),
                Os::Windows | Os::Linux => (Modifiers::CTRL, Modifiers::LOGO),
            };
            assert_eq!(press(os, ",", command), Some(Shortcut::Settings), "{os:?}");
            assert_eq!(press(os, ",", other), None, "{os:?}");
            assert_eq!(press(os, ",", Modifiers::empty()), None, "{os:?}");
        }
    }

    #[test]
    fn escape_has_no_modifiers() {
        let unknown = Physical::Unidentified(NativeCode::Unidentified);
        for os in Os::ALL {
            let key = Key::Named(Named::Escape);
            assert_eq!(
                Shortcut::for_key(os, &key, unknown, Modifiers::empty()),
                Some(Shortcut::Escape)
            );
            assert_eq!(Shortcut::for_key(os, &key, unknown, Modifiers::CTRL), None);
        }
    }

    #[test]
    fn non_latin_layouts_use_the_physical_key() {
        let press = |key: &str, code| {
            Shortcut::for_key(
                Os::Linux,
                &Key::Character(key.into()),
                Physical::Code(code),
                Modifiers::CTRL,
            )
        };
        assert_eq!(press("й", Code::KeyQ), Some(Shortcut::Quit));
        assert_eq!(press("б", Code::Comma), Some(Shortcut::Settings));
        // French layout: the key right of N types a semicolon.
        assert_eq!(press(";", Code::Comma), None);
    }
}
