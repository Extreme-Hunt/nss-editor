//! The recent-projects list and the settings, persisted as JSON in the app's config folder.

use nss_model::files::{move_aside, replace};
use nss_model::format::Indent;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

pub use crate::ui::backdrop::Backdrop;

const MAX_RECENT: usize = 10;
const FILE_NAME: &str = "recent.json";

/// `%APPDATA%\nss-editor`, or None when `%APPDATA%` is unset.
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("nss-editor"))
}

/// `%LOCALAPPDATA%\nss-editor`: the link history, relink plans, backups, recovery copies and
/// the crash log. None when `%LOCALAPPDATA%` is unset.
pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join("nss-editor"))
}

/// Parses the JSON file `path`: `None` when there is none. A byte order mark, as some editors
/// add, is skipped. Text that is not the JSON expected is `InvalidData`.
pub(crate) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let json = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let value = serde_json::from_str(json)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    Ok(Some(value))
}

/// Replaces `path` with `value` as JSON (see [`replace`]); its folder is made when missing.
pub(crate) fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(value).map_err(io::Error::other)?;
    replace(path, json.as_bytes())
}

/// The saved list, most recent first. A missing or unreadable file is an empty list.
pub fn load_recent(dir: &Path) -> Vec<PathBuf> {
    read_recent(dir).unwrap_or_default()
}

/// The saved list; a missing or corrupt file is an empty one, a file that can't be read (in
/// use, say) an error.
fn read_recent(dir: &Path) -> io::Result<Vec<PathBuf>> {
    match read_json(&dir.join(FILE_NAME)) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(Vec::new()),
        list => Ok(list?.unwrap_or_default()),
    }
}

fn same(a: &Path, b: &Path) -> bool {
    nss_model::project::key_of(a) == nss_model::project::key_of(b)
}

/// Moves `project` to the front (deduplicated case-insensitively), keeps at
/// most 10 entries, saves, and returns the new list. A list that can't be read is not saved
/// over.
pub fn push_recent(dir: &Path, project: &Path) -> io::Result<Vec<PathBuf>> {
    let mut list = read_recent(dir)?;
    list.retain(|p| !same(p, project));
    list.insert(0, project.to_path_buf());
    list.truncate(MAX_RECENT);
    write_json(&dir.join(FILE_NAME), &list)?;
    Ok(list)
}

/// Takes `project` out of the saved list and returns the new one.
pub fn remove_recent(dir: &Path, project: &Path) -> io::Result<Vec<PathBuf>> {
    let mut list = read_recent(dir)?;
    list.retain(|p| !same(p, project));
    write_json(&dir.join(FILE_NAME), &list)?;
    Ok(list)
}

/// Whether the app is light or dark; saved in `settings.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    /// What Windows is set to for apps.
    #[default]
    System,
    Light,
    Dark,
}

/// The indent "Format document" uses; saved in `settings.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndentSetting {
    /// The file's own indent unit.
    #[default]
    Detect,
    Tabs,
    Spaces2,
    Spaces4,
}

impl IndentSetting {
    pub const ALL: [IndentSetting; 4] = [
        IndentSetting::Detect,
        IndentSetting::Tabs,
        IndentSetting::Spaces2,
        IndentSetting::Spaces4,
    ];

    pub fn label(self) -> &'static str {
        match self {
            IndentSetting::Detect => "Detect",
            IndentSetting::Tabs => "Tabs",
            IndentSetting::Spaces2 => "2 spaces",
            IndentSetting::Spaces4 => "4 spaces",
        }
    }

    /// The formatter's indent for this choice.
    pub fn indent(self) -> Indent {
        match self {
            IndentSetting::Detect => Indent::Detect,
            IndentSetting::Tabs => Indent::Tabs,
            IndentSetting::Spaces2 => Indent::Spaces(2),
            IndentSetting::Spaces4 => Indent::Spaces(4),
        }
    }
}

const SETTINGS_FILE: &str = "settings.json";

/// Reads one setting; an unknown or mistyped saved value is that setting's default rather than
/// a failure to read the whole file.
fn or_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// The user's saved choices, stored as `settings.json` next to `recent.json`. What an earlier
/// version saved and this one has no use for is skipped.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// A Shell install folder the user picked by hand; tried before the registry.
    pub install_dir: Option<PathBuf>,
    /// The app's own look; the menu in the preview has the situation's.
    #[serde(deserialize_with = "or_default")]
    pub look: Look,
    /// What the preview draws behind the menu.
    #[serde(deserialize_with = "Backdrop::lenient")]
    pub preview_backdrop: Backdrop,
    /// Saving formats the file first (off by default).
    #[serde(deserialize_with = "or_default")]
    pub format_on_save: bool,
    /// The indent formatting uses.
    #[serde(deserialize_with = "or_default")]
    pub indent: IndentSetting,
    /// The window's zoom factor; `None` is 1.
    #[serde(deserialize_with = "or_default")]
    pub zoom: Option<f32>,
    /// The panels' sizes as the user dragged them, by name (`app/panels.rs`).
    #[serde(deserialize_with = "or_default")]
    pub panel_sizes: BTreeMap<String, f32>,
}

/// The saved settings; the defaults when none were saved. A file that can't be read or parsed
/// is an error: saving over it would lose the settings in it.
pub fn read_settings(dir: &Path) -> io::Result<Settings> {
    Ok(read_json(&dir.join(SETTINGS_FILE))?.unwrap_or_default())
}

/// [`read_settings`] for whoever saves them later: damaged ones are kept under another name, and
/// what that says comes with the defaults.
pub(crate) fn open_settings(dir: &Path) -> io::Result<(Settings, Option<String>)> {
    let why = match read_settings(dir) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => e,
        settings => return Ok((settings?, None)),
    };
    let file = dir.join(SETTINGS_FILE);
    let kept = move_aside(&file)?;
    let said = format!(
        "The settings were damaged ({why}) and are back to the defaults; the old file is {}",
        kept.display()
    );
    Ok((Settings::default(), Some(said)))
}

/// [`read_settings`], with the defaults for a file that can't be read.
pub fn load_settings(dir: &Path) -> Settings {
    read_settings(dir).unwrap_or_default()
}

pub fn save_settings(dir: &Path, settings: &Settings) -> io::Result<()> {
    write_json(&dir.join(SETTINGS_FILE), settings)
}
