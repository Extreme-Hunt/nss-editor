//! Links in a project of someone else that lead to another machine: they are never followed, since
//! Windows would sign in there. Folder links are made without administrator rights; the name of the
//! server is one that never exists.
#![cfg(windows)]

mod common;

use std::path::Path;

use common::make_junction;
use egui_kittest::kittest::Queryable;
use nss_editor::icons::IconCache;
use nss_editor::install::{FoundBy, Install, build_plan, managed_names, unlinkable_entries};
use nss_editor::projects::{copy_project, export_zip};
use nss_editor::real_system::RealSystem;
use nss_editor::watcher::WatchDirs;
use nss_editor::workspace::{FsChange, Workspace};
use nss_eval::System as _;
use nss_model::diagnostics::check_project;
use nss_model::project::Project;

const SHARE: &str = r"\\nss-editor-test.invalid\share";

/// Turns the empty folder `dir` into a link to the share `target`, which `mklink` refuses.
fn link_to(dir: &Path, target: &str) {
    let real = format!(r"\??\UNC\{}", target.trim_start_matches('\\'));
    link_by(dir, &real, target);
    assert_eq!(std::fs::read_link(dir).unwrap(), Path::new(target));
}

/// Turns `dir` into a link to the folder `target` by the name of its device. The app takes any
/// device for another machine; this one can be read, so following the link shows.
fn link_by_device(dir: &Path, target: &Path) {
    let target = target.to_str().unwrap();
    let (drive, rest) = target.split_at(2);
    let drive: Vec<u16> = drive.encode_utf16().chain([0]).collect();
    let mut device = [0; 260];
    // SAFETY: a NUL-terminated name, and a buffer of the length passed.
    let length = unsafe {
        windows_sys::Win32::Storage::FileSystem::QueryDosDeviceW(
            drive.as_ptr(),
            device.as_mut_ptr(),
            device.len() as u32,
        )
    };
    assert_ne!(length, 0);
    let end = device.iter().position(|c| *c == 0).unwrap();
    let device = String::from_utf16(&device[..end]).unwrap();
    let real = format!(r"\??\GLOBALROOT{device}{rest}");
    link_by(dir, &real, "");
}

fn link_by(dir: &Path, target: &str, shown: &str) {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            device: *mut std::ffi::c_void,
            code: u32,
            input: *const u8,
            input_len: u32,
            output: *mut u8,
            output_len: u32,
            returned: *mut u32,
            overlapped: *mut std::ffi::c_void,
        ) -> i32;
    }
    const SET_REPARSE_POINT: u32 = 0x000900A4;
    const MOUNT_POINT: u32 = 0xA000_0003;
    const BACKUP_SEMANTICS_AND_OPEN_REPARSE_POINT: u32 = 0x0220_0000;
    std::fs::create_dir(dir).unwrap();
    let wide = |s: &str| -> Vec<u8> {
        let units = std::ffi::OsStr::new(s).encode_wide();
        units.flat_map(u16::to_le_bytes).collect()
    };
    let (real, shown) = (wide(target), wide(shown));
    let mut names = Vec::new();
    for n in [0, real.len(), real.len() + 2, shown.len()] {
        names.extend((n as u16).to_le_bytes());
    }
    names.extend(real.iter().chain(&[0, 0]).chain(&shown).chain(&[0, 0]));
    let mut data = MOUNT_POINT.to_le_bytes().to_vec();
    data.extend((names.len() as u32).to_le_bytes());
    data.extend(names);
    let folder = std::fs::File::options()
        .write(true)
        .custom_flags(BACKUP_SEMANTICS_AND_OPEN_REPARSE_POINT)
        .open(dir)
        .unwrap();
    let mut returned = 0;
    // SAFETY: `data` is a whole reparse point of the length passed, and the handle is open.
    let ok = unsafe {
        DeviceIoControl(
            folder.as_raw_handle(),
            SET_REPARSE_POINT,
            data.as_ptr(),
            data.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
}

/// A project with a link to a share, one to a local folder outside of it, and one inside.
fn project() -> (tempfile::TempDir, tempfile::TempDir) {
    let td = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("own.nss"), "// own\n").unwrap();
    std::fs::write(
        td.path().join("shell.nss"),
        "import 'far/a.nss'\nimport 'near/own.nss'\n",
    )
    .unwrap();
    std::fs::create_dir(td.path().join("imports")).unwrap();
    std::fs::write(td.path().join("imports/b.nss"), "// b\n").unwrap();
    link_to(&td.path().join("far"), SHARE);
    assert!(make_junction(outside.path(), &td.path().join("near")));
    assert!(make_junction(
        &td.path().join("imports"),
        &td.path().join("same")
    ));
    (td, outside)
}

#[test]
fn opening_does_not_follow_a_link_to_a_share() {
    let (td, _outside) = project();
    let far = td.path().join("far");
    for project in [
        Project::open(td.path()).unwrap(),
        Project::open_reached(td.path(), &|| false)
            .unwrap()
            .unwrap(),
    ] {
        let near = td.path().join("near").join("own.nss");
        assert!(project.file(&near).is_some(), "a local link is followed");
        let errors: Vec<String> = project
            .errors
            .iter()
            .filter(|(p, _)| p.starts_with(&far))
            .map(|(_, e)| e.to_string())
            .collect();
        assert_eq!(errors.len(), 1, "{:?}", project.errors);
        assert!(errors[0].contains("network"), "{errors:?}");
    }
    let project = Project::open(td.path()).unwrap();
    let found = check_project(&project);
    assert!(
        found.iter().any(|d| d.message.contains("on the network")),
        "{found:?}"
    );
}

#[test]
fn the_open_project_does_not_follow_one_either() {
    let (td, _outside) = project();
    let mut ws = Workspace::open(td.path()).unwrap();
    let far = td.path().join("far");
    assert!(ws.unreadable().contains_key(&far));
    assert!(!ws.retry_pending(), "it is not tried again");
    // It is no folder of the project's to watch.
    let dirs = WatchDirs::of(&ws, &WatchDirs::default());
    assert!(!format!("{dirs:?}").contains("far"), "{dirs:?}");
    // One that joins while the project is open.
    let late = td.path().join("late.nss");
    link_to(&late, SHARE);
    ws.handle_fs_change(FsChange::Created(late.clone()));
    assert!(ws.unreadable()[&late].error.contains("network"));
    ws.refresh();
    // Its situations.
    link_to(&td.path().join(".nss-editor"), SHARE);
    let (_, why) = nss_eval::load_scenarios(td.path());
    assert!(why.unwrap().contains("network"));
}

#[test]
fn a_copy_names_what_comes_from_outside_and_leaves_shares_out() {
    let (td, _outside) = project();
    let out = tempfile::tempdir().unwrap();
    let copied = copy_project(td.path(), &out.path().join("copy")).unwrap();
    let zipped = export_zip(td.path(), &out.path().join("p.zip")).unwrap();
    for report in [copied, zipped] {
        assert_eq!(report.skipped, [Path::new("far")]);
        assert_eq!(report.linked, [Path::new("near")]);
        assert!(report.files.contains(&Path::new("near").join("own.nss")));
    }
}

/// A link to a file, which no junction can be.
#[test]
#[ignore = "needs the symlink privilege (Developer Mode)"]
fn a_file_that_is_a_link_to_a_share_is_not_followed() {
    let (td, outside) = project();
    let (far, near) = (td.path().join("a.nss"), td.path().join("b.nss"));
    common::require_symlinks(td.path());
    common::make_link(&Path::new(SHARE).join("a.nss"), &far, false);
    common::make_link(&outside.path().join("own.nss"), &near, false);
    let project = Project::open(td.path()).unwrap();
    assert!(project.file(&near).is_some());
    let (_, why) = project.errors.iter().find(|(p, _)| *p == far).unwrap();
    assert!(why.to_string().contains("network"), "{why}");
    let out = tempfile::tempdir().unwrap();
    let report = copy_project(td.path(), &out.path().join("copy")).unwrap();
    assert_eq!(report.skipped, [Path::new("a.nss"), Path::new("far")]);
    assert_eq!(report.linked, [Path::new("b.nss"), Path::new("near")]);
}

/// And the app says it.
#[test]
fn copying_says_which_files_come_from_outside() {
    let (td, _outside) = project();
    let out = tempfile::tempdir().unwrap();
    let app = nss_editor::app::App::new(Some(td.path().to_path_buf()), None);
    let mut h = common::harness_on(app, nss_editor::app::Tab::Menu);
    h.state_mut().copy_and_open(&out.path().join("copy"));
    h.run();
    let status = common::status_text(&h);
    assert!(status.contains("which these link to: near"), "{status}");
    assert!(status.contains("without far"), "{status}");
}

#[test]
fn the_config_can_not_look_through_one() {
    let (td, _outside) = project();
    let at = |rel: &str| td.path().join(rel).display().to_string();
    assert!(RealSystem.path_exists(&at("near/own.nss")));
    assert!(nss_editor::real_system::safe_to_read(&at("near/own.nss")));
    for far in ["far", "far/a.nss", "far/a.png"] {
        assert!(!nss_editor::real_system::safe_to_read(&at(far)), "{far}");
        assert!(!RealSystem.path_exists(&at(far)));
        let icon = nss_preview::IconSource::File {
            path: at(far),
            index: 0,
        };
        assert!(IconCache::default().rasterise(&icon, 16).is_none());
    }
}

/// `shell.nss` itself is one.
#[test]
fn a_project_that_is_a_link_to_a_share_says_so() {
    let td = tempfile::tempdir().unwrap();
    link_to(&td.path().join("shell.nss"), SHARE);
    let e = Project::open(td.path()).unwrap_err();
    assert!(e.to_string().contains("network"), "{e}");
}

/// What Apply links and what it leaves out, and its plan, also in the administrator's part.
#[test]
fn apply_does_not_follow_one() {
    let (td, outside) = project();
    let install = tempfile::tempdir().unwrap();
    std::fs::write(install.path().join("shell.dll"), "").unwrap();
    let data = tempfile::tempdir().unwrap();
    link_by_device(&td.path().join("device"), outside.path());
    assert!(
        std::fs::read(td.path().join("device").join("own.nss")).is_ok(),
        "following it works"
    );
    let names = managed_names(td.path(), install.path());
    assert!(names.contains(&"near".to_string()), "{names:?}");
    for far in ["far", "device"] {
        assert!(!names.contains(&far.to_string()), "{names:?}");
        assert!(unlinkable_entries(td.path()).contains(&far.to_string()));
    }
    // One of the names that Apply always links.
    link_by_device(&td.path().join("scripts"), outside.path());
    let install = Install {
        dir: install.path().to_path_buf(),
        found_by: FoundBy::Registry,
        config_override: None,
    };
    let remove = Default::default();
    let plan = |project: &Path| {
        let now = std::time::SystemTime::now();
        build_plan(&install, project, &remove, now, data.path())
    };
    let why = plan(td.path()).unwrap_err().to_string();
    assert!(
        why.contains("scripts") && why.contains("network folder"),
        "{why}"
    );
    std::fs::remove_dir(td.path().join("scripts")).unwrap();
    plan(td.path()).unwrap();
    // The way to the project is the user's own.
    let way = outside.path().join("way");
    link_by_device(&way, td.path());
    plan(&way).unwrap();
}

/// A folder of the open project that is replaced by one while it is open.
#[test]
fn what_becomes_one_while_the_project_is_open_is_not_followed() {
    let (td, _outside) = project();
    let imports = td.path().join("imports");
    let file = imports.join("b.nss");
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(elsewhere.path().join("b.nss"), "// theirs\n").unwrap();
    let app = nss_editor::app::App::new(Some(td.path().to_path_buf()), None);
    let mut h = common::harness_for(app);
    h.state_mut().open_file(&file);
    h.run();
    common::type_in_editor(&mut h, "x");
    common::change_on_disk(&mut h, &file, "// b2\n");
    h.get_by_label("View diff").click();
    h.run();
    assert!(h.query_by_label_contains("+// b2").is_some());

    std::fs::remove_file(&file).unwrap();
    std::fs::remove_dir(&imports).unwrap();
    link_by_device(&imports, elsewhere.path());
    assert!(std::fs::read(&file).is_ok(), "following it works");
    let ws = h.state().workspace().unwrap();
    let dirs = format!("{:?}", WatchDirs::of(ws, &WatchDirs::default()));
    let real = elsewhere.path().file_name().unwrap().to_str().unwrap();
    assert!(!dirs.contains("imports"), "{dirs}");
    assert!(!dirs.contains(&real.to_lowercase()), "{dirs}");
    h.run();
    assert!(h.query_by_label_contains("theirs").is_none());
    let shown = h.query_all_by_label_contains("network folder");
    let shown: Vec<String> = shown.map(|n| format!("{n:?}")).collect();
    assert!(
        shown.iter().any(|n| n.contains("Could not read")),
        "{shown:?}"
    );
}
