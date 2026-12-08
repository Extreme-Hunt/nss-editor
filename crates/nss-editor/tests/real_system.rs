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
