//! New, copy and export projects, and the window title.

mod common;

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use common::{copy_dir, harness};
use eframe::egui::ViewportCommand;
use egui_kittest::kittest::Queryable;
use nss_editor::config_file::copy_config_file;
use nss_editor::install::{FoundBy, Install};
use nss_editor::projects::{copy_backup, copy_config, copy_project, export_zip, new_project};
use nss_editor::work::Progress;
use nss_editor::workspace::Workspace;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user")
}

/// A copy of the user fixture in a new tempdir.
fn source() -> tempfile::TempDir {
    let td = tempfile::tempdir().unwrap();
    copy_dir(&fixture_dir(), td.path());
    td
}

/// Every file under `root` (links followed), relative with `/`, minus `.nss-editor` and `.git`.
fn files_of(root: &Path) -> BTreeSet<String> {
    fn go(root: &Path, rel: &str, out: &mut BTreeSet<String>) {
        for e in std::fs::read_dir(root.join(rel)).unwrap() {
            let name = e.unwrap().file_name().to_string_lossy().into_owned();
            if name == ".nss-editor" || name.eq_ignore_ascii_case(".git") {
                continue;
            }
            let rel = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if root.join(&rel).is_dir() {
                go(root, &rel, out);
            } else {
                out.insert(rel);
            }
        }
    }
    let mut out = BTreeSet::new();
    go(root, "", &mut out);
    out
}

#[cfg(windows)]
#[test]
fn copy_of_linked_project_is_real() {
    let src = source();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("extra.nss"), "// extra\n").unwrap();
    // A junctioned subfolder, and a junction that loops back to the project root.
    assert!(common::make_junction(
        outside.path(),
        &src.path().join("linked")
    ));
    assert!(common::make_junction(
        src.path(),
        &src.path().join("imports").join("loop")
    ));
    // A junction to the source's parent: it holds the whole project, so it is a cycle too.
    assert!(common::make_junction(
        src.path().parent().unwrap(),
        &src.path().join("themes").join("up")
    ));
    let link = src.path().join("linked");
    let before = (
        std::fs::symlink_metadata(&link).unwrap().file_type(),
        std::fs::read_link(&link).unwrap(),
    );
    let dest = tempfile::tempdir().unwrap();
    let dest = dest.path().join("copy");

    let report = copy_project(src.path(), &dest, &Progress::default()).unwrap();

    // The source's own junction is untouched.
    let after = (
        std::fs::symlink_metadata(&link).unwrap().file_type(),
        std::fs::read_link(&link).unwrap(),
    );
    assert_eq!(before, after);
    assert_eq!(
        std::fs::read_to_string(dest.join("linked").join("extra.nss")).unwrap(),
        "// extra\n"
    );
    assert!(
        report
            .files
            .contains(&PathBuf::from("linked").join("extra.nss"))
    );
    assert_eq!(
        report.skipped,
        vec![
            PathBuf::from("imports").join("loop"),
            PathBuf::from("themes").join("up")
        ]
    );
    assert!(!dest.join("themes").join("up").exists());
    assert!(!dest.join("imports").join("loop").exists());
    // Nothing in the copy leads back out: every folder resolves inside the copy.
    let dest_real = dest.canonicalize().unwrap();
    for rel in ["linked", "imports", "themes"] {
        assert!(
            dest.join(rel)
                .canonicalize()
                .unwrap()
                .starts_with(&dest_real),
            "{rel} resolves outside the copy"
        );
    }
    // Writing into the copy leaves the linked target alone.
    std::fs::write(dest.join("linked").join("extra.nss"), "changed").unwrap();
    assert_eq!(
        std::fs::read_to_string(outside.path().join("extra.nss")).unwrap(),
        "// extra\n"
    );
}

#[test]
#[ignore = "needs the symlink privilege (Developer Mode)"]
fn copy_of_file_symlink_is_a_real_file() {
    let src = source();
    common::require_symlinks(src.path());
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("real.nss"), "// real\n").unwrap();
    common::make_link(
        &outside.path().join("real.nss"),
        &src.path().join("link.nss"),
        false,
    );
    let dest = tempfile::tempdir().unwrap();
    let dest = dest.path().join("copy");
    copy_project(src.path(), &dest, &Progress::default()).unwrap();
    let meta = std::fs::symlink_metadata(dest.join("link.nss")).unwrap();
    assert!(meta.file_type().is_file(), "a link was copied as a link");
    assert_eq!(
        std::fs::read_to_string(dest.join("link.nss")).unwrap(),
        "// real\n"
    );
}

#[test]
fn copy_refuses_bad_destinations() {
    let src = source();
    // Non-empty.
    let full = tempfile::tempdir().unwrap();
    std::fs::write(full.path().join("keep.txt"), "x").unwrap();
    assert!(copy_project(src.path(), full.path(), &Progress::default()).is_err());
    assert!(full.path().join("keep.txt").exists());
    // Inside the source.
    let inside = src.path().join("sub").join("copy");
    assert!(copy_project(src.path(), &inside, &Progress::default()).is_err());
    assert!(!inside.exists());
    // The source itself.
    assert!(copy_project(src.path(), src.path(), &Progress::default()).is_err());
    // A parent of the source (the source is inside the destination).
    assert!(
        copy_project(
            src.path(),
            src.path().parent().unwrap(),
            &Progress::default()
        )
        .is_err()
    );
}

#[cfg(windows)]
#[test]
fn copy_refuses_destination_through_a_link_into_the_source() {
    let src = source();
    let links = tempfile::tempdir().unwrap();
    let via = links.path().join("via");
    assert!(common::make_junction(src.path(), &via));
    let dest = via.join("imports").join("copy");
    assert!(copy_project(src.path(), &dest, &Progress::default()).is_err());
    assert!(!src.path().join("imports").join("copy").exists());
}

#[test]
fn export_zip_lists_files() {
    let src = source();
    std::fs::create_dir_all(src.path().join(".nss-editor")).unwrap();
    std::fs::write(src.path().join(".nss-editor").join("state.json"), "{}").unwrap();
    let out = tempfile::tempdir().unwrap();
    let zip_path = out.path().join("project.zip");

    let report = export_zip(src.path(), &zip_path, &Progress::default()).unwrap();

    let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
    let names: BTreeSet<String> = archive
        .file_names()
        .map(|n| n.unwrap().into_owned())
        .collect();
    assert_eq!(names, files_of(src.path()));
    assert_eq!(report.files.len(), names.len());
    assert!(names.iter().all(|n| !n.contains('\\')));
    for name in &names {
        let mut bytes = Vec::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(
            bytes,
            std::fs::read(src.path().join(name)).unwrap(),
            "{name}"
        );
    }
    // A zip inside the project is refused.
    assert!(
        export_zip(
            src.path(),
            &src.path().join("self.zip"),
            &Progress::default()
        )
        .is_err()
    );
}

/// One that was cancelled a moment ago may still hold its unfinished file, and deletes it.
#[test]
fn exports_to_the_same_zip_do_not_share_a_file() {
    let src = source();
    let out = tempfile::tempdir().unwrap();
    let zip_path = out.path().join("project.zip");
    // By the names of this process there can be, but for what tells the exports apart.
    let part = format!("project.zip.{}.part", std::process::id());
    let part = out.path().join(part);
    std::fs::write(&part, "of the cancelled one").unwrap();
    for _ in 0..2 {
        export_zip(src.path(), &zip_path, &Progress::default()).unwrap();
    }
    let left = std::fs::read_to_string(part).unwrap();
    assert_eq!(left, "of the cancelled one");
}

#[test]
fn copy_matches_the_source_tree() {
    let src = source();
    std::fs::create_dir_all(src.path().join(".git")).unwrap();
    std::fs::write(src.path().join(".git").join("HEAD"), "x").unwrap();
    // Matched case-insensitively.
    std::fs::create_dir_all(src.path().join(".GIT")).unwrap();
    std::fs::write(src.path().join(".GIT").join("HEAD"), "x").unwrap();
    let dest = tempfile::tempdir().unwrap();
    // An existing empty folder is fine.
    copy_project(src.path(), dest.path(), &Progress::default()).unwrap();
    assert_eq!(files_of(dest.path()), files_of(src.path()));
    assert!(!dest.path().join(".git").exists());
    assert!(!dest.path().join(".GIT").exists());
}

#[test]
fn new_project_opens() {
    let td = tempfile::tempdir().unwrap();
    let dest = td.path().join("fresh");
    new_project(&dest).unwrap();
    assert!(dest.join("imports").is_dir() && dest.join("themes").is_dir());
    let ws = Workspace::open(&dest).unwrap();
    assert!(ws.diagnostics().is_empty(), "{:?}", ws.diagnostics());
    // Not over an existing project.
    assert!(new_project(&dest).is_err());
}

#[test]
fn title_marks_active_and_dirty() {
    let src = source();
    let install_dir = tempfile::tempdir().unwrap();
    let mut h = harness(src.path());
    let name = src
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    // Not active until the install says so.
    assert_eq!(h.state().window_title(), format!("NSS Editor — {name}"));

    // The `config` override names the project's shell.nss, so no link is needed.
    h.state_mut().set_install(Some(Install {
        dir: install_dir.path().to_path_buf(),
        found_by: FoundBy::Manual,
        config_override: Some(src.path().join("shell.nss")),
    }));
    let sent = titles_over(&mut h, 3);
    assert_eq!(
        sent.last().map(String::as_str),
        Some(format!("NSS Editor — {name} (active)").as_str()),
        "{sent:?}"
    );
    assert_eq!(
        h.state().window_title(),
        format!("NSS Editor — {name} (active)")
    );

    common::open_develop(&mut h);
    h.get_by_role(eframe::egui::accesskit::Role::MultilineTextInput)
        .focus();
    h.run();
    h.get_by_role(eframe::egui::accesskit::Role::MultilineTextInput)
        .type_text("x");
    let sent = titles_over(&mut h, 4);
    assert_eq!(
        sent.last().map(String::as_str),
        Some(format!("NSS Editor — {name} (active) •").as_str()),
        "{sent:?}"
    );
    // Sent only when it changes: a settled frame sends none.
    assert!(titles_over(&mut h, 2).is_empty());
}

/// Steps `n` frames and returns every title the app sent to the window meanwhile.
fn titles_over(h: &mut common::H, n: usize) -> Vec<String> {
    let mut out = Vec::new();
    for _ in 0..n {
        h.step();
        out.extend(
            common::sent_commands(h)
                .into_iter()
                .filter_map(|c| match c {
                    ViewportCommand::Title(t) => Some(t),
                    _ => None,
                }),
        );
    }
    out
}

#[cfg(windows)]
#[test]
fn failed_export_keeps_the_earlier_zip() {
    use std::os::windows::fs::OpenOptionsExt;
    let src = source();
    let out = tempfile::tempdir().unwrap();
    let zip_path = out.path().join("project.zip");
    export_zip(src.path(), &zip_path, &Progress::default()).unwrap();
    let good = std::fs::read(&zip_path).unwrap();
    let _lock = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(src.path().join("shell.nss"))
        .unwrap();
    assert!(export_zip(src.path(), &zip_path, &Progress::default()).is_err());
    assert!(std::fs::read(&zip_path).unwrap() == good, "the zip changed");
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 1);
}

#[test]
fn copies_leave_save_temps_out() {
    let src = source();
    std::fs::write(src.path().join(".shell.nss.12.0.nss-tmp"), "x").unwrap();
    let dest = tempfile::tempdir().unwrap();
    let report = copy_project(src.path(), dest.path(), &Progress::default()).unwrap();
    assert!(
        !report
            .files
            .iter()
            .any(|f| f.to_string_lossy().contains("nss-tmp"))
    );
    assert!(!dest.path().join(".shell.nss.12.0.nss-tmp").exists());
}

/// An error in the middle (here: one file can't be read) and a stop leave nothing behind.
#[cfg(windows)]
#[test]
fn a_copy_that_fails_leaves_nothing_behind() {
    use std::os::windows::fs::OpenOptionsExt;
    let src = source();
    let read_only = src.path().join("a-first.nss");
    std::fs::write(&read_only, "x").unwrap();
    let mut permissions = std::fs::metadata(&read_only).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&read_only, permissions.clone()).unwrap();
    let lock = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(src.path().join("shell.nss"))
        .unwrap();
    let out = tempfile::tempdir().unwrap();
    let there = out.path().join("there");
    std::fs::create_dir(&there).unwrap();
    for dest in [there.clone(), out.path().join("new").join("copy")] {
        copy_project(src.path(), &dest, &Progress::default()).unwrap_err();
    }
    let left = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    assert_eq!((left(&there), left(out.path())), (0, 1));
    drop(lock);

    let stopped = Progress::default();
    stopped.stop();
    copy_project(src.path(), &there, &stopped).unwrap_err();
    export_zip(src.path(), &out.path().join("a.zip"), &stopped).unwrap_err();
    assert_eq!((left(&there), left(out.path())), (0, 1));
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&read_only, permissions).unwrap();
}

// Shell's own config ----------------------------------------------------------------------

/// What an installer leaves, but for `imports`, which is a link into a project from before.
fn shells_folder(td: &Path) -> PathBuf {
    let (dir, old) = (td.join("Nilesoft Shell"), td.join("old").join("imports"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("file.nss"), "// file\n").unwrap();
    for (name, text) in [
        ("shell.nss", "import 'imports/file.nss'\n"),
        ("extra.nss", "// extra\n"),
        ("menu.ico", "icon"),
        ("themes/dark.nss", "// dark\n"),
        ("scripts/run.ps1", "# run\n"),
        // A tool of a script is the script's.
        ("scripts/tool.exe", "tool"),
        ("shell.exe", "exe"),
        ("shell.dll", "dll"),
        ("shell.exe.manifest", "manifest"),
        ("shell.log", "log"),
        ("LICENSE", "license"),
        ("notes.md", "notes"),
        (".vscode/settings.json", "{}"),
    ] {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    assert!(common::make_junction(&old, &dir.join("imports")));
    dir
}

#[test]
fn shells_config_becomes_a_project_of_its_own() {
    let td = tempfile::tempdir().unwrap();
    let dir = shells_folder(td.path());
    let dest = td.path().join("mine");
    let report = copy_config(&dir, &dest, &Progress::default()).unwrap();
    let files: Vec<String> = report
        .files
        .iter()
        .map(|f| f.to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(
        files,
        [
            "extra.nss",
            "imports/file.nss",
            "menu.ico",
            "scripts/run.ps1",
            "scripts/tool.exe",
            "shell.nss",
            "themes/dark.nss",
        ]
    );
    for file in &files {
        let (copy, own) = (dest.join(file), dir.join(file));
        assert_eq!(std::fs::read(copy).unwrap(), std::fs::read(own).unwrap());
    }
    // Shell's programs go without saying; the rest that isn't there is told.
    assert_eq!(
        report.left_out,
        [".vscode", "notes.md", "shell.exe.manifest"]
    );
    assert_eq!(report.skipped, Vec::<PathBuf>::new());
    // A folder of its own: nothing leads back.
    let imports = std::fs::symlink_metadata(dest.join("imports")).unwrap();
    assert!(imports.is_dir() && !imports.is_symlink());
}

#[test]
fn a_folder_without_a_config_is_not_copied() {
    let td = tempfile::tempdir().unwrap();
    let dir = shells_folder(td.path());
    std::fs::remove_file(dir.join("shell.nss")).unwrap();
    let dest = td.path().join("mine");
    let why = copy_config(&dir, &dest, &Progress::default()).unwrap_err();
    assert!(why.to_string().contains("no shell.nss"), "{why}");
    assert!(!dest.exists());
    // Nor into Shell's folder itself, or one with something in it.
    std::fs::write(dir.join("shell.nss"), "").unwrap();
    for dest in [dir.join("mine"), td.path().to_path_buf()] {
        copy_config(&dir, &dest, &Progress::default()).unwrap_err();
    }
    assert!(!dir.join("mine").exists());
}

/// The copy is the user's own: it can be saved.
#[test]
fn a_read_only_config_becomes_a_project_that_can_be_saved() {
    let td = tempfile::tempdir().unwrap();
    let dir = shells_folder(td.path());
    let shell = dir.join("shell.nss");
    let set = |on: bool| {
        let mut attributes = std::fs::metadata(&shell).unwrap().permissions();
        attributes.set_readonly(on);
        std::fs::set_permissions(&shell, attributes).unwrap();
    };
    set(true);
    let dest = td.path().join("mine");
    copy_config(&dir, &dest, &Progress::default()).unwrap();
    assert!(std::fs::metadata(&shell).unwrap().permissions().readonly());
    set(false);
    nss_model::files::replace(&dest.join("shell.nss"), b"// mine").unwrap();
}

/// The files `text` leads to as the config `work.nss`, beside which there is all of `files`.
fn copied_with(text: &str, files: &[&str]) -> Result<Vec<String>, String> {
    let td = tempfile::tempdir().unwrap();
    let home = td.path().join("home");
    for file in files {
        let path = home.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    std::fs::write(home.join("work.nss"), text).unwrap();
    // Also a folder in that of the config can take the copy.
    let dest = home.join("mine");
    let config = home.join("work.nss");
    let report = copy_config_file(&config, &dest, &Progress::default()).map_err(|e| {
        assert!(!dest.exists(), "{e}");
        e.to_string()
    })?;
    assert_eq!(
        std::fs::read_to_string(dest.join("shell.nss")).unwrap(),
        text
    );
    let name = |f: &std::path::PathBuf| f.to_string_lossy().replace('\\', "/");
    Ok(report.files.iter().map(name).collect())
}

#[test]
fn a_config_elsewhere_takes_along_only_files_it_names() {
    let files = ["a/b.nss", "a/c.png", "tool.ps1", "secret.txt"];
    for (text, expected) in [
        ("import 'a/b.nss'", vec!["a/b.nss", "shell.nss"]),
        // The same file twice, however it is written; and a folder is not taken for being named.
        (
            r#"import 'A\B.NSS' import './a/../a/b.nss' item(title='a')"#,
            vec!["A/B.NSS", "shell.nss"],
        ),
        (
            "item(image=\"a\\\\c.png\" cmd='tool.ps1')",
            vec!["a/c.png", "shell.nss", "tool.ps1"],
        ),
        // What only Shell can tell, or is no file of its own.
        (
            "item(title='@secret.txt' cmd='%HOME%/secret.txt') // 'secret.txt'",
            vec!["shell.nss"],
        ),
        ("import 'none.nss' import '../none.nss'", vec!["shell.nss"]),
    ] {
        assert_eq!(copied_with(text, &files).unwrap(), expected, "{text}");
    }
    let itself = copied_with("import 'work.nss'", &files);
    assert!(itself.unwrap_err().contains("work.nss is named"));
}

/// A title, a filter or an argument that happens to be the name of a private file is no reason to copy
/// it, nor to refuse the copy.
#[test]
fn a_config_elsewhere_takes_along_no_file_for_a_text_that_is_its_name() {
    let files = [
        "secret.txt",
        "My Notes",
        "shell.nss",
        "a.png",
        "b.png",
        "c.png",
    ];
    for text in [
        "remove(find='secret.txt')",
        "item(title='My Notes' tip='secret.txt' where=str.equals(sel.name, 'secret.txt'))",
        "item(cmd='notepad' args='secret.txt')",
        "item(cmd=msg('secret.txt'))",
        "item(cmd='notepad' args='shell.nss')",
        "item(cmd='notepad' args='work.nss')",
        // Only an import makes the other shell.nss a part of the menu.
        "item(cmd='shell.nss')",
        "$note = 'secret.txt'",
    ] {
        assert_eq!(copied_with(text, &files).unwrap(), ["shell.nss"], "{text}");
    }
    for text in [
        "item(image='a.png')",
        "item(image=['a.png', #ff0000])",
        "item(image.sel='a.png')",
        "@mine = 'a.png'",
        "item(cmd='a.png')",
        "item(cmd-line='a.png')",
        "theme { background.image='a.png' }",
        "theme { background { image='a.png' } }",
        // In a file that is imported there.
        "background.image='a.png'",
    ] {
        let copied = copied_with(text, &files).unwrap();
        assert_eq!(copied, ["a.png", "shell.nss"], "{text}");
    }
}

/// For Windows they are the same file.
#[test]
fn a_name_that_ends_in_a_space_or_dot_does_not_stop_the_copy() {
    let files = ["a/b.png", "c.png"];
    for name in ["c.png ", "c.png.", "a /b.png", "a./b.png"] {
        let text = format!("item(image='c.png') item(image='a/b.png') item(image='{name}')");
        let copied = copied_with(&text, &files).unwrap();
        assert_eq!(copied, ["a/b.png", "c.png", "shell.nss"], "{name:?}");
    }
    let above = copied_with("item(image='./a/../c.png')", &files).unwrap();
    assert_eq!(above, ["c.png", "shell.nss"]);
}

#[cfg(windows)]
#[test]
fn a_copy_that_fails_names_the_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("src");
    std::fs::create_dir_all(src.join("imports")).unwrap();
    std::fs::write(src.join("shell.nss"), "import 'imports/a.nss'\n").unwrap();
    std::fs::write(src.join("imports/a.nss"), "// a\n").unwrap();
    let _held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(src.join("imports/a.nss"))
        .unwrap();
    let dest = td.path().join("dest");
    let config = src.join("shell.nss");
    let progress = Progress::default();
    let results = [
        copy_project(&src, &dest, &progress),
        copy_backup(&src, &dest, &progress),
        copy_config(&src, &dest, &progress),
        copy_config_file(&config, &dest, &progress),
        export_zip(&src, &td.path().join("a.zip"), &progress),
    ];
    for (i, result) in results.into_iter().enumerate() {
        let why = result.err().unwrap().to_string();
        assert!(why.contains("imports/a.nss: "), "{i}: {why}");
        assert!(why.contains("used by another process"), "{i}: {why}");
    }
    assert!(!dest.exists());
    // The project's folder was renamed meanwhile.
    let gone = td.path().join("gone");
    let why = copy_project(&gone, &dest, &progress)
        .unwrap_err()
        .to_string();
    assert!(why.starts_with(&gone.display().to_string()), "{why}");
}
