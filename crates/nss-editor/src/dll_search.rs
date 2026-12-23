//! Where Windows looks for the DLLs the app loads: System32 only.
//!
//! The renderers load some DLLs by bare name (`dxcompiler.dll`, `vulkan-1.dll`), and Windows
//! would look for those and for imported DLLs in the exe's folder too, some also in the current
//! folder, which is the opened file's when Explorer starts the app. A DLL planted there would run
//! inside the app, and as administrator during Apply.

use windows_sys::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
};

/// From now on, DLLs loaded by bare name come from System32 only. Returns whether Windows
/// accepted it.
pub fn system32_only() -> bool {
    // SAFETY: takes a flag value only; no pointers or handles involved.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) != 0 }
}

/// The start of Windows' `IMAGE_LOAD_CONFIG_DIRECTORY64`, up to and including `SecurityCookie`.
#[repr(C, align(8))]
pub struct LoadConfig {
    size: u32,
    before: [u8; 0x4A],
    dependent_load_flags: u16,
    after: [u8; 0x10],
}

const _: () = {
    assert!(std::mem::offset_of!(LoadConfig, dependent_load_flags) == 0x4E);
    assert!(size_of::<LoadConfig>() == 0x60);
};

/// The load configuration for the exe's `_load_config_used`: imported DLLs, which Windows loads
/// before `main`, come from System32 only too.
pub const LOAD_CONFIG: LoadConfig = LoadConfig {
    size: size_of::<LoadConfig>() as u32,
    before: [0; 0x4A],
    dependent_load_flags: LOAD_LIBRARY_SEARCH_SYSTEM32 as u16,
    after: [0; 0x10],
};
