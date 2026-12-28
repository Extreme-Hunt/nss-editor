//! The real machine behind the evaluator's `System` trait. Every call is read-only, and every
//! buffer the OS hands back is freed. Network and device paths, mapped drives and links to them
//! included, are never queried ([`safe_to_read`]), and path checks use `GetFileAttributesW`, which
//! opens no handle (opening `\\.\pipe\x` would connect to the pipe).

use nss_eval::{System, Value, is_network_path};
use nss_model::links::{drive_type, leads_to_share};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
};
use windows_sys::Win32::Storage::Packaging::Appx::{
    GetPackagePathByFullName, GetPackagesByPackageFamily,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_READ,
    REG_DWORD, REG_QWORD, RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_QWORD, RRF_RT_REG_SZ,
    RegCloseKey, RegGetValueW, RegOpenKeyExW, RegQueryValueExW,
};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData,
    FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_ProgramData,
    FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_RoamingAppData, FOLDERID_SendTo,
    FOLDERID_StartMenu, FOLDERID_System, FOLDERID_SystemX86, FOLDERID_Templates,
    FOLDERID_UserProfiles, FOLDERID_Videos, FOLDERID_Windows, KF_FLAG_DONT_VERIFY,
    SHGetKnownFolderPath,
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

/// The hive and subkey `key` names, read as Shell does: `HKCU\X`, `HKCU:\X`, long hive names, and
/// HKCU when no hive is given. `None` without a subkey.
fn reg_key(key: &str) -> Option<(HKEY, Vec<u16>)> {
    const HIVES: [(&str, HKEY); 8] = [
        ("HKCR", HKEY_CLASSES_ROOT),
        ("HKEY_CLASSES_ROOT", HKEY_CLASSES_ROOT),
        ("HKCU", HKEY_CURRENT_USER),
        ("HKEY_CURRENT_USER", HKEY_CURRENT_USER),
        ("HKLM", HKEY_LOCAL_MACHINE),
        ("HKEY_LOCAL_MACHINE", HKEY_LOCAL_MACHINE),
        ("HKU", HKEY_USERS),
        ("HKEY_USERS", HKEY_USERS),
    ];
    let key = key.trim().trim_matches('\\');
    let (hive, sub) = HIVES
        .iter()
        .find(|(name, _)| {
            key.get(..name.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(name))
        })
        .map_or((HKEY_CURRENT_USER, key), |(name, hive)| {
            (*hive, key[name.len()..].trim())
        });
    let sub = sub.strip_prefix(':').unwrap_or(sub).trim_matches('\\');
    if sub.is_empty() {
        return None;
    }
    Some((hive, wide(sub)?))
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
        safe_to_read(p).then(|| attributes(p)).flatten()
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

    fn is_remote(&self, p: &str) -> bool {
        place_of(p, drive_type) == Place::Remote
    }

    fn reg_exists(&self, key: &str, value: Option<&str>) -> bool {
        let Some((hive, sub)) = reg_key(key) else {
            return false;
        };
        let name = match value.map(wide) {
            Some(None) => return false,
            Some(name) => name,
            None => None,
        };
        let mut handle: HKEY = null_mut();
        // SAFETY: `sub` is NUL-terminated and outlives the call; `handle` is a valid out pointer.
        if unsafe { RegOpenKeyExW(hive, sub.as_ptr(), 0, KEY_READ, &mut handle) } != ERROR_SUCCESS {
            return false;
        }
        let found = name.is_none_or(|n| {
            // SAFETY: `handle` is open and `n` NUL-terminated; null out pointers only ask whether
            // the value exists.
            let status = unsafe {
                RegQueryValueExW(
                    handle,
                    n.as_ptr(),
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            status == ERROR_SUCCESS
        });
        // SAFETY: `handle` was opened above and is closed exactly once.
        unsafe { RegCloseKey(handle) };
        found
    }

    /// Texts and 32- and 64-bit numbers. Other types (binary, multi-string) give nothing, as
    /// Shell's `reg.get` does.
    fn reg_get(&self, key: &str, value: &str) -> Option<Value> {
        let (hkey, sub) = reg_key(key)?;
        let name = if value.is_empty() {
            None
        } else {
            Some(wide(value)?)
        };
        let name_ptr = name.as_ref().map_or(null(), |n| n.as_ptr());
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_RT_REG_DWORD | RRF_RT_REG_QWORD;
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
            // Room for a number at least, and a NUL.
            let mut buf = vec![0u16; (size as usize).div_ceil(2).max(4) + 1];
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
                let number = |units: usize| {
                    let bits = (0..units).fold(0u64, |n, i| n | u64::from(buf[i]) << (16 * i));
                    Value::Number(bits as f64)
                };
                return Some(if kind == REG_DWORD {
                    number(2)
                } else if kind == REG_QWORD {
                    number(4)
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

    /// Only the path is asked for: checking that the folder is there could wait for a share.
    fn known_folder(&self, name: &str) -> Option<String> {
        if name == "temp" {
            return std::env::var("TEMP").ok();
        }
        let id = known_folder_id(name)?;
        let mut out: *mut u16 = null_mut();
        // SAFETY: `id` is a static GUID and `out` a valid out pointer; a null token means the
        // current user.
        let hr =
            unsafe { SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut out) };
        let path = (hr >= 0 && !out.is_null()).then(|| {
            // SAFETY: on success the shell returned a NUL-terminated string.
            unsafe { from_wide_ptr(out) }
        });
        // SAFETY: the shell allocates `out` with CoTaskMemAlloc, even on failure; null is allowed.
        unsafe { CoTaskMemFree(out.cast()) };
        path
    }

    /// Programs found are kept for the session ([`FoundPrograms`]).
    fn which(&self, name: &str) -> Option<String> {
        static FOUND: OnceLock<FoundPrograms> = OnceLock::new();
        FOUND.get_or_init(Default::default).get(name, || {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
            find_program(name, &path, &exts)
        })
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

/// Where a path leads, by its form and its drive's type alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Local,
    /// There is no such drive, so nothing exists there.
    NoDrive,
    /// A share, a mapped drive or a device: a disconnected one would stall for the SMB timeout.
    Remote,
}

/// The place of `path` (a relative one is taken from the current folder). `drive_type` gives the
/// `GetDriveTypeW` answer for a drive letter; the disk and the network are not touched.
pub fn place_of(path: &str, drive_type: impl Fn(u8) -> u32) -> Place {
    if is_network_path(path) {
        return Place::Remote;
    }
    let Ok(full) = std::path::absolute(path) else {
        return Place::NoDrive;
    };
    let full = full.to_string_lossy();
    let local = full.strip_prefix(r"\\?\").unwrap_or(&full);
    match local.as_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => match drive_type(*letter) {
            DRIVE_NO_ROOT_DIR => Place::NoDrive,
            DRIVE_UNKNOWN | DRIVE_REMOTE => Place::Remote,
            _ => Place::Local,
        },
        _ => Place::Remote,
    }
}

fn is_local(path: &str) -> bool {
    place_of(path, drive_type) == Place::Local
}

/// Whether the UI thread may open or query `path`, which a project names: it is on a local drive
/// that exists, and no link on the way leads elsewhere.
pub fn safe_to_read(path: &str) -> bool {
    is_local(path) && !leads_to_share(None, Path::new(path))
}

fn attributes(path: &str) -> Option<u32> {
    let w = wide(path)?;
    // SAFETY: `w` is a NUL-terminated UTF-16 string that outlives the call; the call only reads.
    let a = unsafe { GetFileAttributesW(w.as_ptr()) };
    (a != INVALID_FILE_ATTRIBUTES).then_some(a)
}

/// `path` when it is absolute and names an existing file (not a folder) on a local drive. Only for
/// the machine's own lists of programs, whose links are not looked at: there are many to try.
fn local_file(path: &str) -> Option<String> {
    let absolute = path.as_bytes().get(1) == Some(&b':');
    (absolute
        && is_local(path)
        && attributes(path).is_some_and(|a| a & FILE_ATTRIBUTE_DIRECTORY == 0))
    .then(|| path.to_string())
}

/// The programs found so far, by lowercase name. A hit is used while its file is still there; a
/// miss is asked again next time, so a program installed or removed while the editor runs is
/// noticed on the next build.
#[derive(Default)]
pub struct FoundPrograms(Mutex<HashMap<String, String>>);

impl FoundPrograms {
    pub fn get(&self, name: &str, find: impl FnOnce() -> Option<String>) -> Option<String> {
        let key = name.to_lowercase();
        let known = self.0.lock().ok().and_then(|c| c.get(&key).cloned());
        if let Some(hit) = known.and_then(|p| local_file(&p)) {
            return Some(hit);
        }
        let found = find()?;
        if let Ok(mut c) = self.0.lock() {
            c.insert(key, found.clone());
        }
        Some(found)
    }
}

/// [`System::which`] without the cache: the folders of `path`, then the `App Paths` keys (HKCU,
/// HKLM). A name is tried as given when it has an extension, then with each of `exts`
/// (`python3.11` is `python3.11.exe`). Only a plain file name is looked up; network folders are
/// skipped.
pub fn find_program(name: &str, path: &OsStr, exts: &str) -> Option<String> {
    if name.trim().is_empty() || name.contains(['\\', '/', ':', '\0']) {
        return None;
    }
    let as_given = Path::new(name).extension().map(|_| name.to_string());
    let with_ext = exts
        .split(';')
        .filter(|e| e.starts_with('.'))
        .map(|e| format!("{name}{e}"));
    let names: Vec<String> = as_given.clone().into_iter().chain(with_ext).collect();
    for dir in std::env::split_paths(path) {
        let dir = dir.to_string_lossy();
        if !is_local(&dir) {
            continue;
        }
        let dir = dir.trim_end_matches(['\\', '/']);
        if let Some(hit) = names
            .iter()
            .find_map(|n| local_file(&format!(r"{dir}\{n}")))
        {
            return Some(hit);
        }
    }
    let keys: Vec<String> = as_given
        .into_iter()
        .chain([format!("{name}.exe")])
        .collect();
    ["HKCU", "HKLM"]
        .iter()
        .flat_map(|hive| keys.iter().map(move |k| (hive, k)))
        .find_map(|(hive, k)| {
            let key = format!(r"{hive}\Software\Microsoft\Windows\CurrentVersion\App Paths\{k}");
            match RealSystem.reg_get(&key, "") {
                Some(Value::Str(target)) => local_file(target.trim().trim_matches('"')),
                _ => None,
            }
        })
}
