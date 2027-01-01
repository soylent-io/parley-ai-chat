//! App identity in `Cargo.toml` matches the code and the packaging files, and
//! every packaged file exists.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use parley_app::ui::{APP_NAME, SHORT_NAME};
use parley_core::dirs::APP_ID;

static METADATA: LazyLock<toml::Value> = LazyLock::new(|| {
    let manifest: toml::Table = include_str!("../Cargo.toml").parse().unwrap();
    manifest["package"]["metadata"].clone()
});

fn repo_path(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn repo_file(path: &str) -> String {
    std::fs::read_to_string(repo_path(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn identity_matches_code() {
    let app = &METADATA["app"];
    assert_eq!(app["id"].as_str(), Some(APP_ID));
    assert_eq!(app["name"].as_str(), Some(APP_NAME));
    assert_eq!(app["short-name"].as_str(), Some(SHORT_NAME));
    assert_eq!(METADATA["deb"]["name"].as_str(), Some(SHORT_NAME));
    assert_eq!(METADATA["generate-rpm"]["name"].as_str(), Some(SHORT_NAME));
    for key in ["ProductName", "FileDescription"] {
        assert_eq!(
            METADATA["winresource"][key].as_str(),
            Some(APP_NAME),
            "{key}"
        );
    }
}

/// `build.rs` embeds `parley.ico` in the exe: shortcuts that point at the exe
/// take its icon from there. Each `.ico` image is stored as a resource verbatim.
#[cfg(windows)]
#[test]
fn windows_exe_embeds_icon() {
    let ico = std::fs::read(repo_path("packaging/icons/parley.ico")).unwrap();
    let exe = std::fs::read(env!("CARGO_BIN_EXE_parley")).unwrap();
    let u32_at = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    // ICONDIR (6 bytes), then 16-byte entries with the image size at +8 and offset at +12.
    let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
    assert!(count > 0, "empty parley.ico");
    for i in 0..count {
        let entry = 6 + 16 * i;
        let image = &ico[u32_at(entry + 12)..][..u32_at(entry + 8)];
        assert!(
            memchr::memmem::find(&exe, image).is_some(),
            "parley.exe lacks icon image {i}"
        );
    }
}

#[test]
fn linux_files_use_identity() {
    let desktop = repo_file(&format!("packaging/linux/{APP_ID}.desktop"));
    for line in [
        format!("Name={APP_NAME}"),
        format!("Exec={SHORT_NAME}"),
        format!("Icon={APP_ID}"),
        format!("StartupWMClass={APP_ID}"),
    ] {
        assert!(desktop.lines().any(|l| l == line), "missing {line}");
    }
    let metainfo = repo_file(&format!("packaging/linux/{APP_ID}.metainfo.xml"));
    for needle in [
        format!("<id>{APP_ID}</id>"),
        format!("<name>{APP_NAME}</name>"),
        format!(
            "<url type=\"homepage\">{}</url>",
            env!("CARGO_PKG_HOMEPAGE")
        ),
        format!("<launchable type=\"desktop-id\">{APP_ID}.desktop</launchable>"),
    ] {
        assert!(metainfo.contains(&needle), "missing {needle}");
    }
}

#[test]
fn macos_and_windows_templates_take_identity_from_cargo() {
    let plist = repo_file("packaging/macos/Info.plist");
    for key in ["@NAME@", "@MENU_NAME@", "@SHORT_NAME@", "@ID@", "@VERSION@"] {
        assert!(plist.contains(key), "Info.plist lacks {key}");
    }
    // The app keeps its Dock icon.
    assert!(!plist.contains("LSUIElement"));
    let wxs = repo_file("packaging/windows/main.wxs");
    for var in ["Name", "ShortName", "Version", "Binary", "Icon"] {
        assert!(
            wxs.contains(&format!("$(var.{var})")),
            "main.wxs lacks {var}"
        );
    }
    assert!(
        !wxs.contains(&format!("{SHORT_NAME}.exe")),
        "main.wxs hard-codes the exe name"
    );
}

#[test]
fn msi_supports_the_updater() {
    use parley_update::install::{MSI_FOLDER, MSI_KEY, MSI_RELAUNCH};
    let wxs = repo_file("packaging/windows/main.wxs");
    let line = |id: &str| {
        wxs.lines()
            .find(|l| l.contains(id))
            .unwrap_or_else(|| panic!("main.wxs lacks {id}"))
    };
    assert!(line("<MajorUpgrade").contains("Schedule=\"afterInstallInitialize\""));
    // Two apps with one key would take each other's install folder.
    let key = MSI_KEY.strip_prefix("Software\\").unwrap();
    assert_eq!(key.to_ascii_lowercase(), SHORT_NAME);
    assert_eq!(
        wxs.matches("Key=\"").count(),
        wxs.matches(&format!("Key=\"{MSI_KEY}\"")).count()
    );
    let folder = line(&format!("Name=\"{MSI_FOLDER}\""));
    assert!(folder.contains(&format!("Root=\"HKCU\" Key=\"{MSI_KEY}\"")));
    assert!(folder.contains("Value=\"[INSTALLFOLDER]\""));
    line(&format!(
        "<Property Id=\"{MSI_RELAUNCH}\" Secure=\"yes\" />"
    ));
    let relaunch = line("<Custom Action=\"Relaunch\"");
    assert!(relaunch.contains(&format!(
        "After=\"InstallFinalize\" Condition=\"{MSI_RELAUNCH} AND NOT REMOVE\""
    )));
}

#[test]
fn package_assets_exist() {
    let deb = METADATA["deb"]["assets"].as_array().unwrap().iter();
    let rpm = METADATA["generate-rpm"]["assets"]
        .as_array()
        .unwrap()
        .iter();
    let sources = deb
        .map(|a| a[0].as_str().unwrap())
        .chain(rpm.map(|a| a["source"].as_str().unwrap()))
        .filter(|s| !s.starts_with("target/"));
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    for source in sources {
        // Globs: the directory before the first wildcard must exist.
        let path = source.split('*').next().unwrap();
        assert!(crate_dir.join(path).exists(), "missing {source}");
    }
}

/// A signing variable missing in one of these places would silently give unsigned installers.
#[test]
fn signing_variables_reach_the_release_workflow() {
    let dot_env = repo_file("dot.env");
    let (_, signing) = dot_env.split_once("# Release signing").unwrap();
    let workflow = repo_file(".github/workflows/release.yml");
    let push = repo_file("scripts/push-ci-settings.sh");
    let (secrets, variables) = push.split_once("VARIABLES=(").unwrap();
    let names = signing
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| Some(l.split_once('=')?.0));
    let mut count = 0;
    for name in names {
        count += 1;
        let listed_in = |list: &str| list.split_whitespace().any(|word| word == name);
        let context = if listed_in(secrets) {
            "secrets"
        } else {
            assert!(listed_in(variables), "push-ci-settings.sh lacks {name}");
            "vars"
        };
        let line = format!("{name}: ${{{{ {context}.{name} }}}}");
        assert!(workflow.contains(&line), "release.yml lacks {line}");
    }
    assert!(count > 0, "no signing variables in dot.env");
    // Not in dot.env: scripts/gen-update-key.sh uploads them.
    let script = repo_file("scripts/gen-update-key.sh");
    for name in ["UPDATE_SIGNING_KEY", "UPDATE_SIGNING_KEY_PASSWORD"] {
        assert!(script.contains(&format!("gh secret set {name} ")), "{name}");
        let line = format!("{name}: ${{{{ secrets.{name} }}}}");
        let has_line = workflow.lines().any(|l| l.trim() == line);
        assert!(has_line, "release.yml lacks {line}");
    }
}
