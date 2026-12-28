use nss_model::files::remove_stale_temps;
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
fn utf16_be_is_refused() {
    let td = tempfile::tempdir().unwrap();
    let p = td.path().join("be.nss");
    let units = std::iter::once(0xFEFF).chain("// a".encode_utf16());
    let bytes: Vec<u8> = units.flat_map(u16::to_be_bytes).collect();
    assert_eq!(bytes[..2], [0xFE, 0xFF]);
    std::fs::write(&p, bytes).unwrap();
    let e = SourceFile::load(&p).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(e.to_string(), "UTF-16BE is not supported");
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
#[ignore = "needs the symlink privilege (Developer Mode)"]
fn save_writes_through_a_symlink() {
    let td = tempfile::tempdir().unwrap();
    let target = td.path().join("real.nss");
    std::fs::write(&target, "a=1").unwrap();
    let link = td.path().join("link.nss");
    std::os::windows::fs::symlink_file(&target, &link).unwrap();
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

#[test]
fn bad_import_file_is_recorded_not_fatal() {
    let td = tempfile::tempdir().unwrap();
    write(
        td.path(),
        "shell.nss",
        "import 'bad.nss'\nimport 'ok.nss'\n",
    );
    write(td.path(), "ok.nss", "");
    std::fs::write(td.path().join("bad.nss"), [b'a', 0xFF, 0xFE, b'b']).unwrap();
    let p = Project::open(td.path()).unwrap();
    assert_eq!(p.errors.len(), 1);
    assert!(p.errors[0].0.ends_with("bad.nss"));
    assert_eq!(p.errors[0].1.kind(), std::io::ErrorKind::InvalidData);
    assert!(!p.files.keys().any(|f| f.ends_with("bad.nss")));
    assert!(
        p.imports
            .iter()
            .any(|e| e.to.ends_with("bad.nss") && e.exists)
    );
    let reach = p.reachable();
    assert_eq!(reach.len(), 2);
    assert!(!reach.iter().any(|f| f.ends_with("bad.nss")));
}

#[test]
fn broken_shell_nss_is_an_error() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), [0xFF, 0xFE, 0x00]).unwrap();
    let e = Project::open(td.path()).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
}

#[cfg(windows)]
fn mk_junction(link: &Path, target: &Path) -> bool {
    std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(windows)]
#[test]
fn save_through_junction_keeps_link_and_paths() {
    use std::os::windows::fs::MetadataExt;
    let td = tempfile::tempdir().unwrap();
    let real = td.path().join("real");
    std::fs::create_dir_all(real.join("sub")).unwrap();
    std::fs::create_dir_all(td.path().join("other")).unwrap();
    write(
        &real,
        "shell.nss",
        "import 'x.nss'\nimport 'sub/y.nss'\nimport 'jsub/z.nss'\n",
    );
    write(&real, "x.nss", "a=1");
    write(&real.join("sub"), "y.nss", "");
    write(&td.path().join("other"), "z.nss", "");
    let jn = td.path().join("jn");
    if !mk_junction(&jn, &real)
        || !mk_junction(&real.join("loop"), &real)
        || !mk_junction(&real.join("jsub"), &td.path().join("other"))
    {
        eprintln!("skipping junction test: mklink /J failed");
        return;
    }
    let mut p = Project::open(&jn).unwrap();
    assert!(p.errors.is_empty(), "{:?}", p.errors);
    assert!(p.imports.iter().all(|e| e.exists));
    assert_eq!(p.reachable().len(), 4);
    let key = p
        .files
        .keys()
        .find(|f| f.ends_with("x.nss"))
        .unwrap()
        .clone();
    for path in p
        .files
        .keys()
        .chain(p.imports.iter().flat_map(|e| [&e.from, &e.to]))
    {
        assert!(path.starts_with(&jn), "{path:?}");
        assert!(!path.to_string_lossy().contains(r"\\?\"), "{path:?}");
    }
    // The walk terminated despite the loop junction.
    assert_eq!(p.files.len(), 4);
    p.files.get_mut(&key).unwrap().text = "a=2".into();
    p.files[&key].save().unwrap();
    let meta = std::fs::symlink_metadata(&jn).unwrap();
    assert!(meta.file_type().is_symlink() || meta.file_attributes() & 0x400 != 0);
    assert_eq!(std::fs::read_to_string(real.join("x.nss")).unwrap(), "a=2");
    for e in std::fs::read_dir(&real).unwrap() {
        let n = e.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!n.ends_with(".nss-tmp"), "{n}");
    }
}

#[cfg(windows)]
#[test]
fn save_keeps_the_hidden_attribute() {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 2;
    let td = tempfile::tempdir().unwrap();
    let p = td.path().join("shell.nss");
    write(td.path(), "shell.nss", "a=1");
    let hide = std::process::Command::new("attrib")
        .arg("+h")
        .arg(&p)
        .status()
        .unwrap();
    assert!(hide.success());
    let mut sf = SourceFile::load(&p).unwrap();
    sf.text = "a=2".into();
    sf.save().unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "a=2");
    let attributes = std::fs::metadata(&p).unwrap().file_attributes();
    assert_ne!(attributes & HIDDEN, 0, "still hidden");
}

#[test]
fn stale_save_temps_are_removed_and_nothing_else() {
    let td = tempfile::tempdir().unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let make = |name: &str, age: bool| {
        write(td.path(), name, "x");
        if age {
            let f = std::fs::File::options()
                .write(true)
                .open(td.path().join(name))
                .unwrap();
            f.set_modified(old).unwrap();
        }
    };
    make(".shell.nss.123.0.nss-tmp", true);
    // Another editor may be saving right now.
    make(".shell.nss.124.0.nss-tmp", false);
    make("notes.nss-tmp", true);
    make(".mine.nss-tmp", true);
    make("shell.nss", true);
    remove_stale_temps(td.path());
    let mut left: Vec<_> = std::fs::read_dir(td.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            ".mine.nss-tmp",
            ".shell.nss.124.0.nss-tmp",
            "notes.nss-tmp",
            "shell.nss"
        ]
    );
}

#[cfg(windows)]
#[test]
fn import_from_the_network_is_not_looked_up() {
    let td = tempfile::tempdir().unwrap();
    // `localhost` answers at once and has the file: only "never asked" makes it unchecked.
    write(td.path(), "x.nss", "");
    let drive = td.path().to_string_lossy().replace('\\', "/");
    let unc = format!("//localhost/{}$/{}/x.nss", &drive[..1], &drive[3..]);
    write(td.path(), "shell.nss", &format!("import '{unc}'\n"));
    let p = Project::open(td.path()).unwrap();
    assert_eq!(p.imports.len(), 1);
    assert!(!p.imports[0].exists);
    let diags = nss_model::diagnostics::check_project(&p);
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert!(diags[0].message.contains("not checked"), "{diags:?}");
    assert_eq!(diags[0].severity, nss_model::diagnostics::Severity::Info);
}

#[test]
fn repeated_imports_do_not_multiply_without_end() {
    let td = tempfile::tempdir().unwrap();
    let n = 24;
    std::fs::write(td.path().join("shell.nss"), "import 'f0.nss'\n").unwrap();
    for i in 0..n {
        let next = format!("import 'f{0}.nss'\nimport 'f{0}.nss'\n", i + 1);
        std::fs::write(td.path().join(format!("f{i}.nss")), next).unwrap();
    }
    std::fs::write(td.path().join(format!("f{n}.nss")), "").unwrap();
    let p = Project::open(td.path()).unwrap();
    // 2^24 follows without the cap.
    let mut entries = 0usize;
    nss_model::walk_entries(&p, &mut |_, _, _| entries += 1);
    assert!((n..20_000).contains(&entries), "{entries}");
}

#[test]
fn only_the_reached_files_are_read() {
    let root = fixtures().join("user");
    let all = Project::open(&root).unwrap();
    let reached = Project::open_reached(&root, &|| false).unwrap().unwrap();
    assert!(all.files.len() > reached.files.len());
    assert_eq!(reached.reachable(), all.reachable());
    assert_eq!(reached.files.len(), reached.reachable().len());

    let td = tempfile::tempdir().unwrap();
    let root = td.path().join("p");
    std::fs::create_dir(&root).unwrap();
    // Around in a circle, twice the same, from outside, missing, and no config.
    write(
        &root,
        "shell.nss",
        "import 'a.nss'\nimport 'A.nss'\nimport '../out.nss'\nimport 'gone.nss'\nimport 'x.txt'\nimport 'bad.nss'\n",
    );
    write(&root, "a.nss", "import 'shell.nss'\n");
    write(&root, "x.txt", "item(title='x')\n");
    write(td.path(), "out.nss", "item(title='x')\n");
    std::fs::write(root.join("bad.nss"), [0xC3, 0x28]).unwrap();
    std::fs::write(root.join("not-reached.nss"), [0xC3, 0x28]).unwrap();
    let p = Project::open_reached(&root, &|| false).unwrap().unwrap();
    let names: Vec<_> = p.files.keys().map(|f| f.file_name().unwrap()).collect();
    assert_eq!(names, ["a.nss", "shell.nss"]);
    assert_eq!(p.errors.len(), 1);
    assert_eq!(p.errors[0].0, root.join("bad.nss"));
    assert!(Project::open_reached(&root, &|| true).unwrap().is_none());
    assert!(Project::open_reached(td.path(), &|| false).is_err());
}
