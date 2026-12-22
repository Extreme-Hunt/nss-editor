//! The simulated right-click the preview evaluates against.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DriveKind {
    Fixed,
    Usb,
    Dvd,
    Vhd,
    Removable,
    Remote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackOf {
    Dir,
    Drive,
    Desktop,
    Namespace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    File,
    Dir,
    Drive(DriveKind),
    Back(BackOf),
    Desktop,
    Taskbar,
    RecycleBin,
    Namespace,
    Computer,
    TitleBar,
    Edit,
    Start,
}

impl Target {
    /// The `type=` names that match this target.
    pub fn type_names(&self) -> &'static [&'static str] {
        match self {
            Target::File => &["file"],
            Target::Dir => &["dir", "directory"],
            Target::Drive(DriveKind::Fixed) => &["drive", "root", "fixed"],
            Target::Drive(DriveKind::Usb) => &["drive", "root", "usb"],
            Target::Drive(DriveKind::Dvd) => &["drive", "root", "dvd"],
            Target::Drive(DriveKind::Vhd) => &["drive", "root", "vhd"],
            Target::Drive(DriveKind::Removable) => &["drive", "root", "removable"],
            Target::Drive(DriveKind::Remote) => &["drive", "root", "remote"],
            Target::Back(BackOf::Dir) => &["back", "back.dir", "dir.back"],
            Target::Back(BackOf::Drive) => &["back", "back.drive", "drive.back"],
            Target::Back(BackOf::Desktop) => &["back", "back.desktop", "desktop.back"],
            Target::Back(BackOf::Namespace) => &["back", "back.namespace", "namespace.back"],
            Target::Desktop => &["desktop"],
            Target::Taskbar => &["taskbar"],
            Target::RecycleBin => &["recyclebin"],
            Target::Namespace => &["namespace"],
            Target::Computer => &["computer"],
            Target::TitleBar => &["titlebar"],
            Target::Edit => &["edit"],
            Target::Start => &["start"],
        }
    }
}

/// The keys and mouse buttons held when the menu opened. A right click opened it, so
/// `rbutton` is on unless said otherwise (old saved scenarios have no such field).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keys {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub win: bool,
    pub lbutton: bool,
    pub rbutton: bool,
}

impl Default for Keys {
    fn default() -> Self {
        Keys {
            shift: false,
            ctrl: false,
            alt: false,
            win: false,
            lbutton: false,
            rbutton: true,
        }
    }
}

/// Where Shell installs unless told otherwise.
pub const DEFAULT_INSTALL_DIR: &str = r"C:\Program Files\Nilesoft Shell";

fn is_default_install(dir: &str) -> bool {
    dir == DEFAULT_INSTALL_DIR
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scenario {
    pub name: String,
    pub target: Target,
    /// Selected items; the first is `sel.path`.
    pub paths: Vec<String>,
    pub use_real_paths: bool,
    pub keys: Keys,
    pub dark: bool,
    /// 22631 is Windows 11 23H2; `is11` means build >= 22000.
    pub windows_build: u32,
    pub process: String,
    /// `app.dir`. [`DEFAULT_INSTALL_DIR`] means the scenario does not set one: the editor then
    /// uses the detected install, and it is not saved.
    #[serde(skip_serializing_if = "is_default_install")]
    pub install_dir: String,
}

impl Default for Scenario {
    fn default() -> Self {
        Scenario {
            name: String::new(),
            target: Target::File,
            paths: Vec::new(),
            use_real_paths: false,
            keys: Keys::default(),
            dark: false,
            windows_build: 22631,
            process: "explorer".into(),
            install_dir: DEFAULT_INSTALL_DIR.into(),
        }
    }
}

impl Scenario {
    /// What `sel.count` reports. Plan decision: a background or desktop counts the folder
    /// itself (1); taskbar, start, title bar and edit count 0; otherwise the number of paths.
    pub fn sel_count(&self) -> usize {
        match self.target {
            Target::Back(_) | Target::Desktop => 1,
            Target::Taskbar | Target::Start | Target::TitleBar | Target::Edit => 0,
            _ => self.paths.len(),
        }
    }

    /// What `sel.mode` reports: `none`, `single`, `multi_unique` (all files share one extension,
    /// or all items are dirs) or `multi_single` (several items otherwise).
    pub fn sel_mode(&self) -> &'static str {
        match self.sel_count() {
            0 => "none",
            1 => "single",
            _ => {
                let ext = |p: &String| {
                    let name = p.rsplit(['\\', '/']).next().unwrap_or("");
                    name.rfind('.')
                        .map(|i| name[i..].to_lowercase())
                        .unwrap_or_default()
                };
                let unique = match self.target {
                    Target::File => self.paths.windows(2).all(|w| ext(&w[0]) == ext(&w[1])),
                    Target::Dir => true,
                    _ => false,
                };
                if unique {
                    "multi_unique"
                } else {
                    "multi_single"
                }
            }
        }
    }
}

const DOCUMENTS: &str = r"C:\Users\Public\Documents";

fn builtin(name: &str, target: Target, paths: &[&str]) -> Scenario {
    Scenario {
        name: name.into(),
        target,
        paths: paths.iter().map(|p| p.to_string()).collect(),
        ..Scenario::default()
    }
}

pub fn builtin_scenarios() -> Vec<Scenario> {
    vec![
        builtin(
            "File",
            Target::File,
            &[r"C:\Users\Public\Documents\report.txt"],
        ),
        builtin("Folder", Target::Dir, &[DOCUMENTS]),
        builtin("Folder background", Target::Back(BackOf::Dir), &[DOCUMENTS]),
        builtin(
            "Desktop",
            Target::Back(BackOf::Desktop),
            &[r"C:\Users\Public\Desktop"],
        ),
        builtin("Taskbar", Target::Taskbar, &[]),
    ]
}
