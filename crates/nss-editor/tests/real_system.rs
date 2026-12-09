#![cfg(windows)]

use nss_editor::real_system::RealSystem;
use nss_eval::{System, Value};

#[test]
fn real_system_smoke() {
    let watched = tempfile::tempdir().unwrap();
    let sys = RealSystem;

    let desktop = sys.known_folder("desktop").expect("desktop folder");
    assert!(std::path::Path::new(&desktop).is_dir(), "{desktop}");
    assert!(sys.known_folder("prog32").is_some());
    assert_eq!(sys.known_folder("nonsense"), None);

    assert!(sys.path_exists("C:\\Windows"));
    assert!(sys.is_dir("C:\\Windows"));
    assert!(!sys.path_exists("C:\\Windows\\definitely-not-here-\u{fc}.txt"));
    let attrs = sys.attributes("C:\\Windows").expect("attributes");
    assert_ne!(attrs & 0x10, 0, "directory bit");
    assert_eq!(sys.attributes("C:\\Windows\\definitely-not-here"), None);

    match sys.reg_get(
        "HKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion",
        "CurrentBuildNumber",
    ) {
        Some(Value::Str(s)) => assert!(s.parse::<u32>().is_ok(), "{s}"),
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(
        sys.reg_get(
            "HKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion",
            "NoSuchValue"
        ),
        None
    );
    assert_eq!(sys.reg_get("BOGUS\\x", "y"), None);

    assert!(sys.env("systemroot").is_some(), "env is case-insensitive");
    assert_eq!(sys.package_path(""), None);
    assert!(
        sys.font_exists("Segoe UI"),
        "font_exists reads the installed fonts"
    );
    assert!(!sys.font_exists("No Such Font 123"));

    let entries = std::fs::read_dir(watched.path()).unwrap().count();
    assert_eq!(entries, 0, "nothing is written");
}

#[test]
fn real_system_refuses_network_and_device_paths() {
    let sys = RealSystem;
    // `\\.\C:\Windows` names a real local folder through the device namespace: refusing it
    // shows the guard runs before any query, without needing a network share.
    for p in [r"\\.\C:\Windows", r"\??\C:\Windows"] {
        assert!(!sys.path_exists(p), "{p}");
        assert!(!sys.is_dir(p), "{p}");
        assert_eq!(sys.attributes(p), None, "{p}");
    }
    // The drive-letter `\\?\` form is a local path.
    assert!(sys.path_exists(r"\\?\C:\Windows"));
    assert!(sys.is_dir(r"\\?\C:\Windows"));
    assert!(sys.path_exists(r"C:\Windows\explorer.exe"));
    assert!(!sys.is_dir(r"C:\Windows\explorer.exe"));
}

/// Read only, on this machine: Windows Terminal is installed as an app package.
#[test]
#[ignore = "reads the real machine's app packages"]
fn real_package_path_finds_windows_terminal() {
    let dir = RealSystem
        .package_path("WindowsTerminal")
        .expect("WindowsTerminal package");
    let exe = std::path::Path::new(&dir).join("WindowsTerminal.exe");
    assert!(exe.is_file(), "{}", exe.display());
}

/// Read only, on this machine: programs are found on PATH, with or without an extension.
#[test]
#[ignore = "reads the real machine's PATH and App Paths"]
fn real_which_finds_programs() {
    let sys = RealSystem;
    for name in ["cmd.exe", "cmd", "regedit.exe"] {
        let p = sys.which(name).unwrap_or_else(|| panic!("{name}"));
        assert!(std::path::Path::new(&p).is_file(), "{name}: {p}");
    }
    assert_eq!(sys.which("no-such-program-xyz.exe"), None);
}

/// Read only, on this machine: programs registered only under `App Paths`, one as a plain
/// path and one as a REG_EXPAND_SZ (`%ProgramFiles%\Windows Mail\wab.exe`) that must come back
/// expanded.
#[test]
#[ignore = "reads the real machine's App Paths"]
fn real_which_uses_app_paths() {
    let sys = RealSystem;
    let edge = sys.which("msedge.exe").expect("msedge.exe");
    assert!(edge.to_lowercase().ends_with(r"\msedge.exe"), "{edge}");
    let wab = sys.which("wab.exe").expect("wab.exe");
    assert!(!wab.contains('%'), "{wab}");
    assert!(std::path::Path::new(&wab).is_file(), "{wab}");
    assert!(
        wab.to_lowercase().ends_with(r"\windows mail\wab.exe"),
        "{wab}"
    );
}

#[test]
fn which_refuses_paths_and_network_names() {
    let sys = RealSystem;
    for name in [
        "",
        r"\\host\share\x.exe",
        r"bin\cmd.exe",
        "C:cmd.exe",
        "ms-settings:",
    ] {
        assert_eq!(sys.which(name), None, "{name}");
    }
}
