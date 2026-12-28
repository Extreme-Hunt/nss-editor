//! Harness and fixture helpers shared by the UI test binaries. Each binary
//! uses a different subset.
#![allow(dead_code)]

pub mod raster;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::accesskit::Role;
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
    harness
}

/// Runs frames until nothing runs beside the window either: what opens or is copied is there, and
/// the files on disk were looked at.
pub fn wait(h: &mut H) {
    h.run();
    while h.state_mut().finish_work() {
        h.run();
    }
}

/// Opens the project in `root`; with unsaved changes the question about them is up then.
pub fn open_project(h: &mut H, root: &Path) {
    h.state_mut().open_project(root);
    wait(h);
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
/// symlink are `#[ignore]`d, so a run says it left them out; with Developer Mode on, run them
/// with `cargo test -p nss-editor --test relink --test install_state --test ui_apply -- --ignored`.
pub fn require_symlinks(dir: &Path) {
    assert!(
        can_symlink(dir),
        "this process can't make symlinks: turn on Developer Mode"
    );
}

/// Whether this process may create symlinks inside `dir` (Windows needs developer mode or
/// elevation). Creates and removes a probe link inside `dir`.
pub fn can_symlink(dir: &Path) -> bool {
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

/// Waits out the workspace refresh debounce (and the preview rebuild after it).
pub fn settle(harness: &mut H) {
    std::thread::sleep(std::time::Duration::from_millis(200));
    harness.run();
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
