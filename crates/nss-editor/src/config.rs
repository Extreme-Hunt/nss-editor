//! The recent-projects list and the settings, persisted as JSON in the app's config folder.

use nss_model::format::Indent;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

pub use crate::ui::backdrop::Backdrop;

const MAX_RECENT: usize = 10;
const FILE_NAME: &str = "recent.json";

/// `%APPDATA%\nss-editor`, or None when `%APPDATA%` is unset.
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("nss-editor"))
}

/// `%LOCALAPPDATA%\nss-editor`: the link history, relink plans and backups. None when
/// `%LOCALAPPDATA%` is unset.
pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join("nss-editor"))
}

/// The saved list, most recent first. A missing or corrupt file is an empty list.
pub fn load_recent(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(dir.join(FILE_NAME))
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<PathBuf>>(&s).ok())
        .unwrap_or_default()
}

fn same(a: &Path, b: &Path) -> bool {
    nss_model::project::key_of(a) == nss_model::project::key_of(b)
}

/// Moves `project` to the front (deduplicated case-insensitively), keeps at
/// most 10 entries, saves, and returns the new list.
pub fn push_recent(dir: &Path, project: &Path) -> io::Result<Vec<PathBuf>> {
    let mut list = load_recent(dir);
    list.retain(|p| !same(p, project));
    list.insert(0, project.to_path_buf());
    list.truncate(MAX_RECENT);
    std::fs::create_dir_all(dir)?;
    let json = serde_json::to_string_pretty(&list).map_err(io::Error::other)?;
    std::fs::write(dir.join(FILE_NAME), json)?;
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

    /// An unknown saved value is the default rather than a failure to read the settings.
    fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<PreviewPos, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Ok(serde_json::from_value(value).unwrap_or_default())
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

    /// An unknown saved value is the default rather than a failure to read the settings.
    fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<IndentSetting, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Ok(serde_json::from_value(value).unwrap_or_default())
    }
}

const SETTINGS_FILE: &str = "settings.json";

/// The user's saved choices, stored as `settings.json` next to `recent.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// A Shell install folder the user picked by hand; tried before the registry.
    pub install_dir: Option<PathBuf>,
    /// What the preview draws behind the menu.
    #[serde(deserialize_with = "Backdrop::lenient")]
    pub preview_backdrop: Backdrop,
    /// Which side of the editor the preview is docked to.
    #[serde(deserialize_with = "PreviewPos::lenient")]
    pub preview_pos: PreviewPos,
    /// Saving formats the file first (off by default).
    pub format_on_save: bool,
    /// The indent formatting uses.
    #[serde(deserialize_with = "IndentSetting::lenient")]
    pub indent: IndentSetting,
}

/// The saved settings. A missing or corrupt file gives the defaults.
pub fn load_settings(dir: &Path) -> Settings {
    std::fs::read_to_string(dir.join(SETTINGS_FILE))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_settings(dir: &Path, settings: &Settings) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let json = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
    std::fs::write(dir.join(SETTINGS_FILE), json)
}
