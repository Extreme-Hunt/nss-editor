//! The installer's source, the icons and the names written in more than one place. The compiled
//! MSI is checked by the scripts in `packaging/windows`.

use std::path::PathBuf;

const LINE: &str = "Copyright (c) 2026 Extreme-Hunt and NSS Editor contributors";

fn path(from_root: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(from_root)
}

fn read(from_root: &str) -> String {
    let path = path(from_root);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn policy() -> serde_json::Value {
    serde_json::from_str(&read("packaging/windows/install-policy.json")).unwrap()
}

/// Each `(key, name, value)` the installer writes to the registry.
fn registry_values(doc: &roxmltree::Document<'_>) -> Vec<[String; 3]> {
    doc.descendants()
        .filter(|n| n.has_tag_name("RegistryValue"))
        .map(|n| {
            assert_eq!(
                n.attribute("Root"),
                Some("HKMU"),
                "follows the chosen scope"
            );
            ["Key", "Name", "Value"].map(|a| n.attribute(a).unwrap_or("").to_string())
        })
        .collect()
}

#[test]
fn the_installer_matches_its_policy() {
    let (text, policy) = (read("packaging/windows/nss-editor.wxs"), policy());
    let doc = roxmltree::Document::parse(&text).unwrap();
    let with = |tag: &str, id: &str| {
        doc.descendants()
            .find(|n| n.has_tag_name(tag) && n.attribute("Id") == Some(id))
            .unwrap_or_else(|| panic!("no <{tag}> {id}"))
    };
    let package = doc
        .descendants()
        .find(|n| n.has_tag_name("Package"))
        .unwrap();
    assert_eq!(package.attribute("Scope"), Some("perUserOrMachine"));
    // An update is found by these: they never change.
    assert_eq!(
        package.attribute("UpgradeCode"),
        policy["upgradeCode"].as_str()
    );
    for (id, guid) in policy["components"].as_object().unwrap() {
        assert_eq!(
            with("Component", id).attribute("Guid"),
            guid.as_str(),
            "{id}"
        );
    }

    let mut written = registry_values(&doc);
    let mut wanted: Vec<[String; 3]> = policy["registry"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| [1, 2, 3].map(|i| row[i].as_str().unwrap().to_string()))
        .collect();
    written.sort();
    wanted.sort();
    assert_eq!(written, wanted);
}

#[test]
fn nss_files_are_offered_but_not_taken_over() {
    let text = read("packaging/windows/nss-editor.wxs");
    let doc = roxmltree::Document::parse(&text).unwrap();
    let values = registry_values(&doc);
    // Another program's or Shell's own values sit in this key.
    assert!(
        !values
            .iter()
            .any(|[key, ..]| key == r"Software\Classes\.nss")
    );
    let command = |key: &str| {
        let key = format!(r"Software\Classes\{key}\shell\open\command");
        values.iter().find(|v| v[0] == key).map(|v| v[2].as_str())
    };
    // Quoted: a path with spaces arrives as one argument.
    for key in ["NssEditor.nss", r"Applications\nss-editor.exe"] {
        assert_eq!(command(key), Some(r#""[#NssEditorExe]" "%1""#), "{key}");
    }
}

#[test]
fn one_copyright_line() {
    assert!(read("LICENSE-MIT").contains(LINE));
    assert!(read("README.md").contains(LINE));
    assert!(read("crates/nss-editor/build.rs").contains(&format!("\"{LINE}\"")));
}

#[test]
fn every_licence_text_is_listed() {
    let listed = read("THIRD-PARTY.md");
    for file in std::fs::read_dir(path("crates/nss-editor/assets/licences")).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        assert!(listed.contains(&format!("`{name}`")), "{name}");
    }
}

/// `cargo xtask notices` was run since the dependencies last changed.
#[test]
fn the_crates_notices_know_the_locked_versions() {
    let lock = read("Cargo.lock");
    let notices = read("crates/nss-editor/assets/licences/crates.txt");
    for used in notices.lines().filter_map(|l| l.strip_prefix("Used by: ")) {
        for one in used.split(", ") {
            let (name, version) = one.split_once(' ').unwrap();
            let entry = format!("name = \"{name}\"\nversion = \"{version}\"");
            assert!(
                lock.replace("\r\n", "\n").contains(&entry),
                "{one}: run `cargo xtask notices`"
            );
        }
    }
}

/// `cargo xtask icons` was run since the SVG last changed.
#[test]
fn the_icons_are_drawn_from_the_svg() {
    use resvg::{tiny_skia, usvg};
    let assets = path("crates/nss-editor/assets");
    let svg = std::fs::read(assets.join("icon.svg")).unwrap();
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default()).unwrap();
    let mut drawn = tiny_skia::Pixmap::new(256, 256).unwrap();
    let scale =
        tiny_skia::Transform::from_scale(256.0 / tree.size().width(), 256.0 / tree.size().height());
    resvg::render(&tree, scale, &mut drawn.as_mut());
    let png = std::fs::read(assets.join("icon.png")).unwrap();
    let kept = tiny_skia::Pixmap::decode_png(&png).unwrap();
    assert!(kept.data() == drawn.data(), "run `cargo xtask icons`");

    // The sizes in the .ico's directory (0 means 256); the 256 px one is the same picture.
    let ico = std::fs::read(assets.join("icon.ico")).unwrap();
    let count = usize::from(ico[4]);
    let sizes: Vec<u8> = (0..count).map(|i| ico[6 + 16 * i]).collect();
    assert_eq!(sizes, [16, 20, 24, 32, 48, 64, 0]);
    assert!(ico.ends_with(&png), "run `cargo xtask icons`");
}
