use nss_model::project::*;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), dst).unwrap();
        }
    }
}

fn copy_fixture_to_temp(dir: &str, name: &str) -> (tempfile::TempDir, PathBuf) {
    let td = tempfile::tempdir().unwrap();
    copy_dir(&fixtures().join(dir), td.path());
    let p = td.path().join(name);
    (td, p)
}

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
}

#[test]
fn user_fixture_project() {
    let p = Project::open(&fixtures().join("user")).unwrap();
    assert_eq!(p.files.len(), 12);
    let reach = p.reachable();
    assert_eq!(reach.len(), 10);
    assert!(
        reach
            .iter()
            .any(|f| f.ends_with("catppuccin-macchiato-blue.nss"))
    );
    assert!(
        !reach
            .iter()
            .any(|f| f.ends_with("catppuccin-mocha-blue.nss"))
    );
    assert!(p.imports.iter().all(|e| e.exists));
    assert!(p.unresolved.is_empty());
}

#[test]
fn bom_and_no_bom_save_identically() {
    for name in ["imports/develop.nss", "imports/goto.nss"] {
        let (_td, tmp) = copy_fixture_to_temp("user", name);
        let before = std::fs::read(&tmp).unwrap();
        let sf = SourceFile::load(&tmp).unwrap();
        assert_eq!(
            sf.encoding == Encoding::Utf8Bom,
            before.starts_with(&[0xEF, 0xBB, 0xBF])
        );
        assert!(!sf.text.starts_with('\u{FEFF}'));
        sf.save().unwrap();
        assert_eq!(std::fs::read(&tmp).unwrap(), before, "{name}");
    }
}

#[test]
fn utf16_round_trip() {
    let td = tempfile::tempdir().unwrap();
    let p = td.path().join("u16.nss");
    let mut bytes = vec![0xFF, 0xFE];
    for u in "item(title='ü')".encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    std::fs::write(&p, &bytes).unwrap();
    let sf = SourceFile::load(&p).unwrap();
    assert_eq!(sf.encoding, Encoding::Utf16LeBom);
    assert_eq!(sf.text, "item(title='ü')");
    sf.save().unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), bytes);
}

#[test]
fn invalid_utf8_is_error() {
    let td = tempfile::tempdir().unwrap();
    let p = td.path().join("bad.nss");
    std::fs::write(&p, [b'a', 0xFF, 0xFE, b'b']).unwrap();
    let e = SourceFile::load(&p).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn missing_shell_nss_is_not_found() {
    let td = tempfile::tempdir().unwrap();
    write(td.path(), "a.nss", "");
    let e = Project::open(td.path()).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn import_cycle_and_missing() {
    let td = tempfile::tempdir().unwrap();
    write(td.path(), "shell.nss", "import 'a.nss'\n");
    write(
        td.path(),
        "a.nss",
        "import 'shell.nss'\nimport 'missing.nss'\n",
    );
    write(td.path(), "orphan.nss", "");
    let p = Project::open(td.path()).unwrap();
    let reach = p.reachable();
    assert_eq!(reach.len(), 2);
    assert!(reach.iter().any(|f| f.ends_with("shell.nss")));
    assert!(reach.iter().any(|f| f.ends_with("a.nss")));
    let missing: Vec<_> = p.imports.iter().filter(|e| !e.exists).collect();
    assert_eq!(missing.len(), 1);
    assert!(missing[0].to.ends_with("missing.nss"));
}

#[test]
fn partial_import_flagged() {
    let td = tempfile::tempdir().unwrap();
    write(
        td.path(),
        "shell.nss",
        "theme{ import 'x.nss' }\nimport 'y.nss'\n",
    );
    write(td.path(), "x.nss", "");
    let p = Project::open(td.path()).unwrap();
    let x = p.imports.iter().find(|e| e.to.ends_with("x.nss")).unwrap();
    assert!(x.partial && x.exists);
    let y = p.imports.iter().find(|e| e.to.ends_with("y.nss")).unwrap();
    assert!(!y.partial && !y.exists);
}

#[test]
fn unresolved_and_path_normalisation() {
    let td = tempfile::tempdir().unwrap();
    std::fs::create_dir(td.path().join("sub")).unwrap();
    write(
        td.path(),
        "shell.nss",
        "import '@app.dir/x.nss'\nimport 'sub\\b.nss'\nimport '%NSS_UNDEFINED_VAR_X%/c.nss'\nimport 'SUB/../Sub/./B.nss'\n",
    );
    write(td.path(), "sub/b.nss", "");
    let p = Project::open(td.path()).unwrap();
    assert_eq!(p.unresolved.len(), 1);
    assert_eq!(p.imports.len(), 3);
    assert!(p.imports[0].exists);
    assert!(!p.imports[1].exists);
    assert_eq!(p.imports[0].to, p.root.join("sub").join("b.nss"));
    #[cfg(windows)]
    {
        assert!(p.imports[2].exists, "case-insensitive on Windows");
        assert_eq!(p.reachable().len(), 2);
    }
}

#[cfg(windows)]
#[test]
fn save_writes_through_symlink_when_permitted() {
    let td = tempfile::tempdir().unwrap();
    let target = td.path().join("real.nss");
    std::fs::write(&target, "a=1").unwrap();
    let link = td.path().join("link.nss");
    if let Err(e) = std::os::windows::fs::symlink_file(&target, &link) {
        eprintln!("skipping symlink test: cannot create symlink ({e})");
        return;
    }
    let mut sf = SourceFile::load(&link).unwrap();
    sf.text = "a=2".into();
    sf.save().unwrap();
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "a=2");
}
