//! The tray menu and icon.

use parley_core::os::Os;
use parley_platform::tray::icons::Asset;
use parley_platform::tray::{MenuItem, TrayMenu};

/// What a tray menu item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    OpenWindow,
    Settings,
    /// The About window.
    About,
    Quit,
}

const OPEN: &str = "open";
const SETTINGS: &str = "settings";
const ABOUT: &str = "about";
const QUIT: &str = "quit";

impl MenuAction {
    pub fn parse(id: &str) -> Option<Self> {
        Some(match id {
            OPEN => Self::OpenWindow,
            SETTINGS => Self::Settings,
            ABOUT => Self::About,
            QUIT => Self::Quit,
            _ => return None,
        })
    }
}

pub fn menu() -> TrayMenu {
    TrayMenu {
        items: vec![
            MenuItem::action(OPEN, "Open Parley", true),
            MenuItem::action(SETTINGS, "Settings…", true),
            MenuItem::separator(),
            MenuItem::action(ABOUT, crate::ui::about::TITLE, true),
            MenuItem::separator(),
            MenuItem::action(QUIT, "Quit", true),
        ],
    }
}

/// macOS tints a template image to match the menu bar.
pub fn icon(os: Os) -> Asset {
    match os {
        Os::MacOs => Asset {
            png: include_bytes!("../../../packaging/icons/tray/template.png"),
            template: true,
        },
        Os::Windows | Os::Linux => Asset {
            png: include_bytes!("../../../packaging/icons/tray/color.png"),
            template: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use parley_platform::tray::ItemKind;

    use super::*;

    #[test]
    fn menu_order_labels_and_actions() {
        let items: Vec<_> = menu()
            .items
            .into_iter()
            .map(|i| {
                assert!(i.enabled || i.kind == ItemKind::Separator, "{i:?}");
                (i.label, MenuAction::parse(&i.id))
            })
            .collect();
        let expected = [
            ("Open Parley", Some(MenuAction::OpenWindow)),
            ("Settings…", Some(MenuAction::Settings)),
            ("", None),
            ("About Parley", Some(MenuAction::About)),
            ("", None),
            ("Quit", Some(MenuAction::Quit)),
        ];
        assert_eq!(
            items,
            expected.map(|(label, action)| (label.to_owned(), action))
        );
    }

    #[test]
    fn icons_decode_at_their_size() {
        for (os, size, template) in [
            (Os::MacOs, 36, true),
            (Os::Windows, 32, false),
            (Os::Linux, 32, false),
        ] {
            let icon = icon(os);
            assert_eq!(icon.template, template);
            let rgba = icon.decode().unwrap();
            assert_eq!((rgba.width, rgba.height), (size, size), "{os:?}");
        }
    }

    #[test]
    fn template_icon_is_black_only() {
        let rgba = icon(Os::MacOs).decode().unwrap();
        assert!(
            rgba.pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[..3] == [0; 3])
        );
    }
}
