//! User settings persisted as TOML.

use std::hash::{Hash, Hasher};
use std::io::{self, Write};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::endpoint::{Endpoint, EndpointId};
use crate::llm::Params;
use crate::mcp::McpServer;
use crate::version::Version;

/// Non-secret user settings. Missing keys take their default; unknown keys are ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(deserialize_with = "lenient")]
    pub theme: ThemePreference,
    /// Closing the main window keeps the app running in the Dock (macOS) or the tray.
    #[serde(deserialize_with = "lenient_on")]
    pub keep_running: bool,
    /// Look for a new version once a day.
    #[serde(deserialize_with = "lenient_on")]
    pub auto_update_check: bool,
    /// Not offered by automatic checks.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub skipped_version: Option<Version>,
    #[serde(
        deserialize_with = "lenient",
        skip_serializing_if = "FontSettings::is_default"
    )]
    pub fonts: FontSettings,
    /// In logical pixels; `None` until the user changes it.
    #[serde(deserialize_with = "lenient")]
    pub sidebar_width: Option<f32>,
    /// Main window size and position; `None` until the user changes them.
    #[serde(deserialize_with = "lenient")]
    pub window: Option<WindowGeometry>,
    /// Endpoint for new chats; read it with [`Settings::default_endpoint`].
    #[serde(deserialize_with = "lenient")]
    pub default_endpoint: Option<EndpointId>,
    /// Parameters for new chats.
    #[serde(
        deserialize_with = "lenient",
        skip_serializing_if = "Params::is_default"
    )]
    pub new_session: Params,
    #[serde(
        deserialize_with = "lenient",
        skip_serializing_if = "DownloadSettings::is_default"
    )]
    pub downloads: DownloadSettings,
    #[serde(
        deserialize_with = "lenient",
        skip_serializing_if = "ToolSettings::is_default"
    )]
    pub tools: ToolSettings,
    #[serde(
        deserialize_with = "lenient_list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub endpoints: Vec<Endpoint>,
    #[serde(
        deserialize_with = "lenient_list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub mcp_servers: Vec<McpServer>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemePreference::default(),
            keep_running: true,
            auto_update_check: true,
            skipped_version: None,
            fonts: FontSettings::default(),
            sidebar_width: None,
            window: None,
            default_endpoint: None,
            new_session: Params::default(),
            downloads: DownloadSettings::default(),
            tools: ToolSettings::default(),
            endpoints: Vec::new(),
            mcp_servers: Vec::new(),
        }
    }
}

/// Font families by name; `None` is the bundled font.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FontSettings {
    #[serde(deserialize_with = "lenient")]
    /// Of the chat list, the messages and the message field.
    pub chat: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub code: Option<String>,
}

impl FontSettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolSettings {
    /// The user is asked before a turn goes on with more.
    #[serde(deserialize_with = "lenient_calls")]
    pub max_calls_per_turn: u32,
}

impl ToolSettings {
    pub const CALLS: RangeInclusive<u32> = 1..=200;

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde passes a reference"
    )]
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for ToolSettings {
    fn default() -> Self {
        Self {
            max_calls_per_turn: 25,
        }
    }
}

/// Where saved files go.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadSettings {
    #[serde(deserialize_with = "lenient")]
    pub mode: SaveMode,
    /// `None` is the user's Downloads folder.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "is_not_text")]
    pub folder: Option<PathBuf>,
    /// Where the last file went that the user chose a place for.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "is_not_text")]
    pub last_folder: Option<PathBuf>,
}

impl DownloadSettings {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// TOML cannot have such a path; saving all settings would fail.
#[allow(clippy::ref_option)] // `skip_serializing_if` takes this signature.
fn is_not_text(path: &Option<PathBuf>) -> bool {
    path.as_ref().is_none_or(|path| path.to_str().is_none())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveMode {
    #[default]
    Ask,
    /// Without asking.
    Folder,
}

impl SaveMode {
    pub const ALL: [Self; 2] = [Self::Ask, Self::Folder];
}

impl std::fmt::Display for SaveMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Ask => "Ask where to save",
            Self::Folder => "Always save to folder",
        })
    }
}

/// Main window geometry in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub width: f32,
    pub height: f32,
    /// Position; absent where the platform does not report it (Wayland).
    pub x: Option<f32>,
    pub y: Option<f32>,
    /// Windows: scale of the monitor `x` and `y` were reported on. Times this
    /// they are physical pixels.
    pub scale: Option<f32>,
}

/// Window theme. Unknown values in the file fall back to [`ThemePreference::System`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    /// Follow the OS light/dark mode.
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];
}

/// A value that does not fit takes its default instead of failing the file.
pub(crate) fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    Ok(toml::Value::deserialize(d)?.try_into().unwrap_or_default())
}

/// [`lenient`] for a switch that is on by default.
pub(crate) fn lenient_on<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(lenient::<_, Option<bool>>(d)?.unwrap_or(true))
}

/// Skips entries that cannot be read instead of failing the file.
fn lenient_list<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let entries: Vec<toml::Value> = lenient(d)?;
    let usable = entries
        .into_iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let usable = entry.try_into().ok();
            if usable.is_none() {
                // Not the error: it quotes values, perhaps a misplaced key.
                tracing::warn!(
                    index,
                    kind = std::any::type_name::<T>(),
                    "ignoring an unusable entry"
                );
            }
            usable
        });
    Ok(usable.collect())
}

/// Entries of this list that [`lenient_list`] skips, e.g. of a newer version, unless
/// one with the same id is saved.
fn unusable<T: serde::de::DeserializeOwned>(
    file: &toml::Table,
    list: &str,
    is_saved: impl Fn(&str) -> bool,
) -> Vec<toml::Value> {
    let entries = file.get(list).and_then(toml::Value::as_array);
    let unusable = |entry: &&toml::Value| {
        let id = entry.get("id").and_then(toml::Value::as_str);
        !id.is_some_and(&is_saved) && (*entry).clone().try_into::<T>().is_err()
    };
    let entries = entries.into_iter().flatten();
    entries.filter(unusable).cloned().collect()
}

fn lenient_calls<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let calls = lenient::<_, Option<i64>>(d)?;
    let (min, max) = ToolSettings::CALLS.into_inner();
    let default = ToolSettings::default().max_calls_per_turn;
    Ok(calls.map_or(default, |calls| {
        u32::try_from(calls.max(0)).unwrap_or(max).clamp(min, max)
    }))
}

impl std::fmt::Display for ThemePreference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        })
    }
}

/// A TOML error for the log.
fn at_line(text: &str, span: Option<std::ops::Range<usize>>, message: &str) -> String {
    let before = span.and_then(|span| text.get(..span.start));
    match before {
        Some(before) => format!("line {}: {message}", before.matches('\n').count() + 1),
        None => message.to_owned(),
    }
}

/// Sets or removes a number and keeps the comments around it.
fn set_number(table: &mut dyn toml_edit::TableLike, key: &str, number: Option<f32>) {
    let Some(number) = number else {
        table.remove(key);
        return;
    };
    let mut value = toml_edit::Value::from(f64::from(number));
    match table.get_mut(key) {
        // `insert` would drop the comment above the key.
        Some(item) => {
            if let Some(old) = item.as_value() {
                *value.decor_mut() = old.decor().clone();
            }
            *item = value.into();
        }
        None => {
            table.insert(key, value.into());
        }
    }
}

const ENDPOINTS: &str = "endpoints";
const MCP_SERVERS: &str = "mcp_servers";
const LISTS: [&str; 2] = [ENDPOINTS, MCP_SERVERS];

/// Loads and saves [`Settings`] at a fixed path.
#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
    /// The file could not be read, or not be set aside: [`Self::save`] must set
    /// it aside before replacing it. Shared by clones.
    set_aside_pending: Arc<AtomicBool>,
}

/// By path, which identifies the store.
impl Hash for SettingsStore {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.path.hash(state);
    }
}

impl SettingsStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            set_aside_pending: Arc::default(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads the settings; defaults if the file is missing or unusable. A file
    /// that cannot be parsed is renamed to `settings.toml.corrupt-<unix seconds>`.
    /// One that cannot be read may be fine at the next launch, so it stays until
    /// a save replaces it, and is renamed then.
    pub fn load(&self) -> Settings {
        let parsed = match self.read() {
            Ok(bytes) => std::str::from_utf8(&bytes)
                .map_err(|e| e.to_string())
                .and_then(|text| {
                    // The full error quotes the line, which may have a URL with
                    // credentials.
                    toml::from_str(text).map_err(|e| at_line(text, e.span(), e.message()))
                }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Settings::default(),
            Err(e) => {
                self.set_aside_pending.store(true, Ordering::Relaxed);
                tracing::warn!(
                    path = %self.path.display(),
                    error = %e,
                    "settings file cannot be read, using defaults"
                );
                return Settings::default();
            }
        };
        match parsed {
            Ok(settings) => settings,
            Err(e) => {
                let backup = self.quarantine();
                self.set_aside_pending
                    .store(backup.is_err(), Ordering::Relaxed);
                tracing::warn!(
                    path = %self.path.display(),
                    ?backup,
                    error = %e,
                    "settings file is unusable, using defaults"
                );
                Settings::default()
            }
        }
    }

    /// Replaces the file with the settings. A file that was unusable when loaded,
    /// or is broken now, is set aside first. Endpoints and MCP servers that cannot be
    /// used stay.
    pub fn save(&self, settings: &Settings) -> io::Result<()> {
        let current = self.read_document();
        let set_aside = match &current {
            Err(e) if e.kind() == io::ErrorKind::InvalidData => true,
            _ if self.set_aside_pending.load(Ordering::Relaxed) => true,
            // It may have entries that must stay.
            Err(_) => return current.map(drop),
            // `[endpoints]` instead of `[[endpoints]]`.
            Ok(file) => LISTS.iter().any(|list| {
                file.get(list)
                    .is_some_and(|e| !e.is_array_of_tables() && !e.is_array())
            }),
        };
        let current: Option<toml::Table> = current.ok().and_then(|f| f.to_string().parse().ok());
        let unusable = current.map_or_default(|file| {
            let endpoints = unusable::<Endpoint>(&file, ENDPOINTS, |id| {
                settings.endpoints.iter().any(|e| e.id.as_str() == id)
            });
            let servers = unusable::<McpServer>(&file, MCP_SERVERS, |id| {
                settings.mcp_servers.iter().any(|s| s.id.as_str() == id)
            });
            vec![(ENDPOINTS, endpoints), (MCP_SERVERS, servers)]
        });
        let text = if unusable.iter().all(|(_, entries)| entries.is_empty()) {
            toml::to_string_pretty(settings)
        } else {
            toml::Table::try_from(settings).and_then(|mut file| {
                for (list, unusable) in unusable {
                    let usable = file.remove(list);
                    let usable = usable.and_then(|list| list.try_into().ok());
                    let mut entries: Vec<toml::Value> = usable.unwrap_or_default();
                    entries.extend(unusable);
                    if !entries.is_empty() {
                        file.insert(list.to_owned(), entries.into());
                    }
                }
                toml::to_string_pretty(&file)
            })
        };
        let text = text.map_err(io::Error::other)?;
        self.write(&text, set_aside)?;
        self.set_aside_pending.store(false, Ordering::Relaxed);
        Ok(())
    }

    /// Updates only the window geometry and keeps the rest of the file, comments
    /// included. Fails if the file is unusable: this is saved without the user
    /// changing a setting, so it must not replace it.
    pub fn save_window(&self, window: WindowGeometry) -> io::Result<()> {
        let mut file = self.read_document()?;
        let item = file.entry("window").or_insert_with(toml_edit::table);
        if !item.is_table_like() {
            *item = toml_edit::table();
        }
        if let Some(table) = item.as_table_like_mut() {
            for (key, number) in [
                ("width", Some(window.width)),
                ("height", Some(window.height)),
                ("x", window.x),
                ("y", window.y),
                ("scale", window.scale),
            ] {
                set_number(table, key, number);
            }
        }
        self.write(&file.to_string(), false)
    }

    /// The file as it is now; empty if missing, `InvalidData` if not TOML.
    fn read_document(&self) -> io::Result<toml_edit::DocumentMut> {
        let bytes = match self.read() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(toml_edit::DocumentMut::default());
            }
            result => result?,
        };
        let text = std::str::from_utf8(&bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        text.parse().map_err(|e: toml_edit::TomlError| {
            let error = at_line(text, e.span(), e.message());
            io::Error::new(io::ErrorKind::InvalidData, error)
        })
    }

    /// Writes atomically: a temp file in the same directory is fully written
    /// and synced, then renamed over the settings file. With `set_aside` the old
    /// file is kept under another name, but only once the new one is ready.
    fn write(&self, text: &str, set_aside: bool) -> io::Result<()> {
        // Follow a link (dotfiles) instead of replacing it.
        let path = self.target();
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("settings path has no parent directory"))?;
        std::fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(text.as_bytes())?;
        tmp.as_file().sync_all()?;
        if set_aside {
            match self.quarantine() {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        tmp.persist(&path).map_err(|e| e.error)?;
        Ok(())
    }

    /// Retries briefly: on Windows a virus scanner or backup tool may hold the
    /// file open.
    fn read(&self) -> io::Result<Vec<u8>> {
        for _ in 0..3 {
            match std::fs::read(&self.path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                result => return result,
            }
        }
        std::fs::read(&self.path)
    }

    /// The file behind the path, if that is a link. It need not exist: a broken
    /// one was set aside.
    fn target(&self) -> PathBuf {
        let mut path = self.path.clone();
        // Bounded in case links form a loop.
        for _ in 0..16 {
            match std::fs::read_link(&path) {
                Ok(link) => path = path.with_file_name("").join(link),
                Err(_) => break,
            }
        }
        path
    }

    fn quarantine(&self) -> io::Result<PathBuf> {
        let path = self.target();
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut name = path
            .file_name()
            .ok_or_else(|| io::Error::other("settings path has no file name"))?
            .to_os_string();
        name.push(format!(".corrupt-{secs}"));
        let backup = path.with_file_name(name);
        std::fs::rename(&path, &backup)?;
        Ok(backup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::ReasoningEffort;

    const GEOMETRY: WindowGeometry = WindowGeometry {
        width: 900.0,
        height: 600.0,
        x: Some(10.0),
        y: Some(-20.0),
        scale: None,
    };

    fn store() -> (tempfile::TempDir, SettingsStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path().join("config").join("settings.toml"));
        (dir, store)
    }

    fn write_raw(store: &SettingsStore, text: &str) {
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(store.path(), text).unwrap();
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn missing_file_yields_defaults_and_creates_nothing() {
        let (_dir, store) = store();
        assert_eq!(store.load(), Settings::default());
        assert!(!store.path().exists());
    }

    #[test]
    fn missing_key_takes_default() {
        let (_dir, store) = store();
        write_raw(&store, "");
        assert_eq!(store.load(), Settings::default());
    }

    #[test]
    fn unknown_key_is_ignored() {
        let (_dir, store) = store();
        // `start_at_login` was a setting of the imported template.
        write_raw(
            &store,
            "future_option = 3\nstart_at_login = true\ntheme = \"dark\"\n",
        );
        assert_eq!(store.load().theme, ThemePreference::Dark);
    }

    #[test]
    fn save_then_load_round_trips() {
        let (_dir, store) = store();
        let settings = Settings {
            theme: ThemePreference::Dark,
            keep_running: false,
            auto_update_check: false,
            skipped_version: Some("26.12.1-rc2".parse().unwrap()),
            window: Some(GEOMETRY),
            ..Settings::default()
        };
        store.save(&settings).unwrap();
        assert_eq!(store.load(), settings);
    }

    #[test]
    fn geometry_without_position_round_trips() {
        let (_dir, store) = store();
        let settings = Settings {
            window: Some(WindowGeometry {
                x: None,
                y: None,
                ..GEOMETRY
            }),
            ..Settings::default()
        };
        store.save(&settings).unwrap();
        assert_eq!(store.load(), settings);
    }

    #[test]
    fn saving_the_window_keeps_the_rest_of_the_file() {
        let (_dir, store) = store();
        store.save_window(GEOMETRY).unwrap();
        assert_eq!(store.load().window, Some(GEOMETRY));

        write_raw(
            &store,
            "# mine\ntheme = \"Dark\" # typo\nfuture = 3\n\n[window]\n# mine too\nx = 1 # left\nscale = 2.0\n",
        );
        store.save_window(GEOMETRY).unwrap();
        assert_eq!(store.load().window, Some(GEOMETRY));
        let text = std::fs::read_to_string(store.path()).unwrap();
        assert_eq!(
            text,
            "# mine\ntheme = \"Dark\" # typo\nfuture = 3\n\n[window]\n# mine too\nx = 10.0 # left\n\
             width = 900.0\nheight = 600.0\ny = -20.0\n"
        );

        for window in ["window = 1", "window = { x = 1 }"] {
            write_raw(&store, window);
            store.save_window(GEOMETRY).unwrap();
            assert_eq!(store.load().window, Some(GEOMETRY), "{window}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn linked_file_stays_a_link() {
        let (dir, store) = store();
        let target = dir.path().join("dotfile.toml");
        std::fs::write(&target, "theme = \"dark\"").unwrap();
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, store.path()).unwrap();

        store.save_window(GEOMETRY).unwrap();
        assert!(store.path().is_symlink());
        assert!(std::fs::read_to_string(&target).unwrap().contains("900"));

        // Setting a broken file aside keeps the link too, on load and on save.
        std::fs::write(&target, "[broken").unwrap();
        assert_eq!(store.load(), Settings::default());
        store.save_window(GEOMETRY).unwrap();
        assert!(store.path().is_symlink());
        assert_eq!(store.load().window, Some(GEOMETRY));
        std::fs::write(&target, "[broken").unwrap();
        store.save(&Settings::default()).unwrap();
        assert!(store.path().is_symlink());
        assert_eq!(store.load(), Settings::default());
    }

    #[test]
    fn saving_the_window_leaves_a_broken_file_alone() {
        let (_dir, store) = store();
        write_raw(&store, "theme = [half edited");
        assert!(store.save_window(GEOMETRY).is_err());
        let text = std::fs::read_to_string(store.path()).unwrap();
        assert_eq!(text, "theme = [half edited");

        // Works again once the edit is finished.
        write_raw(&store, "theme = \"dark\"");
        store.save_window(GEOMETRY).unwrap();
        assert_eq!(store.load().theme, ThemePreference::Dark);

        write_raw(&store, "theme = [half edited");
        store.save(&Settings::default()).unwrap();
        assert_eq!(files(store.path().parent().unwrap()).len(), 2);
    }

    #[test]
    fn save_leaves_complete_file_and_no_temp_file() {
        let (_dir, store) = store();
        store.save(&Settings::default()).unwrap();
        store
            .save(&Settings {
                theme: ThemePreference::Dark,
                ..Settings::default()
            })
            .unwrap();
        let dir = store.path().parent().unwrap();
        assert_eq!(files(dir), ["settings.toml"]);
        let text = std::fs::read_to_string(store.path()).unwrap();
        assert_eq!(
            text,
            "theme = \"dark\"\nkeep_running = true\nauto_update_check = true\n"
        );
    }

    #[test]
    fn corrupt_file_is_kept_aside_and_defaults_used() {
        let (_dir, store) = store();
        write_raw(&store, "theme = [not toml");
        let dir = store.path().parent().unwrap();

        assert_eq!(store.load(), Settings::default());

        let names = files(dir);
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].starts_with("settings.toml.corrupt-"), "{names:?}");
        let kept = std::fs::read_to_string(dir.join(&names[0])).unwrap();
        assert_eq!(kept, "theme = [not toml");
    }

    #[test]
    fn unreadable_file_is_set_aside_only_when_saving() {
        let (_dir, store) = store();
        // Reading a directory fails on every platform.
        std::fs::create_dir_all(store.path()).unwrap();
        let dir = store.path().parent().unwrap();
        assert_eq!(store.load(), Settings::default());
        assert_eq!(files(dir), ["settings.toml"]);
        assert!(store.save_window(GEOMETRY).is_err());
        assert_eq!(files(dir), ["settings.toml"]);

        store.save(&Settings::default()).unwrap();
        let names = files(dir);
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names[1].starts_with("settings.toml.corrupt-"), "{names:?}");
    }

    #[test]
    fn file_that_could_not_be_set_aside_is_not_overwritten() {
        let (_dir, store) = store();
        write_raw(&store, "theme = \"dark\"");
        // As after a load that could neither read nor rename the file.
        store.set_aside_pending.store(true, Ordering::Relaxed);
        for _ in 0..2 {
            store.clone().save(&Settings::default()).unwrap();
        }
        let dir = store.path().parent().unwrap();
        let names = files(dir);
        assert_eq!(names.len(), 2, "set aside once: {names:?}");
        let kept = std::fs::read_to_string(dir.join(&names[1])).unwrap();
        assert_eq!(kept, "theme = \"dark\"");
    }

    #[test]
    fn unusable_window_keeps_other_settings() {
        let (_dir, store) = store();
        for window in ["window = \"big\"", "[window]\nwidth = 900"] {
            write_raw(&store, &format!("theme = \"dark\"\n{window}\n"));
            let expected = Settings {
                theme: ThemePreference::Dark,
                ..Settings::default()
            };
            assert_eq!(store.load(), expected, "{window}");
        }
    }

    #[test]
    fn parameters_for_new_chats_round_trip() {
        let (_dir, store) = store();
        let settings = Settings {
            new_session: Params {
                temperature: Some(0.3),
                max_tokens: Some(4096),
                reasoning: Some(ReasoningEffort::High),
            },
            ..Settings::default()
        };
        store.save(&settings).unwrap();
        assert_eq!(store.load(), settings);
        let text = std::fs::read_to_string(store.path()).unwrap();
        let expected = "[new_session]\ntemperature = 0.3\nmax_tokens = 4096\nreasoning = \"high\"";
        assert!(text.contains(expected), "{text}");

        write_raw(
            &store,
            "theme = \"dark\"\n[new_session]\nmax_tokens = -1\nreasoning = \"low\"",
        );
        let settings = store.load();
        assert_eq!(settings.theme, ThemePreference::Dark);
        assert_eq!(settings.new_session.max_tokens, None);
        assert_eq!(settings.new_session.reasoning, Some(ReasoningEffort::Low));
    }

    #[test]
    fn endpoints_round_trip() {
        let (_dir, store) = store();
        write_raw(&store, "theme = \"dark\"\n");
        assert_eq!(store.load().endpoints, []);

        let mut settings = Settings {
            window: Some(GEOMETRY),
            ..Settings::default()
        };
        for id in ["a", "b"] {
            settings.save_endpoint(Endpoint {
                id: id.into(),
                name: "Groq".into(),
                protocol: crate::endpoint::Protocol::OpenAiCompatible,
                preset: crate::endpoint::PresetId::Groq,
                base_url: "https://api.groq.com/openai/v1/".into(),
                default_model: None,
                needs_key: true,
            });
        }
        store.save(&settings).unwrap();
        assert_eq!(store.load(), settings);
    }

    #[test]
    fn downloads_round_trip() {
        let (_dir, store) = store();
        let mut settings = Settings::default();
        settings.downloads.last_folder = Some("/home/a/Projects".into());
        store.save(&settings).unwrap();
        assert_eq!(store.load(), settings);
        settings.downloads.mode = SaveMode::Folder;
        settings.downloads.folder = Some("/home/a/Ü b".into());
        store.save(&settings).unwrap();
        assert_eq!(store.load(), settings);

        write_raw(
            &store,
            "[downloads]\nmode = \"never\"\nfolder = 1\nlast_folder = \"/b\"",
        );
        let downloads = store.load().downloads;
        assert_eq!(downloads.mode, SaveMode::Ask);
        assert_eq!(downloads.folder, None);
        assert_eq!(downloads.last_folder, Some("/b".into()));
    }

    #[test]
    fn tool_call_limit_round_trips_and_is_clamped() {
        let (_dir, store) = store();
        let mut settings = Settings::default();
        settings.tools.max_calls_per_turn = 7;
        store.save(&settings).unwrap();
        assert_eq!(store.load(), settings);
        for (value, expected) in [
            ("0", 1),
            ("-5", 1),
            ("1", 1),
            ("200", 200),
            ("201", 200),
            ("99999999999", 200),
            ("\"x\"", 25),
        ] {
            let text = format!("[tools]\nmax_calls_per_turn = {value}\n");
            let settings: Settings = toml::from_str(&text).unwrap();
            assert_eq!(settings.tools.max_calls_per_turn, expected, "{value}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_that_is_not_text_does_not_stop_saving() {
        use std::os::unix::ffi::OsStringExt;
        let (_dir, store) = store();
        let mut settings = Settings::default();
        let folder = std::ffi::OsString::from_vec(vec![b'/', 0xFF]);
        settings.downloads.folder = Some(folder.into());
        settings.downloads.mode = SaveMode::Folder;
        store.save(&settings).unwrap();
        settings.downloads.folder = None;
        assert_eq!(store.load(), settings);
    }

    #[test]
    fn unusable_mcp_server_is_skipped_and_kept() {
        let (_dir, store) = store();
        let server = |id, kind| {
            format!(
                "[[mcp_servers]]\nid = \"{id}\"\nname = \"S\"\n\
                 transport = {{ type = \"{kind}\", url = \"https://a\" }}\n"
            )
        };
        write_raw(&store, &(server("a", "http") + &server("b", "future")));
        let mut settings = store.load();
        assert_eq!(settings.mcp_servers.len(), 1);
        settings.mcp_servers.clear();
        for _ in 0..2 {
            store.save(&settings).unwrap();
            let text = std::fs::read_to_string(store.path()).unwrap();
            assert_eq!(text.matches("mcp_servers").count(), 2, "{text}");
            assert!(text.contains("future") && !text.contains("endpoints"));
        }

        write_raw(&store, "[mcp_servers]\nid = \"a\"\n");
        assert_eq!(store.load(), Settings::default());
        store.save(&Settings::default()).unwrap();
        let dir = store.path().parent().unwrap();
        assert!(files(dir).iter().any(|name| name.contains(".corrupt-")));
    }

    #[test]
    fn unusable_endpoint_is_skipped() {
        let (_dir, store) = store();
        let good = "[[endpoints]]\nid = \"a\"\nname = \"A\"\nprotocol = \"ollama\"\n\
                    preset = \"ollama\"\nbase_url = \"http://localhost:11434\"\nneeds_key = false\n";
        let newer = good
            .replace("preset = \"ollama\"", "preset = \"future\"")
            .replace("id = \"a\"", "id = \"b\"");
        write_raw(&store, &format!("default_endpoint = 1\n{newer}{good}"));
        let settings = store.load();
        assert_eq!(settings.endpoints.len(), 1);
        assert_eq!(settings.default_endpoint, None);

        // A save keeps it, once.
        store.save(&settings).unwrap();
        store.save(&settings).unwrap();
        let text = std::fs::read_to_string(store.path()).unwrap();
        assert_eq!(text.matches("preset = \"future\"").count(), 1, "{text}");
        assert_eq!(store.load().endpoints, settings.endpoints);

        // Not if it is a broken copy of a saved one.
        let broken = newer.replace("id = \"b\"", "id = \"a\"");
        write_raw(&store, &broken);
        store.save(&settings).unwrap();
        let text = std::fs::read_to_string(store.path()).unwrap();
        assert!(!text.contains("future"), "{text}");

        // Also as the only one.
        write_raw(&store, &newer);
        store.save(&Settings::default()).unwrap();
        let text = std::fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("preset = \"future\""), "{text}");

        write_raw(&store, "theme = \"dark\"\nendpoints = 1");
        assert_eq!(store.load().theme, ThemePreference::Dark);
    }

    #[test]
    fn misshapen_endpoints_are_set_aside() {
        let (_dir, store) = store();
        write_raw(&store, "[endpoints]\nid = \"a\"");
        store.save(&store.load()).unwrap();
        let names = files(store.path().parent().unwrap());
        assert!(names[1].starts_with("settings.toml.corrupt-"), "{names:?}");
    }

    #[test]
    fn toml_errors_do_not_quote_the_file() {
        let (_dir, store) = store();
        write_raw(&store, "theme = \"dark\"\nbase_url = \"http://me:pw@host");
        let error = store.read_document().unwrap_err().to_string();
        assert!(
            error.starts_with("line 2: ") && !error.contains("pw"),
            "{error}"
        );
    }

    #[test]
    fn theme_defaults_to_system() {
        assert_eq!(Settings::default().theme, ThemePreference::System);
    }

    #[test]
    fn keep_running_is_on_unless_turned_off() {
        let (_dir, store) = store();
        assert!(Settings::default().keep_running);
        for (raw, expected) in [
            ("", true),
            ("keep_running = true", true),
            ("keep_running = false", false),
            ("keep_running = \"no\"", true),
        ] {
            write_raw(&store, raw);
            assert_eq!(store.load().keep_running, expected, "{raw}");
        }
    }

    #[test]
    fn theme_values_load() {
        let (_dir, store) = store();
        for (raw, expected) in [
            ("light", ThemePreference::Light),
            ("dark", ThemePreference::Dark),
            ("system", ThemePreference::System),
            ("sepia", ThemePreference::System),
        ] {
            write_raw(&store, &format!("theme = \"{raw}\""));
            assert_eq!(store.load().theme, expected, "{raw}");
        }
    }

    #[test]
    fn non_string_theme_keeps_other_settings() {
        let (_dir, store) = store();
        write_raw(
            &store,
            "theme = 1\n[window]\nwidth = 900\nheight = 600\nx = 10\ny = -20\n",
        );
        let settings = store.load();
        assert_eq!(settings.theme, ThemePreference::System);
        assert_eq!(settings.window, Some(GEOMETRY));
    }

    #[test]
    fn non_utf8_file_is_kept_aside() {
        let (_dir, store) = store();
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(store.path(), [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(store.load(), Settings::default());
        let names = files(store.path().parent().unwrap());
        assert!(names[0].starts_with("settings.toml.corrupt-"), "{names:?}");
    }
}
