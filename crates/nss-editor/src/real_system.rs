//! The real machine behind the evaluator's `System` trait. Every call is read-only, and every
//! buffer the OS hands back is freed. Network and device paths ([`is_network_path`]) are never
//! queried, and path checks use `GetFileAttributesW`, which opens no handle (opening
//! `\\.\pipe\x` would connect to the pipe).

use nss_eval::{System, Value, is_network_path};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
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

/// A folder under `root` whose name contains `name`, case-insensitively; unreadable is fine.
fn find_package_dir(root: &str, name: &str) -> Option<PathBuf> {
    let needle = name.to_lowercase();
    std::fs::read_dir(root).ok()?.flatten().find_map(|e| {
        let is_match = e
            .file_name()
            .to_string_lossy()
            .to_lowercase()
            .contains(&needle);
        is_match.then(|| e.path())
    })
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

    fn package_path(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return None;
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
}
