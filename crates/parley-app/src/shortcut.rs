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
    /// Cmd-W. Not bound elsewhere: without a tray icon it would quit.
    CloseWindow,
    Escape,
    /// Cmd-N or Ctrl-N.
    NewChat,
    /// Cmd-K or Ctrl-K.
    Search,
    /// Cmd-Option-Up or Ctrl-Alt-Up.
    PreviousChat,
    /// Cmd-Option-Down or Ctrl-Alt-Down.
    NextChat,
    /// F2.
    RenameChat,
    /// Cmd-Shift-A or Ctrl-Shift-A.
    ArchiveChat,
    /// Cmd-Backspace (macOS) or Ctrl-Delete.
    DeleteChat,
}

impl Shortcut {
    /// The shortcut for a key press. `physical` finds Q and the comma where the
    /// layout types a non-Latin character on them. (Not where it types other
    /// punctuation: Ctrl-' on Dvorak must not quit).
    pub fn for_key(os: Os, key: &Key, physical: Physical, modifiers: Modifiers) -> Option<Self> {
        // Not `Modifiers::COMMAND`, so tests cover every OS on any host.
        let (command, delete) = match os {
            Os::MacOs => (Modifiers::LOGO, Named::Backspace),
            Os::Windows | Os::Linux => (Modifiers::CTRL, Named::Delete),
        };
        if let Key::Named(key) = key {
            return match key {
                Named::Escape if modifiers.is_empty() => Some(Self::Escape),
                Named::F2 if modifiers.is_empty() => Some(Self::RenameChat),
                Named::ArrowUp if modifiers == command | Modifiers::ALT => Some(Self::PreviousChat),
                Named::ArrowDown if modifiers == command | Modifiers::ALT => Some(Self::NextChat),
                _ if *key == delete && modifiers == command => Some(Self::DeleteChat),
                _ => None,
            };
        }
        let shift = modifiers == command | Modifiers::SHIFT;
        if modifiers != command && !shift {
            return None;
        }
        let is_comma_key = matches!(key, Key::Character(_)) && physical == Code::Comma;
        let character = key.to_latin(physical).or(is_comma_key.then_some(','))?;
        match character.to_ascii_lowercase() {
            'a' if shift => Some(Self::ArchiveChat),
            _ if shift => None,
            'n' => Some(Self::NewChat),
            'k' => Some(Self::Search),
            'q' if os != Os::MacOs => Some(Self::Quit),
            'w' if os == Os::MacOs => Some(Self::CloseWindow),
            ',' => Some(Self::Settings),
            _ => None,
        }
    }

    /// Whether holding the key repeats it: only for moving through the list.
    pub fn repeats(self) -> bool {
        matches!(self, Self::PreviousChat | Self::NextChat)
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

    /// The table in `docs/sessions.md`.
    #[test]
    fn chat_shortcuts() {
        use Named::{ArrowDown, ArrowUp, Backspace, Delete, F2};
        let unknown = Physical::Unidentified(NativeCode::Unidentified);
        for os in Os::ALL {
            let (command, delete, other_delete) = match os {
                Os::MacOs => (Modifiers::LOGO, Backspace, Delete),
                Os::Windows | Os::Linux => (Modifiers::CTRL, Delete, Backspace),
            };
            let (alt, shift, none) = (Modifiers::ALT, Modifiers::SHIFT, Modifiers::empty());
            assert_eq!(press(os, "n", command), Some(Shortcut::NewChat));
            assert_eq!(press(os, "n", command | shift), None);
            assert_eq!(press(os, "k", command), Some(Shortcut::Search));
            assert_eq!(press(os, "k", none), None);
            assert_eq!(press(os, "k", command | shift), None);
            let archive = Some(Shortcut::ArchiveChat);
            assert_eq!(press(os, "A", command | shift), archive);
            assert_eq!(press(os, "a", command), None, "selects all text");
            for (key, modifiers, expected) in [
                (ArrowUp, command | alt, Some(Shortcut::PreviousChat)),
                (ArrowDown, command | alt, Some(Shortcut::NextChat)),
                (ArrowUp, none, None),
                (ArrowDown, command, None),
                (F2, none, Some(Shortcut::RenameChat)),
                (F2, shift, None),
                (delete, command, Some(Shortcut::DeleteChat)),
                (delete, none, None),
                (other_delete, command, None),
            ] {
                assert_eq!(
                    Shortcut::for_key(os, &Key::Named(key), unknown, modifiers),
                    expected,
                    "{os:?} {key:?} {modifiers:?}"
                );
            }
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
