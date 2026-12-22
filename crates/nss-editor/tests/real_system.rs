#![cfg(windows)]

use nss_editor::real_system::{FoundPrograms, Place, RealSystem, find_program, place_of};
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

#[test]
fn mapped_drives_are_remote_without_a_query() {
    // Z: is a mapped share, Q: is not there, everything else is a local disk.
    let drive = |letter: u8| match letter {
        b'Z' | b'z' => 4,
        b'Q' => 1,
        b'U' => 0,
        _ => 3,
    };
    for (path, want) in [
        (r"C:\x.ico", Place::Local),
        (r"\\?\C:\x.ico", Place::Local),
        (r"Z:\x.ico", Place::Remote),
        (r"z:/x.ico", Place::Remote),
        ("Z:x.ico", Place::Remote),
        (r"\\?\Z:\x.ico", Place::Remote),
        (r"U:\x.ico", Place::Remote),
        (r"Q:\x.ico", Place::NoDrive),
        (r"\\host\share\x.ico", Place::Remote),
        (r"\\.\pipe\x", Place::Remote),
        ("NUL", Place::Remote),
        ("", Place::NoDrive),
    ] {
        assert_eq!(place_of(path, drive), want, "{path}");
    }
    // A relative path is on the current folder's drive.
    assert_eq!(place_of(r"a\b.ico", |_| 4), Place::Remote);
    assert_eq!(place_of(r"\b.ico", |_| 3), Place::Local);
}

/// Read only: keys and values every Windows has.
#[test]
fn registry_keys_and_values_of_any_type_exist() {
    let sys = RealSystem;
    let nt = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    // A key without a default value.
    assert_eq!(sys.reg_get(nt, ""), None);
    assert!(sys.reg_exists(nt, None));
    assert!(sys.reg_exists(&nt.replace("HKLM", "hkey_local_machine"), None));
    assert!(sys.reg_exists(&nt.replace("HKLM", "HKLM:"), None));
    assert!(sys.reg_exists(nt, Some("CurrentBuildNumber")));
    // REG_BINARY: it exists, and has no value `reg.get` can give.
    assert!(sys.reg_exists(nt, Some("DigitalProductId")));
    assert_eq!(sys.reg_get(nt, "DigitalProductId"), None);
    // REG_QWORD.
    match sys.reg_get(nt, "InstallTime") {
        Some(Value::Number(n)) => assert!(n > 1e17, "{n}"),
        other => panic!("unexpected {other:?}"),
    }
    // No hive is HKCU.
    assert!(sys.reg_exists(r"Software\Microsoft", None));
    for (key, value) in [
        (r"HKLM\SOFTWARE\No Such Key", None),
        ("HKLM", None),
        ("", None),
        (nt, Some("NoSuchValue")),
    ] {
        assert!(!sys.reg_exists(key, value), "{key} {value:?}");
    }
}

#[test]
fn programs_with_dots_in_the_name_get_an_extension() {
    let td = tempfile::tempdir().unwrap();
    let touch = |n: &str| std::fs::write(td.path().join(n), "").unwrap();
    touch("nss-test3.11.exe");
    touch("nss-plain");
    let find = |n: &str| find_program(n, td.path().as_os_str(), ".COM;.EXE");
    let hit = |n: &str| Some(td.path().join(n).to_string_lossy().to_string());
    assert_eq!(find("nss-test3.11"), hit("nss-test3.11.EXE"));
    assert_eq!(find("nss-test3.11.exe"), hit("nss-test3.11.exe"));
    // Windows does not run a file without an extension.
    assert_eq!(find("nss-plain"), None);
}

#[test]
fn a_removed_program_is_not_remembered() {
    let td = tempfile::tempdir().unwrap();
    let exe = td.path().join("tool.exe");
    std::fs::write(&exe, "").unwrap();
    let path = exe.to_string_lossy().to_string();
    let found = FoundPrograms::default();
    assert_eq!(found.get("Tool", || Some(path.clone())), Some(path.clone()));
    assert_eq!(found.get("tool", || panic!("it is known")), Some(path));
    std::fs::remove_file(&exe).unwrap();
    assert_eq!(found.get("tool", || None), None);
}

/// A 16 px icon with 24-bit colour: it has no alpha, so transparency is in its AND mask.
#[test]
fn an_icon_without_alpha_uses_its_mask() {
    let (w, h) = (16usize, 16usize);
    let mut image = Vec::new();
    // BITMAPINFOHEADER; the height counts colour and mask.
    for v in [
        40u32,
        w as u32,
        2 * h as u32,
        1 | 24 << 16,
        0,
        0,
        0,
        0,
        0,
        0,
    ] {
        image.extend(v.to_le_bytes());
    }
    // Red (BGR), 48 bytes a row; then the mask, 4 bytes a row, left half transparent.
    image.extend([0, 0, 255].repeat(w * h));
    image.extend([0xFF, 0, 0, 0].repeat(h));
    let mut ico = vec![0, 0, 1, 0, 1, 0, w as u8, h as u8, 0, 0, 1, 0, 24, 0];
    ico.extend((image.len() as u32).to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    ico.extend(image);
    let td = tempfile::tempdir().unwrap();
    let file = td.path().join("masked.ico");
    std::fs::write(&file, ico).unwrap();

    let bmp = nss_editor::winicon::extract(&file.to_string_lossy(), 0, 16).expect("an icon");
    assert_eq!((bmp.width, bmp.height), (w, h));
    let px = |x: usize| &bmp.rgba[(8 * w + x) * 4..][..4];
    assert_eq!(px(2)[3], 0, "masked out");
    assert_eq!(px(12), [255, 0, 0, 255]);
}
