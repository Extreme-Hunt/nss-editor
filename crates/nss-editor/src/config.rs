//! The recent-projects list and the settings, persisted as JSON in the app's config folder.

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
fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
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

/// Writes `value` as JSON next to `path` and renames it over, so a crash never leaves half a
/// file.
pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(value).map_err(io::Error::other)?;
    let tmp = path.with_added_extension(format!("{}.tmp", std::process::id()));
    let result = std::fs::write(&tmp, json).and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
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

/// Where the preview sits relative to the editor; saved in `settings.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreviewPos {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

impl PreviewPos {
    pub const ALL: [PreviewPos; 4] = [
        PreviewPos::Top,
        PreviewPos::Bottom,
        PreviewPos::Left,
        PreviewPos::Right,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PreviewPos::Top => "Above the editor",
            PreviewPos::Bottom => "Below the editor",
            PreviewPos::Left => "Left of the editor",
            PreviewPos::Right => "Right of the editor",
        }
    }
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

impl Look {
    pub const ALL: [Look; 3] = [Look::System, Look::Light, Look::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Look::System => "Same as Windows",
            Look::Light => "Light",
            Look::Dark => "Dark",
        }
    }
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

/// The user's saved choices, stored as `settings.json` next to `recent.json`.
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
    /// Which side of the editor the preview is docked to.
    #[serde(deserialize_with = "or_default")]
    pub preview_pos: PreviewPos,
    /// Whether the text is shown at the start.
    #[serde(deserialize_with = "or_default")]
    pub show_text: bool,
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

/// [`read_settings`], with the defaults for a file that can't be read.
pub fn load_settings(dir: &Path) -> Settings {
    read_settings(dir).unwrap_or_default()
}

pub fn save_settings(dir: &Path, settings: &Settings) -> io::Result<()> {
    write_json(&dir.join(SETTINGS_FILE), settings)
}
