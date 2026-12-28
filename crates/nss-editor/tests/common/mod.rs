//! Harness and fixture helpers shared by the UI test binaries. Each binary
//! uses a different subset.
#![allow(dead_code)]

pub mod raster;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::accesskit::{Live, Role};
use eframe::egui::{self, ViewportCommand, ViewportEvent, ViewportId};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use egui_system_font_provider::SystemFontProvider;
use nss_editor::app::{App, Tab};
use nss_editor::workspace::{FsChange, Workspace};
use nss_eval::FakeSystem;

pub type H = Harness<'static, App>;

pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

/// Lets the app draw SVGs, which it does with its own exe.
pub fn draw_svgs() {
    nss_editor::svg_process::use_exe(env!("CARGO_BIN_EXE_nss-editor"));
}

/// A harness running `App::show` for a project folder. The preview evaluates against an
/// empty `FakeSystem`, never the real machine.
pub fn harness(root: &Path) -> H {
    harness_for(App::new(Some(root.to_path_buf()), None))
}

/// [`harness`] for an app the test built itself (e.g. with an install or an elevator). The text
/// is shown, which most tests are about; [`harness_as_started`] leaves it as a user finds it.
pub fn harness_for(mut app: App) -> H {
    app.finish_work();
    app.open_text();
    harness_as_started(app)
}

/// [`harness_for`] with `tab` open.
pub fn harness_on(mut app: App, tab: Tab) -> H {
    app.finish_work();
    app.set_tab(tab);
    harness_as_started(app)
}

/// Opens `tab` as its button does.
pub fn open_tab(h: &mut H, tab: Tab) {
    h.state_mut().set_tab(tab);
    h.run();
}

/// A part of the window by its name. It opens the tab that has it when the open one does not.
pub fn region<'h>(h: &'h mut H, name: &'static str) -> Node<'h> {
    if h.query_by_label(name).is_none() {
        let tab = match name {
            "Columns" => Tab::Menu,
            "Menu preview" => Tab::Preview,
            "Project files" => Tab::Text,
            _ => panic!("no tab for {name}"),
        };
        open_tab(h, tab);
    }
    h.get_by_label(name)
}

/// A row of the open list of Rules, Theme or Settings, or of the kinds of Rules, by its name.
pub fn list_row<'h>(h: &'h H, name: &'h str) -> Node<'h> {
    h.get_by_role_and_label(Role::ListBoxOption, name)
}

/// Shows the form of `section` (theme, settings).
pub fn open_section(h: &mut H, section: &str) {
    open_tab(
        h,
        match section {
            "theme" => Tab::Theme,
            _ => Tab::Settings,
        },
    );
}

/// Shows the key `key` ("font.size") in the open Theme or Settings tab: its group, then its row.
pub fn show_key(h: &mut H, key: &str) {
    let section = match h.state().tab() {
        Tab::Theme => "theme",
        _ => "settings",
    };
    let fields = nss_model::keys::key_fields(section);
    let field = fields.iter().find(|f| f.key == key).expect(key);
    for (list, row) in [("Groups", field.group), ("Properties", field.label)] {
        let row = |h: &H, act: &dyn Fn(&Node)| {
            let list = h.get_by_role_and_label(Role::ListBox, list);
            act(&list.get_by_role_and_label(Role::ListBoxOption, row));
        };
        if list == "Properties" {
            reach_row(h, field.label);
        }
        row(h, &|n| n.scroll_to_me());
        h.run();
        row(h, &|n| n.click());
        h.run();
    }
}

/// Scrolls the list of properties until its row `name` is drawn.
pub fn reach_row(h: &mut H, name: &str) {
    reach_in_list(h, "Properties", name);
}

/// Scrolls the list `list` until its row `name` is drawn: only those in sight are.
pub fn reach_in_list(h: &mut H, list: &str, name: &str) {
    let there = |h: &H| {
        let list = h.get_by_role_and_label(Role::ListBox, list);
        list.query_by_role_and_label(Role::ListBoxOption, name)
            .is_some()
    };
    let at = |h: &H| {
        let list = h.get_by_role_and_label(Role::ListBox, list);
        let rows = list.query_all_by_role(Role::ListBoxOption);
        let rows: Vec<egui::Rect> = rows.map(|n| n.rect()).collect();
        // The middle one: those at the ends can be behind what is beside the list, and one that is
        // only there for the keyboard anywhere.
        let seen = h.ctx.content_rect().shrink(60.0);
        let seen: Vec<_> = rows.iter().filter(|r| seen.contains(r.center())).collect();
        let row = seen.get(seen.len() / 2);
        row.expect("a row in sight").center()
    };
    // From the top, down.
    for delta in std::iter::once(5000.0).chain(std::iter::repeat_n(-150.0, 40)) {
        if there(h) {
            return;
        }
        h.hover_at(at(h));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: egui::vec2(0.0, delta),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
        for _ in 0..12 {
            h.step();
        }
    }
    panic!("no {name} in {list}");
}

/// Shows the list of the `kind` (Rules, Variables, Images) in the Rules tab.
pub fn open_kind(h: &mut H, kind: &str) {
    open_tab(h, Tab::Rules);
    h.get_by_role_and_label(Role::ListBox, "Behind the menu")
        .get_by_role_and_label(Role::ListBoxOption, kind)
        .click();
    h.run();
}

/// A row of the columns by its name; the Menu tab has to be open. A menu's heading has its title,
/// too, but is no row.
pub fn column_row<'h>(h: &'h H, name: &'h str) -> Node<'h> {
    h.get_by_label("Columns")
        .get_by_role_and_label(Role::ListBoxOption, name)
}

/// [`column_row`], with the Menu tab opened when it is not.
pub fn menu_row<'h>(h: &'h mut H, name: &'h str) -> Node<'h> {
    region(h, "Columns");
    column_row(h, name)
}

/// Opens More and presses its entries on the way to the last one: a submenu, or a command.
pub fn open_more(h: &mut H, path: &[&str]) {
    h.get_by_label("Top bar").get_by_label("More").click();
    h.run();
    for name in path {
        // Menus come right after the bar, which may have a button of that name.
        let bar = h.get_by_label("Top bar").get_by_label("More").rect();
        let entry = h.query_all_by_label_contains(name).find(|n| {
            let at = n.accesskit_node().raw_bounds();
            at.is_some_and(|r| r.y0 as f32 > bar.max.y)
        });
        entry.unwrap_or_else(|| panic!("{name} in More")).click();
        h.run();
    }
}

/// Closes More and its submenus.
pub fn close_menus(h: &mut H) {
    while egui::Popup::is_any_open(&h.ctx) {
        h.key_press(egui::Key::Escape);
        h.run();
    }
}

pub fn harness_as_started(app: App) -> H {
    build_harness(app, |builder| builder)
}

/// [`harness_as_started`] for pictures with the menu's icons: those that only Shell's own font has
/// are boxes.
pub fn harness_with_icons(app: App) -> H {
    nss_editor::fonts::FontIndex::scan();
    build_harness(app, |builder| builder.allow_missing_glyphs())
}

fn build_harness(
    mut app: App,
    setup: impl FnOnce(egui_kittest::HarnessBuilder<App>) -> egui_kittest::HarnessBuilder<App>,
) -> H {
    app.finish_work();
    app.set_system(Box::new(FakeSystem::new()));
    // No wall-clock budget: what a build decides must not depend on the machine's speed.
    app.set_build_budget(None);
    app.set_icon_patience(std::time::Duration::MAX);
    draw_svgs();
    let textures = raster::Textures::default();
    let shared = textures.clone();
    let builder = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        // A refresh now also rebuilds the preview (~100 ms in a debug build), so the frame
        // after one can outlast the refresh debounce and `run` needs a few more steps to settle.
        .with_max_steps(8)
        .renderer(textures)
        .with_context_setup(move |ctx| {
            shared.share(ctx);
            // eframe's default font fallback; egui's bundled font has no `●`.
            ctx.add_font_provider(Arc::new(SystemFontProvider::new()));
            // Tooltips show at once, so a hover can be checked in one step.
            ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.0);
        });
    let mut frame = eframe::Frame::_new_kittest();
    let show = move |ui: &mut egui::Ui, app: &mut App| {
        eframe::App::logic(app, ui.ctx(), &mut frame);
        app.show(ui);
    };
    let mut harness = setup(builder).build_ui_state(show, app);
    wait(&mut harness);
    join_typing(&mut harness);
    harness
}

/// What is typed is one undo step however long the frames between the letters take.
fn join_typing(h: &mut H) {
    if let Some(ws) = h.state_mut().workspace_mut() {
        ws.set_typing_pause(std::time::Duration::MAX);
    }
}

/// Runs frames until nothing runs beside the window either: what opens or is copied is there, and
/// the files on disk were looked at.
pub fn wait(h: &mut H) {
    run_long(h);
    while h.state_mut().finish_work() {
        run_long(h);
    }
}

/// `h.run()` for as many frames as it takes: each thread beside the window asks for one when it is
/// done, and on a busy machine they come one after another.
fn run_long(h: &mut H) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while h.run_ok().is_none() {
        if std::time::Instant::now() > end {
            // Says what keeps asking for frames.
            h.run();
        }
    }
}

/// Opens the project in `root`; with unsaved changes the question about them is up then.
pub fn open_project(h: &mut H, root: &Path) {
    h.state_mut().open_project(root);
    wait(h);
    join_typing(h);
}

/// Has `ws` take in every file as it is on disk now.
pub fn rescan(ws: &mut Workspace) {
    ws.start_look();
    ws.take_files(nss_model::project::read_files(ws.root()));
}

/// A copy of the user fixture, opened.
pub fn fixture() -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"),
        td.path(),
    );
    let harness = harness(td.path());
    (td, harness)
}

/// A project of the given files (relative path, raw bytes), opened.
pub fn project(files: &[(&str, &[u8])]) -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir().unwrap();
    for (rel, bytes) in files {
        let path = td.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let harness = harness(td.path());
    (td, harness)
}

pub fn develop(td: &tempfile::TempDir) -> PathBuf {
    td.path().join("imports").join("develop.nss")
}

/// develop.nss as the editor sees it: the file has a BOM, the text doesn't.
pub fn disk(td: &tempfile::TempDir) -> String {
    let bytes = std::fs::read(develop(td)).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    text.strip_prefix('\u{feff}').unwrap().to_string()
}

/// The row of a file beside the text, by its path or only its name.
pub fn file_row<'h>(h: &'h H, name: &'h str) -> Node<'h> {
    let rows = h.get_by_role_and_label(Role::ListBox, "Project files");
    let named = move |label: &str| match label.strip_suffix(name) {
        Some(folder) => folder.is_empty() || folder.ends_with('/'),
        None => false,
    };
    rows.query_all_by_role(Role::ListBoxOption)
        .find(|n| n.accesskit_node().label().is_some_and(|l| named(&l)))
        .unwrap_or_else(|| panic!("no file {name}"))
}

/// Clicks a file beside the text.
pub fn open_in_tree(harness: &mut H, name: &str) {
    region(harness, "Project files");
    file_row(harness, name).click();
    harness.run();
}

/// Shows the file `path` ("imports/theme.nss") in the Files tab: its folder, then its row.
pub fn show_file(h: &mut H, path: &str) {
    if h.state().tab() != Tab::Files {
        open_tab(h, Tab::Files);
    }
    let (list, name) = match path.rsplit_once('/') {
        Some((folder, name)) => {
            click_in_list(h, "Project", folder);
            ("Files in folder", name)
        }
        None => ("Project", path),
    };
    click_in_list(h, list, name);
}

/// Clicks the row `name` of the list `list`.
pub fn click_in_list(h: &mut H, list: &str, name: &str) {
    reach_in_list(h, list, name);
    let row = |h: &H, act: &dyn Fn(&Node)| {
        let list = h.get_by_role_and_label(Role::ListBox, list);
        act(&list.get_by_role_and_label(Role::ListBoxOption, name));
    };
    row(h, &|n| n.scroll_to_me());
    h.run();
    row(h, &|n| n.click());
    h.run();
}

/// The rows of the list `name`, each with what is said of it.
pub fn list_rows(h: &H, name: &str) -> Vec<(String, String)> {
    let list = h.get_by_role_and_label(Role::ListBox, name);
    list.query_all_by_role(Role::ListBoxOption)
        .map(|n| {
            let n = n.accesskit_node();
            let about = n.data().description().unwrap_or_default().to_string();
            (n.label().unwrap_or_default(), about)
        })
        .collect()
}

/// All the text of the part of the window called `name`, in its order.
pub fn text_in(h: &H, name: &str) -> String {
    let parts = h.get_by_label(name);
    let text = parts.children_recursive().filter_map(|n| {
        let n = n.accesskit_node();
        n.value()
            .filter(|_| n.role() == Role::Label)
            .or_else(|| n.label())
    });
    text.collect::<Vec<_>>().join(" ")
}

pub fn open_develop(harness: &mut H) {
    open_in_tree(harness, "develop.nss");
}

/// Types at the caret, in the Text tab.
pub fn type_in_editor(harness: &mut H, text: &str) {
    open_tab(harness, Tab::Text);
    harness.get_by_role(Role::MultilineTextInput).focus();
    harness.run();
    harness
        .get_by_role(Role::MultilineTextInput)
        .type_text(text);
    harness.run();
}

pub fn active_text(harness: &H) -> String {
    let app = harness.state();
    let path = app.active().unwrap();
    app.workspace()
        .unwrap()
        .doc(path)
        .unwrap()
        .text()
        .to_string()
}

pub fn has_tab(harness: &H, label: &str) -> bool {
    harness.get_by_label("Tabs").query_by_label(label).is_some()
}

pub fn request_close(harness: &mut H) {
    harness
        .input_mut()
        .viewports
        .entry(ViewportId::ROOT)
        .or_default()
        .events
        .push(ViewportEvent::Close);
    harness.step();
}

/// One tick of the app while its window is minimised, as eframe runs it: only `App::logic`, and no
/// pass. The commands it sends.
pub fn tick_minimised(h: &mut H, events: Vec<ViewportEvent>) -> Vec<ViewportCommand> {
    let window = egui::ViewportInfo {
        minimized: Some(true),
        events,
        ..Default::default()
    };
    let mut input = egui::RawInput::default();
    input.viewports.insert(ViewportId::ROOT, window);
    let mut frame = eframe::Frame::_new_kittest();
    let ctx = h.ctx.clone();
    let mut out = ctx.run_logic(&input, |ctx| {
        eframe::App::logic(h.state_mut(), ctx, &mut frame);
    });
    out.viewport_commands
        .remove(&ViewportId::ROOT)
        .unwrap_or_default()
}

/// Closes the minimised window: it has to stay, and to come up for what is asked or said.
pub fn close_minimised(h: &mut H) {
    let sent = tick_minimised(h, vec![ViewportEvent::Close]);
    for command in [
        ViewportCommand::CancelClose,
        ViewportCommand::Minimized(false),
        ViewportCommand::Focus,
    ] {
        assert!(sent.contains(&command), "no {command:?} in {sent:?}");
    }
}

pub fn sent_commands(harness: &H) -> Vec<ViewportCommand> {
    harness.output().viewport_output[&ViewportId::ROOT]
        .commands
        .clone()
}

/// Text in the status bar, joined.
pub fn status_text(harness: &H) -> String {
    harness
        .get_by_label("Status bar")
        .children_recursive()
        .filter_map(|n| {
            let n = n.accesskit_node();
            // A `Role::Label` keeps its text in `value`.
            n.label().or_else(|| n.value())
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// The messages a screen reader says by itself, each with its node: it says one when that is new or
/// has another text.
pub fn live(h: &H) -> Vec<(String, Live, String)> {
    let nodes = h.root().children_recursive();
    let live = nodes.filter_map(|n| {
        let n = n.accesskit_node();
        let text = n.value().or_else(|| n.label()).unwrap_or_default();
        // The runs of a label's text count as live with it.
        (n.live() != Live::Off && n.role() != Role::TextRun)
            .then(|| (format!("{:?}", n.id()), n.live(), text))
    });
    live.collect()
}

/// Writes `text` to `path` behind the editor's back and delivers the change
/// as the watcher would.
pub fn change_on_disk(harness: &mut H, path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .handle_fs_change(FsChange::Modified(path.to_path_buf()));
    harness.run();
}

/// Fails with the reason when this process may not create symlinks. Tests that need a real
/// symlink are `#[ignore]`d, so a run says it left them out. CI runs them; the README has the
/// command, for a machine with Developer Mode on.
pub fn require_symlinks(dir: &Path) {
    assert!(
        can_symlink(dir),
        "this process can't make symlinks: turn on Developer Mode"
    );
}

/// Whether this process may create symlinks inside `dir` (Windows needs developer mode or
/// elevation). Creates and removes a probe link inside `dir`.
fn can_symlink(dir: &Path) -> bool {
    let target = dir.join("symlink-probe-target");
    let link = dir.join("symlink-probe-link");
    if std::fs::create_dir_all(&target).is_err() {
        return false;
    }
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_dir(&target, &link).is_ok();
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&target, &link).is_ok();
    if made {
        let _ = std::fs::remove_dir(&link);
    }
    let _ = std::fs::remove_dir(&target);
    made
}

/// Creates a directory junction at `link` to `target` (no privilege needed). Only for
/// tempdirs. Returns whether it worked.
#[cfg(windows)]
pub fn make_junction(target: &Path, link: &Path) -> bool {
    std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// No such computer exists.
pub const SHARE: &str = r"\\nss-editor-test.invalid\share";

/// Makes `dir` a link to the folder `target`, also one that `mklink` refuses: on a share, or by way
/// of a link to one.
#[cfg(windows)]
pub fn link_to(dir: &Path, target: &str) {
    let real = match target.strip_prefix(r"\\") {
        Some(share) => format!(r"\??\UNC\{share}"),
        None => format!(r"\??\{target}"),
    };
    link_by(dir, &real, target);
    assert_eq!(std::fs::read_link(dir).unwrap(), Path::new(target));
}

/// Turns `dir` into a link to the folder `target` by the name of its device. The app takes any
/// device for another machine; this one can be read, so following the link shows.
#[cfg(windows)]
pub fn link_by_device(dir: &Path, target: &Path) {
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

#[cfg(windows)]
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

/// Creates a symlink at `link` to `target` (a directory link when `dir`). Only for tempdirs.
pub fn make_link(target: &Path, link: &Path, dir: bool) {
    #[cfg(windows)]
    {
        if dir {
            std::os::windows::fs::symlink_dir(target, link).unwrap();
        } else {
            std::os::windows::fs::symlink_file(target, link).unwrap();
        }
    }
    #[cfg(unix)]
    {
        let _ = dir;
        std::os::unix::fs::symlink(target, link).unwrap();
    }
}

/// Has the refresh that an edit is owed run now, and the preview built after it. After
/// [`hold_refresh`] none runs, however long one waits.
pub fn settle(h: &mut H) {
    use std::time::Duration;
    let set = |h: &mut H, delay| {
        if let Some(ws) = h.state_mut().workspace_mut() {
            ws.set_refresh_delay(delay);
        }
    };
    let delay = h.state().workspace().map(Workspace::refresh_delay);
    let delay = delay.filter(|delay| *delay != Duration::MAX);
    if delay.is_some() {
        set(h, Duration::ZERO);
    }
    h.run();
    if let Some(delay) = delay {
        set(h, delay);
    }
}

/// No refresh runs from now on: what an edit leaves out of date stays so.
pub fn hold_refresh(harness: &mut H) {
    let ws = harness.state_mut().workspace_mut().unwrap();
    ws.set_refresh_delay(std::time::Duration::MAX);
}

/// After [`hold_refresh`]: refreshes run as they do for a user.
pub fn resume_refresh(harness: &mut H) {
    let ws = harness.state_mut().workspace_mut().unwrap();
    ws.set_refresh_delay(nss_editor::workspace::REFRESH_DELAY);
}

/// After [`hold_refresh`]: a click at `at` during which the refresh comes due, in the frame of the
/// press or (`late`) in that of the release, as on a slow machine.
pub fn click_as_refresh_comes(h: &mut H, at: egui::Pos2, late: bool) {
    h.hover_at(at);
    h.step();
    for pressed in [true, false] {
        if pressed != late {
            let ws = h.state_mut().workspace_mut().unwrap();
            ws.set_refresh_delay(std::time::Duration::ZERO);
        }
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    h.run();
}

/// Two clicks at `at` in one frame: the harness' frames are longer than a double click may take.
pub fn double_click(h: &mut H, at: egui::Pos2) {
    h.hover_at(at);
    h.run();
    for pressed in [true, false, true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run();
}

/// Shows the form in the Text tab, which a narrow window has behind a button.
pub fn show_form(h: &mut H) {
    if h.query_by_label("Form of the entry").is_some() {
        h.get_by_label("Form of the entry").click();
        h.run();
    }
}

/// Clicks `label` where it is scrolled into view, as a user does.
pub fn click_in_form(h: &mut H, label: &str) {
    show_form(h);
    h.get_by_label(label).scroll_to_me();
    h.run();
    h.get_by_label(label).click();
    h.run();
}

/// Where the status bar starts.
pub fn status_top(h: &H) -> f32 {
    let bar = h.get_by_label("Status bar");
    let parts = bar.children_recursive();
    let tops = parts.filter_map(|n| n.accesskit_node().bounding_box());
    tops.map(|b| b.y0 as f32).fold(f32::INFINITY, f32::min)
}

/// The open page of "Add property" or the icon picker, by its heading, which is its name too.
fn open_page<'h>(h: &'h H, heading: &str) -> Option<Node<'h>> {
    let mut nodes = h.root().children_recursive();
    nodes.find(|n| {
        let n = n.accesskit_node();
        let label = n.label().unwrap_or_default();
        n.role() != Role::Label && label.starts_with(heading)
    })
}

pub fn add_page(h: &H) -> Option<Node<'_>> {
    open_page(h, "Add to '")
}

pub fn icon_page(h: &H) -> Option<Node<'_>> {
    open_page(h, "Icon for '")
}

/// Opens the page of "Add property" and chooses `name` ("Tip, Basic") there.
pub fn choose_property(h: &mut H, name: &str) {
    click_in_form(h, "Add property");
    let (_, group) = name.rsplit_once(", ").expect("a property and its group");
    for row in [group, name] {
        h.get_by_role_and_label(Role::ListBoxOption, row)
            .scroll_to_me();
        h.run();
        h.get_by_role_and_label(Role::ListBoxOption, row).click();
        h.run();
    }
}

/// Adds the property `name` ("Tip, Basic") to the shown form through its page, with `value` typed
/// into its text field, or as it starts (an empty `value`).
pub fn add_property(h: &mut H, name: &str, value: &str) {
    choose_property(h, name);
    if !value.is_empty() {
        let field = [Role::TextInput, Role::MultilineTextInput];
        let field = |h: &H| {
            let page = add_page(h).unwrap();
            let all = page.children_recursive();
            all.filter(|n| field.contains(&n.accesskit_node().role()))
                .last()
                .map(|n| n.accesskit_node().id())
        };
        let id = field(h).expect("a text field");
        let page = |h: &H, act: &dyn Fn(&Node)| {
            let page = add_page(h).unwrap();
            let mut all = page.children_recursive();
            act(&all.find(|n| n.accesskit_node().id() == id).unwrap());
        };
        page(h, &|n| n.focus());
        h.run();
        page(h, &|n| n.type_text(value));
        h.run();
    }
    h.get_by_label("Add").click();
    h.run();
}

/// The outlines drawn around `rect`, a widget's place: within the 3 points a ring may be off it.
pub fn outlines(harness: &H, rect: egui::Rect) -> Vec<egui::Stroke> {
    let near = |a: egui::Pos2, b: egui::Pos2| (a - b).abs().max_elem() <= 3.0;
    let shapes = harness.output().shapes.iter();
    shapes
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if near(r.rect.min, rect.min) && near(r.rect.max, rect.max) => {
                Some(r.stroke)
            }
            _ => None,
        })
        .filter(|s| !s.is_empty())
        .collect()
}

/// Edits `file` as a form does.
pub fn insert_at_start(h: &mut H, file: &Path, text: &str) {
    let edit = nss_model::edit::TextEdit {
        range: rowan::TextRange::empty(0.into()),
        insert: text.into(),
    };
    h.state_mut()
        .edit_file(file, nss_editor::document::EditKind::Other, |_| vec![edit])
        .unwrap();
}

/// What a screen reader can go to without being told what it is: widgets that take the focus and
/// have no name, or a role that says nothing. The fields of egui's own colour picker for the
/// pointer are left out (the numbers above them have names).
pub fn unnamed_widgets(h: &H) -> Vec<String> {
    let fits = |role| {
        matches!(
            role,
            Role::Button
                | Role::CheckBox
                | Role::ColorWell
                | Role::ComboBox
                | Role::Link
                | Role::ListBoxOption
                | Role::MenuItem
                | Role::MultilineTextInput
                | Role::RadioButton
                | Role::Slider
                | Role::SpinButton
                | Role::Splitter
                | Role::Tab
                | Role::TextInput
        )
    };
    let picker = h.query_by_role_and_label(Role::Unknown, "Hue").is_some();
    let nodes = h.root().children_recursive();
    let found = nodes.filter_map(|n| {
        let at = n.accesskit_node();
        let role = at.role();
        let takes_focus = at.data().supports_action(egui::accesskit::Action::Focus);
        if !takes_focus || (picker && role == Role::Unknown) {
            return None;
        }
        let name = at.label().unwrap_or_default();
        // A sign is no name, if a font has it or not.
        let is_said = name.chars().any(char::is_alphanumeric) || name == "*";
        let place = at.bounding_box();
        (!fits(role) || !is_said).then(|| format!("{role:?} {name:?} at {place:?}"))
    });
    found.collect()
}
