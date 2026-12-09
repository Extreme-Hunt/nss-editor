//! The real machine behind the evaluator's `System` trait. Every call is read-only, and every
//! buffer the OS hands back is freed. Network and device paths ([`is_network_path`]) are never
//! queried, and path checks use `GetFileAttributesW`, which opens no handle (opening
//! `\\.\pipe\x` would connect to the pipe).

use nss_eval::{System, Value, is_network_path};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, GetDriveTypeW, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
};
use windows_sys::Win32::Storage::Packaging::Appx::{
    GetPackagePathByFullName, GetPackagesByPackageFamily,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_CONFIG, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    HKEY_USERS, RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData,
    FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_ProgramData,
    FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_RoamingAppData, FOLDERID_SendTo,
    FOLDERID_StartMenu, FOLDERID_System, FOLDERID_SystemX86, FOLDERID_Templates,
    FOLDERID_UserProfiles, FOLDERID_Videos, FOLDERID_Windows, SHGetKnownFolderPath,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETDESKWALLPAPER, SystemParametersInfoW};
use windows_sys::core::GUID;

pub struct RealSystem;

fn wide(s: &str) -> Option<Vec<u16>> {
    if s.contains('\0') {
        return None;
    }
    Some(s.encode_utf16().chain(Some(0)).collect())
}

/// The text of a NUL-terminated UTF-16 string.
///
/// # Safety
/// `p` must point to a valid NUL-terminated UTF-16 string.
unsafe fn from_wide_ptr(p: *const u16) -> String {
    let mut len = 0;
    // SAFETY: the caller guarantees the string is NUL-terminated, so every read is in bounds.
    while unsafe { *p.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` elements were just read.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
}

fn known_folder_id(name: &str) -> Option<&'static GUID> {
    Some(match name {
        "root" | "dir" => &FOLDERID_Windows,
        "bin" | "bin64" => &FOLDERID_System,
        "bin32" => &FOLDERID_SystemX86,
        "prog" => &FOLDERID_ProgramFiles,
        "prog32" => &FOLDERID_ProgramFilesX86,
        "programdata" => &FOLDERID_ProgramData,
        "users" => &FOLDERID_UserProfiles,
        "templates" => &FOLDERID_Templates,
        "home" | "profile" => &FOLDERID_Profile,
        "desktop" => &FOLDERID_Desktop,
        "documents" => &FOLDERID_Documents,
        "downloads" => &FOLDERID_Downloads,
        "pictures" => &FOLDERID_Pictures,
        "music" => &FOLDERID_Music,
        "videos" => &FOLDERID_Videos,
        "appdata" => &FOLDERID_RoamingAppData,
        "localappdata" => &FOLDERID_LocalAppData,
        "sendto" => &FOLDERID_SendTo,
        "startmenu" => &FOLDERID_StartMenu,
        _ => return None,
    })
}

fn hive(name: &str) -> Option<HKEY> {
    Some(match name.to_ascii_uppercase().as_str() {
        "HKLM" | "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
        "HKCU" | "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
        "HKCR" | "HKEY_CLASSES_ROOT" => HKEY_CLASSES_ROOT,
        "HKU" | "HKEY_USERS" => HKEY_USERS,
        "HKCC" | "HKEY_CURRENT_CONFIG" => HKEY_CURRENT_CONFIG,
        _ => return None,
    })
}

/// A folder under `root` named after the package `name`, case-insensitively; unreadable is fine.
/// An exact package name (`<name>_…` or `<publisher>.<name>_…`) wins over one that only contains
/// `name`, so `WindowsTerminal` finds `Microsoft.WindowsTerminal_…`, not
/// `Microsoft.WindowsTerminalPreview_…`.
fn find_package_dir(root: &str, name: &str) -> Option<PathBuf> {
    let needle = name.to_lowercase();
    let exact_start = format!("{needle}_");
    let exact_part = format!(".{needle}_");
    let mut partial = None;
    for e in std::fs::read_dir(root).ok()?.flatten() {
        let folder = e.file_name().to_string_lossy().to_lowercase();
        if folder.starts_with(&exact_start) || folder.contains(&exact_part) {
            return Some(e.path());
        }
        if partial.is_none() && folder.contains(&needle) {
            partial = Some(e.path());
        }
    }
    partial
}

/// The install folder of the first package of `family` installed for the current user, through
/// `GetPackagesByPackageFamily` and `GetPackagePathByFullName` (both read only).
fn family_install_dir(family: &str) -> Option<String> {
    let family = wide(family)?;
    // The list can grow between the size query and the read, so retry a few times.
    for _ in 0..3 {
        let (mut count, mut len) = (0u32, 0u32);
        // SAFETY: null buffers with zero sizes only ask for the sizes.
        let status = unsafe {
            GetPackagesByPackageFamily(
                family.as_ptr(),
                &mut count,
                null_mut(),
                &mut len,
                null_mut(),
            )
        };
        if status != ERROR_INSUFFICIENT_BUFFER || count == 0 {
            return None;
        }
        let mut names: Vec<*mut u16> = vec![null_mut(); count as usize];
        let mut buf = vec![0u16; len as usize];
        // SAFETY: `names` holds `count` pointers and `buf` holds `len` characters, as the call
        // was told; the call writes the names into `buf` and points `names` into it.
        let status = unsafe {
            GetPackagesByPackageFamily(
                family.as_ptr(),
                &mut count,
                names.as_mut_ptr(),
                &mut len,
                buf.as_mut_ptr(),
            )
        };
        if status == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if status != ERROR_SUCCESS {
            return None;
        }
        let base = buf.as_ptr() as usize;
        return names
            .iter()
            .take(count as usize)
            .filter_map(|&p| {
                // Read each name from `buf` by offset, so nothing outside it is touched.
                let start = (p as usize).checked_sub(base)? / 2;
                let rest = buf.get(start..)?;
                let end = rest.iter().position(|&c| c == 0)?;
                Some(String::from_utf16_lossy(&rest[..end]))
            })
            .find_map(|full| package_install_dir(&full));
    }
    None
}

/// The install folder of a package by its full name.
fn package_install_dir(full_name: &str) -> Option<String> {
    let full = wide(full_name)?;
    let mut len = 0u32;
    // SAFETY: a null buffer with a zero length only asks for the length.
    let status = unsafe { GetPackagePathByFullName(full.as_ptr(), &mut len, null_mut()) };
    if status != ERROR_INSUFFICIENT_BUFFER {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` holds `len` characters, as the call is told.
    let status = unsafe { GetPackagePathByFullName(full.as_ptr(), &mut len, buf.as_mut_ptr()) };
    if status != ERROR_SUCCESS {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    (end > 0).then(|| String::from_utf16_lossy(&buf[..end]))
}

impl System for RealSystem {
    fn path_exists(&self, p: &str) -> bool {
        self.attributes(p).is_some()
    }

    fn is_dir(&self, p: &str) -> bool {
        self.attributes(p)
            .is_some_and(|a| a & FILE_ATTRIBUTE_DIRECTORY != 0)
    }

    fn attributes(&self, p: &str) -> Option<u32> {
        if p.is_empty() || is_network_path(p) {
            return None;
        }
        let w = wide(p)?;
        // SAFETY: `w` is a NUL-terminated UTF-16 string that outlives the call; the call only reads.
        let a = unsafe { GetFileAttributesW(w.as_ptr()) };
        (a != INVALID_FILE_ATTRIBUTES).then_some(a)
    }

    /// The install folder of an app package. `name` is a family name or part of one
    /// (`"WindowsTerminal"`): the folders under `%LOCALAPPDATA%\Packages` are named after the
    /// families, so the first that contains `name` gives the family. The AppModel API then gives
    /// the real install folder. Without it, the first matching folder under `WindowsApps` or
    /// `Packages`, as before.
    fn package_path(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return None;
        }
        if let Some(dir) = family_install_dir(name) {
            return Some(dir);
        }
        let family = std::env::var("LOCALAPPDATA")
            .ok()
            .and_then(|local| find_package_dir(&format!(r"{local}\Packages"), name))
            .and_then(|dir| dir.file_name().map(|n| n.to_string_lossy().to_string()));
        if let Some(dir) = family.as_deref().and_then(family_install_dir) {
            return Some(dir);
        }
        let program_files = std::env::var("ProgramFiles").ok()?;
        let apps = format!(r"{program_files}\WindowsApps");
        if let Some(dir) = find_package_dir(&apps, name) {
            return dir
                .file_name()
                .map(|n| format!(r"{apps}\{}", n.to_string_lossy()));
        }
        let local = std::env::var("LOCALAPPDATA").ok()?;
        find_package_dir(&format!(r"{local}\Packages"), name).map(|p| p.display().to_string())
    }

    fn reg_get(&self, key: &str, value: &str) -> Option<Value> {
        let (root, sub) = key.split_once('\\').unwrap_or((key, ""));
        let hkey = hive(root)?;
        let sub = wide(sub)?;
        let name = if value.is_empty() {
            None
        } else {
            Some(wide(value)?)
        };
        let name_ptr = name.as_ref().map_or(null(), |n| n.as_ptr());
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_RT_REG_DWORD;
        let mut size: u32 = 0;
        // SAFETY: all pointers are valid for the call; a null data pointer only asks for the size.
        let mut status = unsafe {
            RegGetValueW(
                hkey,
                sub.as_ptr(),
                name_ptr,
                flags,
                null_mut(),
                null_mut(),
                &mut size,
            )
        };
        // The value can grow between the size query and the read, so retry a few times.
        for _ in 0..3 {
            if status != ERROR_SUCCESS && status != ERROR_MORE_DATA {
                return None;
            }
            let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
            let mut cap = (buf.len() * 2) as u32;
            let mut kind: u32 = 0;
            // SAFETY: `buf` has `cap` writable bytes; the other pointers are valid for the call.
            status = unsafe {
                RegGetValueW(
                    hkey,
                    sub.as_ptr(),
                    name_ptr,
                    flags,
                    &mut kind,
                    buf.as_mut_ptr().cast(),
                    &mut cap,
                )
            };
            if status == ERROR_SUCCESS {
                return Some(if kind == 4 {
                    // REG_DWORD
                    Value::Number(f64::from(u32::from(buf[0]) | u32::from(buf[1]) << 16))
                } else {
                    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    Value::Str(String::from_utf16_lossy(&buf[..end]))
                });
            }
            size = cap;
        }
        None
    }

    /// Whether the font family is installed, from the process-wide [`FontIndex`](crate::fonts::FontIndex).
    ///
    /// The first call builds that index, which reads hundreds of font files and blocks for a
    /// long time on a cold disk. Callers must warm it with `FontIndex::scan()` from a background
    /// thread at startup so this never runs on the UI thread first.
    fn font_exists(&self, family: &str) -> bool {
        crate::fonts::FontIndex::scan().find(family).is_some()
    }

    fn env(&self, name: &str) -> Option<String> {
        if name.is_empty() || name.contains(['=', '\0']) {
            return None;
        }
        std::env::var(name).ok()
    }

    fn known_folder(&self, name: &str) -> Option<String> {
        if name == "temp" {
            return std::env::var("TEMP").ok();
        }
        let id = known_folder_id(name)?;
        let mut out: *mut u16 = null_mut();
        // SAFETY: `id` is a static GUID and `out` a valid out pointer; a null token means the
        // current user.
        let hr = unsafe { SHGetKnownFolderPath(id, 0, null_mut(), &mut out) };
        let path = (hr >= 0 && !out.is_null()).then(|| {
            // SAFETY: on success the shell returned a NUL-terminated string.
            unsafe { from_wide_ptr(out) }
        });
        // SAFETY: the shell allocates `out` with CoTaskMemAlloc, even on failure; null is allowed.
        unsafe { CoTaskMemFree(out.cast()) };
        path
    }

    /// Programs found are kept for the session; a miss is asked again next time, so a program
    /// installed while the editor runs is found on the next build.
    fn which(&self, name: &str) -> Option<String> {
        static FOUND: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
        let cache = FOUND.get_or_init(Default::default);
        let key = name.to_lowercase();
        if let Some(hit) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
            return Some(hit);
        }
        let found = self.find_program(name)?;
        if let Ok(mut c) = cache.lock() {
            c.insert(key, found.clone());
        }
        Some(found)
    }

    /// `SPI_GETDESKWALLPAPER` (a get: nothing is changed). An empty answer (a solid-colour
    /// desktop) is `None`.
    fn desktop_wallpaper(&self) -> Option<String> {
        let mut buf = [0u16; 1024];
        // SAFETY: `buf` is a writable buffer of the length passed as `uiparam`; the call writes a
        // NUL-terminated path of at most that many characters into it and reads nothing else.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETDESKWALLPAPER,
                buf.len() as u32,
                buf.as_mut_ptr().cast(),
                0,
            )
        };
        if ok == 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let path = String::from_utf16_lossy(&buf[..len]);
        (!path.trim().is_empty()).then_some(path)
    }
}

/// `GetDriveTypeW` answers (WindowsProgramming constants, not worth a feature for three).
const DRIVE_UNKNOWN: u32 = 0;
const DRIVE_NO_ROOT_DIR: u32 = 1;
const DRIVE_REMOTE: u32 = 4;

/// True when `path` starts with a drive letter whose drive is not a network share and exists:
/// a disconnected mapped drive would stall every query for the SMB timeout.
fn on_local_drive(path: &str) -> bool {
    let b = path.as_bytes();
    if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
        return false;
    }
    let root = [u16::from(b[0]), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: `root` is a NUL-terminated UTF-16 string that outlives the call; the call only
    // reads it and looks up the drive's type.
    let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
    !matches!(kind, DRIVE_UNKNOWN | DRIVE_NO_ROOT_DIR | DRIVE_REMOTE)
}

impl RealSystem {
    /// `path` when it names an existing file (not a folder) on a local drive.
    fn local_file(&self, path: &str) -> Option<String> {
        if !on_local_drive(path) {
            return None;
        }
        self.attributes(path)
            .is_some_and(|a| a & FILE_ATTRIBUTE_DIRECTORY == 0)
            .then(|| path.to_string())
    }

    /// [`System::which`] without the cache: the `PATH` folders with the `PATHEXT` extensions
    /// (or the name as given when it has an extension), then the `App Paths` keys (HKCU, HKLM).
    /// Only a plain file name is looked up; network folders on `PATH` are skipped.
    fn find_program(&self, name: &str) -> Option<String> {
        if name.trim().is_empty() || name.contains(['\\', '/', ':', '\0']) {
            return None;
        }
        let names: Vec<String> = if Path::new(name).extension().is_some() {
            vec![name.to_string()]
        } else {
            let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
            exts.split(';')
                .filter(|e| e.starts_with('.'))
                .map(|e| format!("{name}{e}"))
                .collect()
        };
        let path = std::env::var_os("PATH").unwrap_or_default();
        for dir in std::env::split_paths(&path) {
            let dir = dir.to_string_lossy();
            // Each folder's drive is checked before its files are (`local_file`).
            if dir.is_empty() || is_network_path(&dir) || !on_local_drive(&dir) {
                continue;
            }
            let dir = dir.trim_end_matches(['\\', '/']);
            if let Some(hit) = names
                .iter()
                .find_map(|n| self.local_file(&format!(r"{dir}\{n}")))
            {
                return Some(hit);
            }
        }
        let key_name = if Path::new(name).extension().is_some() {
            name.to_string()
        } else {
            format!("{name}.exe")
        };
        ["HKCU", "HKLM"].iter().find_map(|hive| {
            let key =
                format!(r"{hive}\Software\Microsoft\Windows\CurrentVersion\App Paths\{key_name}");
            let Some(Value::Str(target)) = self.reg_get(&key, "") else {
                return None;
            };
            self.local_file(target.trim().trim_matches('"'))
        })
    }
}
