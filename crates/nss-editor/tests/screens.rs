//! Pictures of the real window, drawn without showing it, to look at after a change:
//! `cargo test -p nss-editor --test screens -- --ignored` writes them to `target/screens/`.

mod common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use common::raster::shot;
use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Selection, Tab};
use nss_editor::ask::{AskPath, Question};
use nss_editor::config::Look;
use nss_editor::install::history::LinkSet;
use nss_editor::install::{Elevate, Elevation, ExecReport, FoundBy, Install, PlanFile, RelinkPlan};
use nss_editor::work::Progress;
use nss_model::locate::entry_at;
use rowan::TextSize;

/// A made-up project with a bit of everything: submenus, separators, conditions, a rule, a theme
/// and a problem.
const FILES: [(&str, &[u8]); 4] = [
    (
        "shell.nss",
        b"settings\n{\n\tpriority=1\n\tshowdelay=200\n}\n\nimport 'imports/theme.nss'\n\
import 'imports/tools.nss'\n\n// Kept at the top\nmenu(title='New' pos=top image=\\uE17C)\n{\n\
\titem(title='Text file' cmd='notepad.exe')\n\tseparator\n\
\titem(title='Folder' where=sel.count>0 cmd=io.dir.create('New folder'))\n}\n\
item(title='Copy path' cmd=command.copy(sel.path))\n",
    ),
    (
        "imports/theme.nss",
        b"theme\n{\n\tname=\"modern\"\n\tdark=true\n\tview=view.medium\n}\n",
    ),
    (
        "imports/tools.nss",
        b"$editor='C:\\Users\\example\\Apps\\editor.exe'\n\n\
modify(find='Properties' pos=bottom)\n\n\
menu(title='Tools' type='file|dir' image=\\uE0F6)\n{\n\
\titem(title='Edit' cmd=editor args='\"@sel.path\"')\n\
\titem(title='Edit all' mode='multiple' where=key.shift() cmd=editor)\n\
\titem(titel='Misspelt' cmd='calc.exe')\n}\n",
    ),
    ("unused.nss", b"item(title='Old tool' cmd='a.exe')\n"),
];

/// A menu with submenus in submenus, conditions, what is left out, and icons of every kind.
const DEEP: &str = "import 'imports/theme.nss'\n\n\
menu(title='File manage' image=\\uE8B7)\n{\n\
\tmenu(title='Copy path' image=\\uE8C8)\n\t{\n\
\t\titem(title='Copy several paths' where=sel.count>0 image=\\uE8C8 cmd=command.copy(sel))\n\
\t\titem(title='Path' image=[\\uE8C8, image.color1] cmd=command.copy(sel.path))\n\
\t\titem(title='File extension' where=sel.count>3 cmd=command.copy(sel.file.ext))\n\
\t\tseparator\n\
\t\titem(title='A title that is much too long for the column it is in' cmd='a.exe')\n\t}\n\
\titem(title='Take ownership' image=[\\uE7EF, image.color2] cmd='a.exe')\n\
\tmenu(title='Show or hide' image=icon.settings) { item(title='Hidden files' cmd='a.exe') }\n\
\tmenu(title='Empty') {}\n}\n\
menu(title='Develop' image='<svg viewBox=\"0 0 16 16\"><path fill=\"@image.color1\" d=\"M1 1h14v3H1z\"/><path fill=\"@image.color2\" d=\"M1 6h14v9H1z\"/></svg>') { item(title='Editor' cmd='a.exe') }\n\
item(title='Only on the taskbar' type='taskbar' cmd='a.exe')\n\
separator(type='taskbar')\n\
item(title='Open in editor' where=sel.count>0 image=#d05a2b cmd='a.exe')\n";

/// The project in the given look at 1280x800, the size the window opens in. Its folder is in
/// `target`, not in the user's temp folder: the window shows the path, which has a name in it.
fn open(look: Look) -> (tempfile::TempDir, H) {
    open_with(look, |app| app)
}

/// [`open`], with the app changed by `setup` first.
fn open_with(look: Look, setup: impl FnOnce(App) -> App) -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let root = td.path().join("My menu");
    for (rel, text) in FILES {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let mut app = App::new(Some(root), None);
    // `setup` looks at the project.
    app.finish_work();
    let mut h = harness_with_icons(setup(app));
    resize(&mut h, vec2(1280.0, 800.0));
    h.state_mut().set_look(look);
    h.run();
    (td, h)
}

/// The sizes everything is looked at in: the one the window opens in, narrow ones, of which the last
/// but one is what 200 % zoom leaves of 1280 points (a page has one of its columns there), and a
/// large one.
const SIZES: [egui::Vec2; 5] = [
    vec2(1280.0, 800.0),
    vec2(900.0, 700.0),
    ZOOMED,
    SMALLEST,
    vec2(1920.0, 1080.0),
];
const ZOOMED: egui::Vec2 = vec2(640.0, 400.0);
/// The smallest the window can be made.
const SMALLEST: egui::Vec2 = vec2(480.0, 320.0);

/// Gives the window `size`, with the zoom that goes with it.
fn resize(h: &mut H, size: egui::Vec2) {
    h.set_pixels_per_point(if size.x == ZOOMED.x { 2.0 } else { 1.0 });
    // egui scales the size it was given once, in the frame after the zoom changed.
    h.step();
    h.set_size(size);
    h.step();
    h.step();
}

/// Does what needs more rows in sight than the window has: only those are there to click.
fn in_high_window(h: &mut H, act: impl FnOnce(&mut H)) {
    let size = h.ctx.content_rect().size();
    h.set_size(vec2(size.x, 1600.0));
    h.run();
    act(h);
    h.set_size(size);
    h.run();
}

const LOOKS: [(Look, &str); 2] = [(Look::Light, "light"), (Look::Dark, "dark")];

/// Every tab with something selected.
#[test]
#[ignore = "writes pictures to look at"]
fn every_tab() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open(look);
        menu_row(&mut h, "New").click();
        h.run();
        open_tab(&mut h, Tab::Rules);
        list_row(&h, "Properties").click();
        h.run();
        for size in SIZES {
            resize(&mut h, size);
            for tab in Tab::ALL {
                open_tab(&mut h, tab);
                let tab = tab.name().to_lowercase();
                shot(&mut h, &format!("tab-{tab}-{}-{name}", size.x));
            }
        }
    }
}

/// The top bar with all it can hold: unsaved files, an install, a long name.
#[test]
#[ignore = "writes pictures to look at"]
fn a_full_bar() {
    let inst = tempfile::tempdir().unwrap();
    for (look, name) in LOOKS {
        let install = Install {
            dir: inst.path().to_path_buf(),
            found_by: FoundBy::Manual,
            config_override: None,
        };
        // Apply is on for the install its helper finds.
        let (_td, mut h) = open_with(look, |app| {
            let found = install.clone();
            app.with_helper_detector(move || Some(found.clone()))
                .with_install(Some(install))
        });
        h.state_mut().set_scenario("Folder background");
        open_tab(&mut h, Tab::Text);
        type_in_editor(&mut h, " ");
        for width in SIZES.map(|s| s.x) {
            resize(&mut h, vec2(width, 800.0));
            h.run();
            shot(&mut h, &format!("bar-{width}-{name}"));
        }
    }
}

/// The page of the simulated right-click: a file, several, the desktop, a saved one, that one
/// changed and being saved again, and the menu that a narrow window has for itself.
#[test]
#[ignore = "writes pictures to look at"]
fn situation() {
    let saved = "[[scenario]]\nname = 'Two photos'\ntarget = 'file'\n\
paths = ['C:\\Users\\example\\Pictures\\lake.png', 'C:\\Users\\example\\Pictures\\hill.png']\n\n\
[[scenario]]\nname = 'Old laptop'\ntarget = 'dir'\npaths = ['D:\\Work']\nwindows_build = 19045\n";
    for (look, name) in LOOKS {
        let (_td, mut h) = open_with(look, |app| {
            let root = app.workspace().unwrap().root().to_path_buf();
            std::fs::write(root.join("shell.nss"), DEEP).unwrap();
            std::fs::create_dir(root.join(".nss-editor")).unwrap();
            std::fs::write(root.join(".nss-editor/scenarios.toml"), saved).unwrap();
            App::new(Some(root), None)
        });
        for size in SIZES {
            resize(&mut h, size);
            h.run();
            let narrow = size.x < 900.0;
            let back = |h: &mut H| {
                if narrow {
                    h.get_by_label("Back").click();
                    h.run();
                }
            };
            let look_at = |h: &mut H, what: &str| {
                settle(h);
                shot(h, &format!("situation-{what}-{}-{name}", size.x));
            };
            let press = |h: &mut H, what: &str| {
                h.get_by_label(what).scroll_to_me();
                h.run();
                h.get_by_label(what).click();
                h.run();
            };
            h.get_by_label("Top bar")
                .get_by_label_contains("Right-click on")
                .click();
            h.run();
            if narrow {
                look_at(&mut h, "places");
            }
            click_in_list(&mut h, "Right-click on", "File");
            look_at(&mut h, "file");
            back(&mut h);
            click_in_list(&mut h, "Right-click on", "Desktop");
            look_at(&mut h, "desktop");
            back(&mut h);
            click_in_list(&mut h, "Saved", "Two photos");
            look_at(&mut h, "saved");
            press(&mut h, "Shift");
            look_at(&mut h, "unsaved");
            if narrow {
                press(&mut h, "See the menu");
                look_at(&mut h, "menu");
                back(&mut h);
            }
            press(&mut h, "Save as…");
            press(&mut h, "Save");
            look_at(&mut h, "replace");
            press(&mut h, "Cancel");
            press(&mut h, "Return to 'Two photos'");
            h.get_by_label("Top bar")
                .get_by_label_contains("Right-click on")
                .click();
            h.run();
        }
    }
}

/// The Preview tab: a deep path on each backdrop, what is hidden, several selected, one of Windows'
/// entries, and a situation the bar has no button for.
#[test]
#[ignore = "writes pictures to look at"]
fn preview() {
    // Hills under a sky, in place of anybody's wallpaper.
    let wall = image::RgbImage::from_fn(640, 400, |x, y| {
        let hill = 250.0 + 40.0 * (x as f32 / 90.0).sin();
        match y as f32 > hill {
            true => image::Rgb([40, 110 + (x / 16) as u8, 90]),
            false => image::Rgb([90 + (y / 3) as u8, 140 + (y / 4) as u8, 220]),
        }
    });
    let settle = |h: &mut H| {
        settle(h);
        while h.state().backdrop_loading() {
            settle(h);
        }
    };
    // In a small window it can be out of sight.
    let press = |h: &mut H, region: &str, name: &str| {
        h.get_by_label(region).get_by_label(name).scroll_to_me();
        h.run();
        h.get_by_label(region).get_by_label(name).click();
        settle(h);
    };
    for (look, name) in LOOKS {
        let (td, mut h) = open_with(look, |app| {
            let root = app.workspace().unwrap().root().to_path_buf();
            std::fs::write(root.join("shell.nss"), DEEP).unwrap();
            let saved = "[[scenario]]\nname = 'Recycle bin'\ntarget = 'recyclebin'\npaths = []\n";
            std::fs::create_dir(root.join(".nss-editor")).unwrap();
            std::fs::write(root.join(".nss-editor/scenarios.toml"), saved).unwrap();
            App::new(Some(root), None)
        });
        let picture = td.path().join("wall.png");
        wall.save(&picture).unwrap();
        let system = nss_eval::FakeSystem::new().with_wallpaper(picture.to_str().unwrap());
        h.state_mut().set_system(Box::new(system));
        let shell = td.path().join("My menu").join("shell.nss");
        for size in SIZES {
            resize(&mut h, size);
            open_tab(&mut h, Tab::Preview);
            h.state_mut().set_scenario("File");
            h.run();
            let bar = "Situation bar";
            let shot = |h: &mut H, what: &str| {
                settle(h);
                shot(h, &format!("preview-{what}-{}-{name}", size.x));
            };
            let select = |h: &mut H, title: &str| {
                let at = DEEP.find(&format!("title='{title}'")).unwrap();
                select_at(h, &shell, at);
            };
            select(&mut h, "Path");
            for backdrop in ["Wallpaper", "Dark", "Light"] {
                press(&mut h, bar, &format!("{backdrop} backdrop"));
                shot(&mut h, &format!("deep-{}", backdrop.to_lowercase()));
            }
            select(&mut h, "Only on the taskbar");
            shot(&mut h, "hidden");
            select(&mut h, "Open in editor");
            press(&mut h, bar, "Several selected");
            press(&mut h, bar, "Shift held");
            shot(&mut h, "several");
            press(&mut h, bar, "Desktop");
            shot(&mut h, "desktop");
            h.state_mut().set_scenario("Recycle bin");
            h.run();
            shot(&mut h, "recycle-bin");
            h.state_mut().set_scenario("File");
            h.run();
            press(&mut h, "Menu preview", "Cut");
            shot(&mut h, "windows");
            h.state_mut().set_scenario("Taskbar");
            h.run();
            shot(&mut h, "windows-absent");
        }
    }
}

/// The ways to open a project: a recent one, one that is gone, the active one, the first start, and
/// the page over an open project. The projects are in `target`, whose path has no name in it.
#[test]
#[ignore = "writes pictures to look at"]
fn the_start() {
    let td = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let cfg = td.path().join("cfg");
    let project = |name: &str| {
        let root = td.path().join("Projects").join(name);
        for (rel, text) in FILES {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        std::fs::write(root.join("shell.nss"), DEEP).unwrap();
        root
    };
    let live = project("Everyday menu");
    let old = project("Old laptop menu");
    for path in [&old, &live, &project("My menu")] {
        nss_editor::config::push_recent(&cfg, path).unwrap();
    }
    std::fs::remove_dir_all(&old).unwrap();
    let install = Install {
        dir: td.path().join("install"),
        found_by: FoundBy::Manual,
        config_override: Some(live.join("shell.nss")),
    };
    let look_at = |h: &mut H, what: &str| {
        // What is asked of a project is read in the background.
        for _ in 0..100 {
            settle(h);
            if h.query_by_label_contains("being read").is_none() {
                break;
            }
        }
        assert!(h.query_by_label_contains("being read").is_none());
        shot(h, &format!("start-{what}"));
    };
    for (look, name) in LOOKS {
        for size in SIZES {
            let narrow = size.x < 900.0;
            let start = |cfg: Option<&Path>, install: Option<Install>| {
                let app = App::new(None, cfg.map(Path::to_path_buf)).with_install(install);
                let mut h = harness_with_icons(app);
                resize(&mut h, size);
                h.state_mut().set_look(look);
                h.run();
                h
            };
            let at = format!("{}-{name}", size.x);
            let mut h = start(Some(&cfg), Some(install.clone()));
            look_at(&mut h, &format!("recent-{at}"));
            if narrow {
                click_in_list(&mut h, "Open a project", "Recent");
                look_at(&mut h, &format!("list-{at}"));
            }
            click_in_list(&mut h, "Recent", "My menu");
            look_at(&mut h, &format!("project-{at}"));
            if narrow {
                h.get_by_label("Back").click();
                h.run();
            }
            click_in_list(&mut h, "Recent", "Old laptop menu");
            look_at(&mut h, &format!("missing-{at}"));
            if narrow {
                for _ in 0..2 {
                    h.get_by_label("Back").click();
                    h.run();
                }
            }
            click_in_list(&mut h, "Open a project", "Active project");
            look_at(&mut h, &format!("active-{at}"));
            let mut h = start(Some(&cfg), None);
            click_in_list(&mut h, "Open a project", "Active project");
            look_at(&mut h, &format!("no-install-{at}"));
            let mut h = start(None, None);
            look_at(&mut h, &format!("welcome-{at}"));
            common::open_project(&mut h, &live);
            h.run();
            h.get_by_label("Project Everyday menu").click();
            h.run();
            look_at(&mut h, &format!("page-{at}"));
        }
    }
}

/// Runs nothing: says what the picture is to show, or nothing while there is a sender.
struct Told(Mutex<Receiver<Elevation>>);

impl Elevate for Told {
    fn relink(&self, plan: &PlanFile, _: Option<isize>) -> Elevation {
        // The real file is in the backup, however it ends.
        let plan: RelinkPlan =
            serde_json::from_str(&std::fs::read_to_string(&plan.path).unwrap()).unwrap();
        std::fs::create_dir_all(&plan.backup_dir).unwrap();
        std::fs::write(plan.backup_dir.join("shell.nss"), "// x\n").unwrap();
        let told = self.0.lock().unwrap().recv();
        told.unwrap_or(Elevation::Cancelled)
    }

    fn restart_explorer(&self, _: &Path, _: Option<isize>) -> std::io::Result<()> {
        unreachable!("nothing here restarts Explorer")
    }
}

/// A made-up project and install beside each other in `target`, whose path has no name in it.
/// Windows' dialog, which never comes.
struct NoDialog;

impl AskPath for NoDialog {
    fn ask(
        &self,
        _: Question,
        _: Option<isize>,
        progress: &Arc<Progress>,
    ) -> std::io::Result<Option<PathBuf>> {
        while progress.go_on().is_ok() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Ok(None)
    }
}

struct Stage {
    root: PathBuf,
    inst: PathBuf,
    data: PathBuf,
    td: tempfile::TempDir,
}

impl Stage {
    fn new() -> Stage {
        let td = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let at = |name: &str| td.path().join(name);
        let (root, inst, data) = (at("My menu"), at("Nilesoft Shell"), at("nss-editor"));
        for (rel, text) in FILES {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        std::fs::create_dir_all(inst.join("imports")).unwrap();
        for file in ["shell.dll", "shell.nss"] {
            std::fs::write(inst.join(file), "x").unwrap();
        }
        Stage {
            root,
            inst,
            data,
            td,
        }
    }

    /// Takes the misspelt line out, so that there is no problem.
    fn clean(&self) {
        let file = self.root.join("imports/tools.nss");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace("titel", "title")).unwrap();
    }

    fn app(&self, look: Look, found_by: FoundBy) -> (H, Sender<Elevation>) {
        let (tx, rx) = channel();
        let install = Install {
            dir: self.inst.clone(),
            found_by,
            config_override: None,
        };
        let found = install.clone();
        let app = App::new(Some(self.root.clone()), None)
            .with_helper_detector(move || Some(found.clone()))
            .with_install(Some(install))
            .with_elevator(Box::new(Told(Mutex::new(rx))))
            .with_data_dir(self.data.clone());
        let mut h = harness_with_icons(app);
        resize(&mut h, vec2(1280.0, 800.0));
        h.state_mut().set_look(look);
        h.run();
        (h, tx)
    }

    /// Earlier links of the install, for Switch back.
    fn earlier(&self) {
        let old = |project: &str| self.td.path().join(project);
        for (time, project) in [
            ("20261209-143005", "Everyday menu"),
            ("20261214-091240", "Old laptop menu"),
            ("20261221-201511", "My menu"),
        ] {
            let link = |name: &str| (name.to_string(), Some(old(project).join(name)));
            let set = LinkSet {
                time: time.into(),
                install_dir: self.inst.clone(),
                links: [link("imports"), link("shell.nss")].into(),
                folders: None,
                real: None,
            };
            nss_editor::install::history::record(&self.data, set, None).unwrap();
        }
    }
}

/// A picture at each size: in a narrow window of each column up to that with the details.
fn apply_shots(h: &mut H, what: &str, list: &str, name: &str) {
    for size in SIZES {
        resize(h, size);
        h.run();
        shot(h, &format!("apply-{what}-{}-{name}", size.x));
        if size.x >= 900.0 {
            continue;
        }
        let part = match list {
            "Checks" => "Check",
            "Entries" => "Changes",
            _ => "After",
        };
        // It opens on the list when something there warns.
        if h.query_by_role_and_label(Role::ListBox, "Parts").is_none() {
            while h.query_by_role_and_label(Role::ListBox, "Parts").is_none() {
                h.get_by_label("Back").click();
                h.run();
            }
            shot(h, &format!("apply-{what}-parts-{}-{name}", size.x));
        }
        click_in_list(h, "Parts", part);
        shot(h, &format!("apply-{what}-list-{}-{name}", size.x));
        let first = list_rows(h, list).remove(0).0;
        click_in_list(h, list, &first);
        shot(h, &format!("apply-{what}-details-{}-{name}", size.x));
    }
}

/// Apply before, while and after it runs. Nothing is run: a fake says how it went.
#[test]
#[ignore = "writes pictures to look at"]
fn applying() {
    for (look, name) in LOOKS {
        let open = |stage: &Stage, found_by| {
            let (mut h, tx) = stage.app(look, found_by);
            h.get_by_label("Apply…").click();
            h.run();
            (h, tx)
        };
        let stage = Stage::new();
        stage.clean();
        let (mut h, _tx) = open(&stage, FoundBy::Registry);
        apply_shots(&mut h, "changes", "Entries", name);

        let (mut h, _tx) = open(&stage, FoundBy::Registry);
        click_in_list(&mut h, "Parts", "After");
        shot(&mut h, &format!("apply-after-1280-{name}"));

        let stage = Stage::new();
        std::fs::write(stage.root.join("notes.txt"), "x").unwrap();
        let (mut h, _tx) = open(&stage, FoundBy::Default);
        apply_shots(&mut h, "warnings", "Checks", name);

        let stage = Stage::new();
        std::fs::write(stage.root.join("unused.nss"), "item(title='x'\n").unwrap();
        let (mut h, _tx) = stage.app(look, FoundBy::Registry);
        insert_at_start(&mut h, &stage.root.join("shell.nss"), "// x\n");
        h.get_by_label("Apply…").click();
        h.run();
        apply_shots(&mut h, "errors", "Checks", name);
        resize(&mut h, vec2(1280.0, 800.0));
        h.run();
        click_in_list(&mut h, "Checks", "Errors and warnings");
        shot(&mut h, &format!("apply-errors-counted-1280-{name}"));

        let stage = Stage::new();
        stage.clean();
        std::fs::remove_file(stage.inst.join("shell.nss")).unwrap();
        std::fs::remove_file(stage.root.join("unused.nss")).unwrap();
        std::fs::remove_dir(stage.inst.join("imports")).unwrap();
        assert!(make_junction(
            &stage.root.join("imports"),
            &stage.inst.join("imports")
        ));
        let (mut h, _tx) = stage.app(look, FoundBy::Registry);
        // To link it, too, takes a right that not every machine gives.
        std::fs::remove_file(stage.root.join("shell.nss")).unwrap();
        h.get_by_label("Apply…").click();
        h.run();
        apply_shots(&mut h, "live", "Entries", name);

        for (what, says) in [
            ("running", None),
            (
                "done",
                Some(Elevation::Done(ExecReport {
                    ok: true,
                    done: vec!["imports".into(), "shell.nss".into()],
                    failed: None,
                    rolled_back: false,
                    rollback_errors: Vec::new(),
                })),
            ),
            (
                "failed",
                Some(Elevation::Failed("the helper stopped midway".into())),
            ),
        ] {
            let stage = Stage::new();
            stage.clean();
            let (mut h, tx) = open(&stage, FoundBy::Registry);
            h.get_by_label("Apply (administrator)").click();
            h.step();
            h.step();
            let waits = says.is_none();
            if let Some(says) = says {
                tx.send(says).unwrap();
            }
            for _ in 0..200 {
                if waits || h.query_by_label("Close").is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                h.step();
            }
            for size in SIZES {
                resize(&mut h, size);
                for _ in 0..3 {
                    h.step();
                }
                shot(&mut h, &format!("apply-{what}-{}-{name}", size.x));
            }
        }
    }
}

/// Every dialog, and Restore, which Switch back leads to.
#[test]
#[ignore = "writes pictures to look at"]
fn dialogs() {
    for (look, name) in LOOKS {
        let at_sizes = |h: &mut H, what: &str| {
            for size in SIZES {
                resize(h, size);
                h.run();
                h.run();
                shot(h, &format!("dialog-{what}-{}-{name}", size.x));
            }
            resize(h, vec2(1280.0, 800.0));
            h.run();
        };
        let stage = Stage::new();
        stage.earlier();
        let (mut h, _tx) = stage.app(look, FoundBy::Registry);
        for (item, what) in [
            ("Reload Shell…", "reload"),
            ("Install folder…", "install"),
            ("Switch back…", "switch-back"),
        ] {
            open_more(&mut h, &["Shell", item]);
            at_sizes(&mut h, what);
            if what == "switch-back" {
                h.get_by_label("Restore").click();
                h.run();
                at_sizes(&mut h, "then-restore");
            }
            h.key_press(Key::Escape);
            h.run();
        }

        let (mut h, _tx) = stage.app(look, FoundBy::Registry);
        for file in ["shell.nss", "imports/tools.nss"] {
            insert_at_start(&mut h, &stage.root.join(file), "// mine\n");
        }
        h.run();
        request_close(&mut h);
        h.run();
        at_sizes(&mut h, "unsaved");
        h.key_press(Key::Escape);
        h.run();
        let file = stage.root.join("imports/tools.nss");
        let text = std::fs::read_to_string(&file).unwrap();
        change_on_disk(&mut h, &file, &text.replace("Tools", "My tools"));
        at_sizes(&mut h, "conflict");
        h.get_by_label("View diff").click();
        h.run();
        at_sizes(&mut h, "conflict-diff");
        // Another project: the watcher tells of the first change once more.
        let stage = Stage::new();
        let (mut h, _tx) = stage.app(look, FoundBy::Registry);
        let file = stage.root.join("shell.nss");
        insert_at_start(&mut h, &file, "// mine\n");
        std::fs::remove_file(&file).unwrap();
        let ws = h.state_mut().workspace_mut().unwrap();
        ws.handle_fs_change(nss_editor::workspace::FsChange::Removed(file));
        h.run();
        at_sizes(&mut h, "deleted");
        drop(h);

        let stage = Stage::new();
        let mut ws = nss_editor::workspace::Workspace::open(&stage.root).unwrap();
        let now = std::time::Instant::now();
        for file in ["shell.nss", "imports/tools.nss"] {
            let doc = ws.doc_mut(&stage.root.join(file)).unwrap();
            let text = "// mine\n".to_string();
            doc.set_text(text, nss_editor::document::EditKind::Other, now);
        }
        let mut kept = nss_editor::recovery::Recovery::new(&stage.data);
        kept.write(Some(&ws), now).unwrap();
        drop(kept);
        let (mut h, _tx) = stage.app(look, FoundBy::Registry);
        at_sizes(&mut h, "recover");

        let stage = Stage::new();
        let app = App::new(Some(stage.root.clone()), None).with_ask(Box::new(NoDialog));
        let mut h = harness_with_icons(app);
        h.state_mut().set_look(look);
        h.run();
        open_more(&mut h, &["File", "Open folder…"]);
        while h.query_by_label("Waiting for Windows").is_none() {
            std::thread::sleep(std::time::Duration::from_millis(100));
            h.step();
        }
        at_sizes(&mut h, "waiting");
        h.get_by_label("Cancel").click();
        h.run();

        // Long enough to be seen, and then cancelled.
        let stage = Stage::new();
        for i in 0..4000 {
            std::fs::write(stage.root.join(format!("{i}.txt")), "x").unwrap();
        }
        let (mut h, _tx) = stage.app(look, FoundBy::Registry);
        for size in SIZES {
            resize(&mut h, size);
            h.run();
            let to = stage.data.join(format!("Copy {}", size.x));
            h.state_mut().copy_and_open(&to);
            while h.query_by_label_contains(" of 4").is_none() {
                h.step();
            }
            request_close(&mut h);
            h.run();
            shot(&mut h, &format!("dialog-copying-{}-{name}", size.x));
            h.get_by_label("Cancel").click();
            // Until what was copied is taken away again, no other copy starts.
            common::wait(&mut h);
        }
    }
}

/// Boxes to tick, and a row's menu with the ring around the entry that has the keyboard focus.
#[test]
#[ignore = "writes pictures to look at"]
fn menus() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open(look);
        for (what, path) in [
            ("more", &[][..]),
            ("edit", &["Edit"][..]),
            ("report", &["Report a problem"][..]),
        ] {
            open_more(&mut h, path);
            shot(&mut h, &format!("menu-{what}-{name}"));
            close_menus(&mut h);
        }
        resize(&mut h, vec2(640.0, 400.0));
        h.run();
        open_more(&mut h, &["Edit"]);
        shot(&mut h, &format!("menu-narrow-{name}"));
        let (_td, mut h) = open(look);
        menu_row(&mut h, "Copy path").focus();
        h.run();
        h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
        h.run();
        shot(&mut h, &format!("menu-row-{name}"));
    }
}

/// The drop mark over the preview: allowed, and refused (where the entry already is).
#[test]
#[ignore = "writes pictures to look at"]
fn a_drag() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open(look);
        open_tab(&mut h, Tab::Preview);
        let row = |h: &H, label: &str| h.get_by_label("Menu preview").get_by_label(label).rect();
        let (from, to) = (row(&h, "Copy path"), row(&h, "New"));
        h.hover_at(from.center());
        h.step();
        h.drag_at(from.center());
        h.step();
        for (what, at) in [
            ("allowed", to.center_top() + vec2(0.0, 4.0)),
            ("refused", from.center_bottom() - vec2(0.0, 4.0)),
        ] {
            h.hover_at(at);
            // The tooltip is laid out before it is drawn.
            for _ in 0..4 {
                h.step();
            }
            shot(&mut h, &format!("drag-{what}-{name}"));
        }
    }
}

#[test]
#[ignore = "writes pictures to look at"]
fn a_gradient() {
    let theme =
        b"theme\n{\n\tbackground.gradient.stop=[[0, #ff0000], [0.5, #808080], [1, #0a53a0]]\n}\n";
    for (look, name) in LOOKS {
        let (td, mut h) = open(look);
        open_tab(&mut h, Tab::Text);
        change_on_disk(&mut h, &td.path().join("My menu/imports/theme.nss"), {
            std::str::from_utf8(theme).unwrap()
        });
        open_in_tree(&mut h, "theme.nss");
        h.state_mut().set_cursor_byte(12);
        h.run();
        settle(&mut h);
        h.get_by_label("gradient stop 1").scroll_to_me();
        h.run();
        shot(&mut h, &format!("gradient-{name}"));
    }
}

/// The columns: a path of three, a Windows entry, a drag, an empty submenu and an empty project.
#[test]
#[ignore = "writes pictures to look at"]
fn columns() {
    for (look, name) in LOOKS {
        let (td, mut h) = open(look);
        change_on_disk(&mut h, &td.path().join("My menu/shell.nss"), DEEP);
        settle(&mut h);
        let click = |h: &mut H, label: &str| {
            in_high_window(h, |h| {
                column_row(h, label).click();
                h.run();
            });
        };
        for (width, height) in SIZES.map(|s| (s.x, s.y)) {
            let look_at = |h: &mut H, what: &str| {
                // Icon fonts come a frame late.
                settle(h);
                shot(h, &format!("columns-{what}-{width}-{name}"));
            };
            resize(&mut h, vec2(width, height));
            open_tab(&mut h, Tab::Preview);
            open_tab(&mut h, Tab::Menu);
            while h.query_by_label_contains("Back to").is_some() {
                h.get_by_label_contains("Back to").click();
                h.run();
            }
            click(&mut h, "Open, Windows");
            look_at(&mut h, "windows");
            if width < 900.0 {
                h.get_by_label_contains("Back to").click();
                h.run();
            }
            click(&mut h, "File manage");
            look_at(&mut h, "submenu");
            click(&mut h, "Copy path");
            click(&mut h, "Copy several paths, only sometimes");
            look_at(&mut h, "path");
            while h.query_by_label_contains("Back to").is_some() {
                h.get_by_label_contains("Back to").click();
                h.run();
            }
            click(&mut h, "File manage");
            click(&mut h, "Empty, not shown here");
            look_at(&mut h, "empty");
        }
        resize(&mut h, vec2(1280.0, 800.0));
        h.run();
        click(&mut h, "File manage");
        let (from, to) = (
            column_row(&h, "Develop").rect().center(),
            column_row(&h, "Take ownership").rect(),
        );
        h.hover_at(from);
        h.step();
        h.drag_at(from);
        h.step();
        for (what, at) in [
            ("after", to.center_bottom() - vec2(0.0, 4.0)),
            ("into", column_row(&h, "Copy path").rect().center()),
            ("refused", column_row(&h, "Develop").rect().center()),
        ] {
            h.hover_at(at);
            for _ in 0..4 {
                h.step();
            }
            shot(&mut h, &format!("columns-drag-{what}-{name}"));
        }
        let (td, mut h) = open(look);
        change_on_disk(
            &mut h,
            &td.path().join("My menu/shell.nss"),
            "// Nothing yet\n",
        );
        settle(&mut h);
        h.get_by_label("Add to Right-click menu").click();
        settle(&mut h);
        shot(&mut h, &format!("columns-nothing-{name}"));
    }
}

/// Entries whose details differ, by the name of the picture.
const DETAILS: [(&str, &str, &str); 8] = [
    (
        "item",
        "Copy several paths",
        "item(title='Copy several paths' type='~taskbar' mode=\"multiple\" where=sel.count > 1 cmd=command.copy(sel(false, \"\\n\")))",
    ),
    (
        "places",
        "Every mark",
        "item(title='Every mark' type='file|usb|desktop' cmd='a.exe' args='\"@sel.path\"')",
    ),
    (
        "computed",
        "Computed type",
        "item(title='Computed type' type=if(key.shift(), 'file', 'dir') where=sel.count==1 cmd='a.exe')",
    ),
    (
        "more",
        "Much is set",
        "item(title='Much is set' image=\\uE17C tip='What it does' keys='Ctrl+K' pos=top sep=both admin=true window=hidden vis=if(key.shift(), 'disable') cmd-line='/k dir')",
    ),
    (
        "elsewhere",
        "On none of the five",
        "item(title='On none of the five' type='recyclebin|computer|back.dir' cmd='a.exe')",
    ),
    ("submenu", "Tools", ""),
    (
        "inside",
        "In a submenu",
        "menu(title='Tools' type='file|dir' where=key.shift()) {\n\t\titem(title='In a submenu' where=sel.count>1 cmd='a.exe')\n\t}",
    ),
    ("separator", "separator", "separator"),
];

#[test]
#[ignore = "writes pictures to look at"]
fn details() {
    for (look, name) in LOOKS {
        let (td, mut h) = open(look);
        let entries: Vec<&str> = DETAILS.iter().map(|d| d.2).collect();
        let text = format!(
            "import 'imports/theme.nss'\n\nmenu(title='File manage')\n{{\n\t{}\n}}\n",
            entries.join("\n\t")
        );
        let file = td.path().join("My menu/shell.nss");
        change_on_disk(&mut h, &file, &text);
        settle(&mut h);
        for (width, height) in SIZES.map(|s| (s.x, s.y)) {
            resize(&mut h, vec2(width, height));
            for (what, title, _) in DETAILS {
                let find = match title {
                    "separator" => text.rfind("separator").unwrap(),
                    _ => text.find(&format!("title='{title}'")).unwrap(),
                };
                select_at(&mut h, &file, find);
                open_tab(&mut h, Tab::Preview);
                open_tab(&mut h, Tab::Menu);
                if width < 900.0 {
                    if h.query_by_label("Columns").is_none() {
                        h.get_by_label_contains("Back to").click();
                        h.run();
                    }
                    // An opened submenu has no row: its column is what shows.
                    if what == "submenu" {
                        h.get_by_label_contains("Details of").click();
                    } else {
                        h.get_all_by_role(Role::ListBoxOption)
                            .find(|n| n.accesskit_node().is_selected() == Some(true))
                            .unwrap()
                            .focus();
                        h.run();
                        h.key_press(Key::Enter);
                    }
                    h.run();
                }
                settle(&mut h);
                shot(&mut h, &format!("details-{what}-{width}-{name}"));
            }
            if width < 900.0 {
                h.get_by_label("Move up").scroll_to_me();
                h.run();
                shot(&mut h, &format!("details-end-{width}-{name}"));
            }
        }
    }
}

/// The rules for [`windows_entry`]: one moves an entry and another renames it, one hides one entry
/// and one more than that, and one goes by a title.
const RULES: &str = "modify(where=this.id==id.copy title='Duplicate' image=\\uE8C8)\n\
modify(find='\"copy\"' menu='File manage' pos=top)\n\
modify(where=this.id==id.print vis=hidden)\n\
modify(find='edit' vis=hidden)\n\
modify(find='properties' pos=indexof('Rename'))\n";

/// One of Windows' entries: as it is, renamed and moved, hidden, and while it is changed.
#[test]
#[ignore = "writes pictures to look at"]
fn windows_entry() {
    let shell = "import 'imports/theme.nss'\nimport 'imports/modify.nss'\n\n\
menu(title='File manage' image=\\uE8B7) { item(title='Take ownership' cmd='a.exe') }\n";
    let button = |h: &mut H, name: &str| {
        let details = h.get_by_label("Details panel");
        details.get_by_role_and_label(Role::Button, name).click();
        h.run();
    };
    let list = |h: &mut H, name: &str, choice: &str| {
        let details = h.get_by_label("Details panel");
        let list = details.get_by_role_and_label(Role::ComboBox, name);
        list.scroll_to_me();
        h.run();
        let details = h.get_by_label("Details panel");
        details.get_by_role_and_label(Role::ComboBox, name).click();
        h.run();
        h.get_by_role_and_label(Role::Button, choice).click();
        h.run();
    };
    for (look, name) in LOOKS {
        let (_td, mut h) = open_with(look, |app| {
            let root = app.workspace().unwrap().root().to_path_buf();
            std::fs::write(root.join("shell.nss"), shell).unwrap();
            std::fs::write(root.join("imports/modify.nss"), RULES).unwrap();
            App::new(Some(root), None)
        });
        for (width, height) in [(1280.0, 800.0), (640.0, 400.0), (480.0, 320.0)] {
            // Only the rows in sight are there to click: all of them are in a high window.
            let show = |h: &mut H, row: &str| {
                resize(h, vec2(1280.0, 1600.0));
                h.run();
                column_row(h, row).click();
                h.run();
                resize(h, vec2(width, height));
                h.run();
                h.key_press(Key::Enter);
                h.run();
            };
            let shot = |h: &mut H, what: &str| {
                settle(h);
                shot(h, &format!("windows-{what}-{width}-{name}"));
            };
            show(&mut h, "Cut, Windows");
            shot(&mut h, "plain");
            button(&mut h, "Rename it");
            shot(&mut h, "rename");
            h.key_press(Key::Escape);
            h.run();
            button(&mut h, "Move it");
            shot(&mut h, "move");
            h.key_press(Key::Space);
            h.run();
            shot(&mut h, "move-list");
            h.key_press(Key::Escape);
            h.run();
            list(&mut h, "Submenu", "File manage");
            list(&mut h, "Place", "After…");
            shot(&mut h, "move-after");
            h.key_press(Key::Escape);
            h.run();
            show(&mut h, "Rename, Windows");
            button(&mut h, "Rename it");
            h.event(eframe::egui::Event::Text("Change the name".into()));
            h.key_press(Key::Enter);
            h.run();
            shot(&mut h, "refused");
            h.key_press(Key::Escape);
            h.run();
            show(&mut h, "Print, Windows, not shown here");
            shot(&mut h, "hidden");
            h.get_by_label("Only on files").scroll_to_me();
            h.run();
            button(&mut h, "Only on files");
            shot(&mut h, "hidden-here");
            button(&mut h, "Everywhere but on the taskbar");
            show(&mut h, "Edit, Windows, not shown here");
            shot(&mut h, "hidden-by-more");
            show(&mut h, "File manage");
            show(&mut h, "Duplicate, Windows");
            shot(&mut h, "changed");
            if width > 900.0 {
                column_row(&h, "Duplicate, Windows").click_secondary();
                h.run();
                shot(&mut h, "row-menu");
                h.key_press(Key::Escape);
                h.run();
            } else {
                // Hidden by a rule of its own, near the top: in sight of the one column.
                h.key_press(Key::Escape);
                h.run();
                h.get_by_label_contains("Back to").click();
                h.run();
                let row = "Print, Windows, not shown here";
                column_row(&h, row).click_secondary();
                h.run();
                shot(&mut h, "row-menu");
                h.key_press(Key::Escape);
                h.run();
            }
        }
    }
}

/// [`DEEP`] with the entry at `needle` selected.
fn deep(look: Look, needle: &str) -> (tempfile::TempDir, H) {
    let (td, mut h) = open(look);
    let shell = td.path().join("My menu/shell.nss");
    change_on_disk(&mut h, &shell, DEEP);
    h.state_mut().set_scenario("File");
    settle(&mut h);
    select_at(&mut h, &shell, DEEP.find(needle).unwrap());
    (td, h)
}

/// "Add property": a group, a chosen one, a search, and a value that can't be written yet.
#[test]
#[ignore = "writes pictures to look at"]
fn adding_a_property() {
    for (look, name) in LOOKS {
        let list = "Properties to add";
        for size in SIZES {
            let (_td, mut h) = deep(look, "item(title='Copy several");
            h.get_by_label("Add property").scroll_to_me();
            h.run();
            h.get_by_label("Add property").click();
            h.run();
            resize(&mut h, size);
            h.run();
            let take = |h: &mut H, what: &str| shot(h, &format!("add-{what}-{}-{name}", size.x));
            take(&mut h, "open");
            click_in_list(&mut h, "Groups", "Command");
            take(&mut h, "group");
            click_in_list(&mut h, list, "Run as admin, Command");
            take(&mut h, "boolean");
            let narrow = size.x < 900.0;
            if narrow {
                h.key_press(Key::Escape);
                h.run();
                take(&mut h, "back");
            }
            click_in_list(&mut h, list, "Directory, Command");
            h.get_by_label("Value as expression").click();
            h.run();
            h.get_by_label("dir value").focus();
            h.run();
            h.get_by_label("dir value").type_text("(1 +");
            h.run();
            take(&mut h, "invalid");
            if narrow {
                for _ in 0..2 {
                    h.key_press(Key::Escape);
                    h.run();
                }
            }
            h.get_by_label("Search properties").focus();
            h.run();
            h.get_by_label("Search properties").type_text("folder");
            h.run();
            take(&mut h, "search");
        }
    }
}

/// The icon picker, each kind with something chosen.
#[test]
#[ignore = "writes pictures to look at"]
fn the_icon_picker() {
    const SVG: &str = "<svg viewBox='0 0 16 16'><circle cx='8' cy='8' r='7' fill='#d05a2b'/></svg>";
    for (look, name) in LOOKS {
        for size in SIZES {
            for kind in ["Icons", "Glyphs", "File", "SVG", "Swatch"] {
                let (_td, mut h) = deep(look, "item(title='Path'");
                h.get_by_label("Change icon").scroll_to_me();
                h.run();
                h.get_by_label("Change icon").click();
                h.run();
                resize(&mut h, size);
                h.run();
                let narrow = size.x < 900.0;
                let shot_of =
                    |step: &str| format!("icon-{}{step}-{}-{name}", kind.to_lowercase(), size.x);
                if narrow && kind == "Icons" {
                    shot(&mut h, &shot_of("-kinds"));
                }
                click_in_list(&mut h, "Kinds of icons", kind);
                settle(&mut h);
                match kind {
                    "Icons" | "Glyphs" => {
                        let nth = if kind == "Icons" { 4 } else { 9 };
                        let cell = |h: &H, act: &dyn Fn(egui_kittest::Node)| {
                            let grid = h.get_by_label("Icons to choose from");
                            act(grid.query_all_by_role(Role::Button).nth(nth).unwrap());
                        };
                        cell(&h, &|cell| cell.scroll_to_me());
                        settle(&mut h);
                        cell(&h, &|cell| cell.click());
                    }
                    "File" => {
                        h.get_by_label("file path").focus();
                        h.run();
                        h.get_by_label("file path")
                            .type_text("C:\\Users\\example\\dot.png");
                    }
                    "SVG" => {
                        h.get_by_label("svg text").focus();
                        h.run();
                        h.get_by_label("svg text").type_text(SVG);
                    }
                    _ => {}
                }
                settle(&mut h);
                shot(&mut h, &shot_of(""));
                if narrow {
                    h.get_by_label("Next").click();
                    settle(&mut h);
                    shot(&mut h, &shot_of("-use"));
                }
            }
        }
    }
}

/// Shell's own icons, which its files draw in the colours of the menu, on the window: a menu of the
/// same look and one of the other, in the columns, the form and the picker.
#[test]
#[ignore = "writes pictures to look at"]
fn shells_icons() {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/upstream");
    for (look, name) in LOOKS {
        for menu in ["light", "dark"] {
            let (td, mut h) = open(look);
            let root = td.path().join("Shells menu");
            std::fs::create_dir_all(root.join("imports")).unwrap();
            std::fs::copy(from.join("shell.nss"), root.join("shell.nss")).unwrap();
            for file in std::fs::read_dir(from.join("imports")).unwrap() {
                let file = file.unwrap();
                std::fs::copy(file.path(), root.join("imports").join(file.file_name())).unwrap();
            }
            let theme = root.join("imports/theme.nss");
            let text = std::fs::read_to_string(&theme).unwrap();
            let dark = format!("dark={}", menu == "dark");
            std::fs::write(&theme, text.replace("dark=auto", &dark)).unwrap();
            common::open_project(&mut h, &root);
            h.state_mut().set_scenario("File");
            settle(&mut h);
            menu_row(&mut h, "Terminal, only sometimes").click();
            h.run();
            settle(&mut h);
            shot(&mut h, &format!("icons-{menu}-menu-{name}"));
            h.get_by_label("Change icon").scroll_to_me();
            h.run();
            h.get_by_label("Change icon").click();
            h.run();
            click_in_list(&mut h, "Kinds of icons", "Icons");
            settle(&mut h);
            shot(&mut h, &format!("icons-{menu}-menu-picker-{name}"));
        }
    }
}

/// Selects the entry around `at` in the text of `file`.
fn select_at(h: &mut H, file: &Path, at: usize) {
    let app = h.state_mut();
    let doc = app.workspace_mut().unwrap().doc_mut(file).unwrap();
    let at = TextSize::new(u32::try_from(at).unwrap());
    let range = entry_at(&doc.parsed().root, at)
        .unwrap()
        .syntax()
        .text_range();
    app.select(Selection {
        file: file.to_path_buf(),
        range,
    });
    h.run();
}

/// Rules of all sorts: of a submenu, moving, hiding, renaming, finding many, doing nothing here.
const ALL_RULES: &str = "import 'imports/modify.nss'\nimport 'imports/images.nss'\n\n\
menu(title='Pin/Unpin' pos=top image=icon.pin) { item(title='x') }\n\
menu(title='&Develop' mode='multiple')\n{\n\t$editor = 'C:\\Users\\example\\Apps\\editor.exe'\n\
\tmodify(find='terminal' image=\\uE17C)\n\titem(title='Editor' cmd=editor)\n}\n";
const MODIFY: &str = "modify(mode='multiple'\n\t\
where=this.id(id.send_to,id.share,id.create_shortcut,id.set_as_desktop_background,\
id.rotate_left,id.rotate_right,id.map_network_drive,id.disconnect_network_drive,id.format,\
id.eject,id.give_access_to,id.include_in_library,id.print)\n\tpos=1 menu=title.more_options)\n\n\
modify(find='unpin*' pos=bottom menu='Pin/Unpin')\nmodify(find='pin*' pos=top menu='Pin/Unpin')\n\
modify(find='\"cut\"' title='Snip' image=\\uE115)\nmodify(where=this.id==id.copy_as_path menu='File manage')\n\
modify(type='dir.back|drive.back' find='refresh' pos=top)\nremove(find='jetbrains')\n\
modify(find='print' title='Print…' where=sel.count>3)\n";
const IMAGES: &str = "$color1 = #0067c0\n$sizes = [16, 24]\n\
@pin = \\uE1A7\n@tools, wrench = \\uE0F6\n@swatch = #d05a2b\n\
@box = '<svg viewBox=\"0 0 16 16\"><path fill=\"#2b7dd0\" d=\"M1 1h14v14H1z\"/></svg>'\n\
@broken = '<svg'\n";

fn open_rules(look: Look) -> (tempfile::TempDir, H) {
    let (td, mut h) = open(look);
    let root = td.path().join("My menu");
    for (file, text) in [("modify", MODIFY), ("images", IMAGES)] {
        std::fs::write(root.join(format!("imports/{file}.nss")), text).unwrap();
    }
    std::fs::write(root.join("shell.nss"), ALL_RULES).unwrap();
    common::open_project(&mut h, &root);
    h.state_mut().set_scenario("File");
    settle(&mut h);
    open_tab(&mut h, Tab::Rules);
    (td, h)
}

/// The three lists with a selection, rules that find many or change nothing here, one of a
/// submenu, a new one, a drag, and an empty list.
#[test]
#[ignore = "writes pictures to look at"]
fn rules() {
    let sizes = SIZES;
    for (look, name) in LOOKS {
        for size in sizes {
            let (_td, mut h) = open_rules(look);
            let sized = |h: &mut H, what: &str| {
                shot(h, &format!("rules-{what}-{}-{name}", size.x));
            };
            resize(&mut h, size);
            h.run();
            sized(&mut h, "start");
            for (kind, row, what) in [
                ("Rules", "pin*", "one"),
                (
                    "Rules",
                    "Send to, Share, Create shortcut and 10 more",
                    "many",
                ),
                ("Rules", "refresh", "idle"),
                ("Rules", "terminal", "submenu"),
                ("Variables", "$editor", "variable"),
                ("Images", "@tools, wrench", "image"),
            ] {
                if h.query_by_label_contains("Back to ").is_some() {
                    h.get_by_label_contains("Back to ").click();
                    h.run();
                }
                if h.query_by_label("Back to Rules and names").is_some() {
                    h.get_by_label("Back to Rules and names").click();
                    h.run();
                }
                open_kind(&mut h, kind);
                if size.x < 900.0 {
                    sized(&mut h, &format!("list-{what}"));
                }
                if h.query_by_role_and_label(Role::ListBoxOption, row)
                    .is_none()
                {
                    // The last one, below what is in sight.
                    h.get_all_by_role(Role::ListBoxOption)
                        .next()
                        .unwrap()
                        .focus();
                    h.run();
                    h.key_press(Key::End);
                    h.run();
                }
                list_row(&h, row).click_accesskit();
                h.run();
                for _ in 0..5 {
                    h.step();
                }
                sized(&mut h, what);
            }
        }
        let (_td, mut h) = open_rules(look);
        h.get_by_label("Add to Rules").click();
        h.run();
        shot(&mut h, &format!("rules-new-{name}"));
        h.event(eframe::egui::Event::Text("*".into()));
        h.run();
        shot(&mut h, &format!("rules-new-star-{name}"));
        let (from, to) = (list_row(&h, "\"cut\"").rect(), list_row(&h, "pin*").rect());
        h.hover_at(from.center());
        h.step();
        h.drag_at(from.center());
        h.step();
        h.hover_at(to.center_top() + vec2(0.0, 4.0));
        for _ in 0..4 {
            h.step();
        }
        shot(&mut h, &format!("rules-drag-{name}"));
        let (_td, mut h) = open(look);
        open_kind(&mut h, "Images");
        shot(&mut h, &format!("rules-empty-{name}"));
    }
}

const LOOK_BASE: &str = "theme\n{\n\tname = \"modern\"\n\tview = view.compact\n\n\tbackground\n\t{\n\t\tcolor = #24273a\n\t\topacity = 65\n\t}\n\n\titem.back.select = #363a4f\n\titem.text.normal = #cad3f5\n\titem.text.select = #cad3f5\n}\n";
const LOOK: &str = "theme\n{\n\tbackground\n\t{\n\t\tcolor = #1e2030\n\t\topacity = sys.is11 ? default : 65\n\t\tcolr = #112233\n\t\tgradient.enabled = false\n\t\tgradient.stop = [[0, #24273a], [0.6, #494d64], [1, #8aadf4]]\n\t}\n\n\tfont\n\t{\n\t\tsize = 14\n\t\tname = \"Segoe UI\"\n\t}\n\n\tshadow.size = 8\n}\n";

/// Theme with a number, a colour, a gradient, an expression that overrides another file, a key
/// that is not set, one Shell doesn't know, a search and a file with errors; then Settings.
#[test]
#[ignore = "writes pictures to look at"]
fn theme_and_settings() {
    let sizes = SIZES;
    for (look, name) in LOOKS {
        let (td, mut h) = open(look);
        let root = td.path().join("My menu");
        let shell = "import 'imports/base.nss'\nimport 'imports/theme.nss'\nimport 'imports/tools.nss'\n\n\
settings\n{\n\tpriority = 1\n\tshowdelay = 200\n\texclude.where = !process.is_explorer\n\tmodify.remove.duplicate = 1\n}\n\n\
menu(title='New' image=\\uE17C)\n{\n\titem(title='Text file' cmd='notepad.exe')\n}\n\
item(title='Copy path' image=\\uE8C8 cmd=command.copy(sel.path))\n";
        for (file, text) in [
            ("shell.nss", shell),
            ("imports/base.nss", LOOK_BASE),
            ("imports/theme.nss", LOOK),
        ] {
            std::fs::write(root.join(file), text).unwrap();
        }
        common::open_project(&mut h, &root);
        h.state_mut().set_scenario("File");
        settle(&mut h);
        let all = |h: &mut H, what: &str| {
            for size in sizes {
                resize(h, size);
                h.run();
                shot(h, &format!("{what}-{}-{name}", size.x));
            }
            resize(h, sizes[0]);
            h.run();
        };
        open_tab(&mut h, Tab::Theme);
        all(&mut h, "theme-start");
        for (key, what) in [
            ("font.size", "number"),
            ("background.color", "colour"),
            ("background.gradient.stop", "gradient"),
            ("background.opacity", "expression"),
            ("border.color", "unset"),
            ("border.enabled", "unset-switch"),
            ("font.name", "text"),
        ] {
            show_key(&mut h, key);
            all(&mut h, &format!("theme-{what}"));
        }
        list_row(&h, "Background").click();
        h.run();
        reach_row(&mut h, "background.colr");
        list_row(&h, "background.colr").click();
        h.run();
        all(&mut h, "theme-unknown");
        select_at(
            &mut h,
            &root.join("imports/base.nss"),
            LOOK_BASE.find("opacity").unwrap(),
        );
        all(&mut h, "theme-overridden");
        std::fs::write(root.join("unused.nss"), "theme.font.size = 20\n").unwrap();
        common::open_project(&mut h, &root);
        h.state_mut().set_scenario("File");
        settle(&mut h);
        open_tab(&mut h, Tab::Theme);
        select_at(&mut h, &root.join("unused.nss"), 0);
        all(&mut h, "theme-not-read");
        h.get_by_label("Search properties").focus();
        h.run();
        h.get_by_label("Search properties").type_text("size");
        h.run();
        all(&mut h, "theme-search");
        resize(&mut h, sizes[2]);
        h.get_by_label("Back to Found").click();
        h.run();
        shot(&mut h, &format!("theme-found-640-{name}"));
        list_row(&h, "Size, Font").click();
        h.run();
        h.get_by_label("See the menu").click();
        h.run();
        shot(&mut h, &format!("theme-menu-640-{name}"));
        resize(&mut h, sizes[0]);
        open_tab(&mut h, Tab::Settings);
        all(&mut h, "settings-start");
        for (key, what) in [
            ("showdelay", "number"),
            ("exclude.where", "expression"),
            ("tip.enabled", "unset"),
        ] {
            show_key(&mut h, key);
            all(&mut h, &format!("settings-{what}"));
        }
        open_tab(&mut h, Tab::Theme);
        let theme = root.join("imports/theme.nss");
        change_on_disk(&mut h, &theme, &format!("{LOOK}theme {{\n"));
        settle(&mut h);
        h.get_by_label("Search properties").focus();
        h.run();
        h.key_press(Key::Escape);
        h.run();
        show_key(&mut h, "background.opacity");
        all(&mut h, "theme-errors");
        open_tab(&mut h, Tab::Text);
        select_at(&mut h, &root.join("imports/base.nss"), 0);
        shot(&mut h, &format!("theme-in-text-{name}"));
    }
}

const FILES_SHELL: &str = "import 'imports/theme.nss'\nimport 'imports/tools.nss'\n\
import 'imports/taskbar.nss'\n// import 'imports/off.nss'\nitem(title='Copy path' cmd='a.exe')\n";
const DEVELOP: &str = "menu(title='&Develop' image=icon.copy)\n{\n\titem(title='Open with VS Code' \
image=icon.copy cmd='code.exe' args='\"@sel.path\"')\n\n\t// Default editors\n\tmenu(title='Editors')\n\t{\n\
\t\titem(title='Notepad' image=icon.edit cmd='notepad.exe' args='\"@sel.path\"')\n\
\t\titem(title='Neovim' titel='x' cmd='nvim.exe')\n\t\tseparator\n\t\titem(title='Windows notepad' cmd='notepad.exe')\n\t}\n}\n";

/// The project of the Files, Text and Find pictures.
fn open_files(look: Look) -> (tempfile::TempDir, H) {
    open_with(look, |app| {
        let root = app.workspace().unwrap().root().to_path_buf();
        for (rel, text) in [
            ("shell.nss", FILES_SHELL),
            ("imports/tools.nss", DEVELOP),
            ("imports/off.nss", "remove(find='Cut')\n"),
            ("imports/loose.nss", "item(title='Loose' cmd='a')\n"),
        ] {
            std::fs::write(root.join(rel), text).unwrap();
        }
        App::new(Some(root), None)
    })
}

/// Files: one that is imported, one that isn't, one that is missing, an entry's form and a new
/// file.
#[test]
#[ignore = "writes pictures to look at"]
fn files() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open_files(look);
        for size in SIZES {
            let width = size.x;
            resize(&mut h, size);
            open_tab(&mut h, Tab::Files);
            let back = |h: &mut H| {
                while h.query_by_label_contains("Back to").is_some() {
                    h.get_by_label_contains("Back to").click();
                    h.run();
                }
            };
            let look_at = |h: &mut H, what: &str| {
                settle(h);
                shot(h, &format!("files-{what}-{width}-{name}"));
            };
            back(&mut h);
            look_at(&mut h, "start");
            for (what, file) in [
                ("imported", "imports/tools.nss"),
                ("loose", "imports/loose.nss"),
                ("missing", "imports/taskbar.nss"),
            ] {
                back(&mut h);
                in_high_window(&mut h, |h| show_file(h, file));
                look_at(&mut h, what);
            }
            back(&mut h);
            click_in_list(&mut h, "Project", "imports");
            look_at(&mut h, "folder");
            click_in_list(&mut h, "Files in folder", "tools.nss");
            click_in_list(&mut h, "In this file", "Neovim");
            look_at(&mut h, "entry");
            back(&mut h);
            h.get_by_label("Add to the project").click();
            h.run();
            h.get_by_label("New file…").click();
            h.run();
            look_at(&mut h, "new");
            h.key_press(Key::Escape);
            h.run();
            h.key_press(Key::Escape);
            h.run();
        }
    }
}

/// Text: with problems, with the find bar, without an entry at the caret, and what a narrow window
/// has buttons for.
#[test]
#[ignore = "writes pictures to look at"]
fn text() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open_files(look);
        open_tab(&mut h, Tab::Text);
        open_in_tree(&mut h, "tools.nss");
        for size in SIZES {
            let width = size.x;
            resize(&mut h, size);
            let look_at = |h: &mut H, what: &str| {
                settle(h);
                shot(h, &format!("text-{what}-{width}-{name}"));
            };
            h.state_mut()
                .set_cursor_byte(DEVELOP.find("title='Notepad'").unwrap());
            h.run();
            look_at(&mut h, "problem");
            for (button, what) in [
                ("Files of the text", "files"),
                ("Form of the entry", "form"),
            ] {
                if h.query_by_label(button).is_none() {
                    continue;
                }
                h.get_by_label(button).click();
                h.run();
                look_at(&mut h, what);
                h.get_by_label("Back to Text").click();
                h.run();
            }
            h.key_press_modifiers(Modifiers::COMMAND, Key::F);
            h.run();
            h.get_by_role_and_label(Role::TextInput, "Find")
                .type_text("notepad");
            h.run();
            look_at(&mut h, "find");
            h.key_press(Key::Escape);
            h.run();
            h.state_mut().set_cursor_byte(DEVELOP.len());
            h.run();
            look_at(&mut h, "nothing");
        }
    }
}

/// Find: matches in one file and in more, and none.
#[test]
#[ignore = "writes pictures to look at"]
fn find() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open_files(look);
        for size in SIZES {
            let width = size.x;
            resize(&mut h, size);
            for (what, text) in [("one", "notepad"), ("more", "item"), ("none", "nowhere")] {
                h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
                h.run();
                h.key_press_modifiers(Modifiers::COMMAND, Key::A);
                h.run();
                h.get_by_role_and_label(Role::TextInput, "Find in the whole project")
                    .type_text(text);
                h.run();
                settle(&mut h);
                shot(&mut h, &format!("find-{what}-{width}-{name}"));
                if width < 900.0 && what == "one" {
                    h.key_press(Key::Enter);
                    h.run();
                    shot(&mut h, &format!("find-matches-{width}-{name}"));
                    h.get_by_role_and_label(Role::ListBox, "Matches")
                        .get_all_by_role(Role::ListBoxOption)
                        .next()
                        .unwrap()
                        .click();
                    h.run();
                    settle(&mut h);
                    shot(&mut h, &format!("find-entry-{width}-{name}"));
                }
            }
        }
    }
}

/// The pictures of the README, of a copy of the user fixture. The folder it is in shows in them, so
/// `NSS_DEMO` names one that says nothing of this machine: `C:\Users\Public\nss-demo\My menu`.
#[test]
#[ignore = "writes the pictures of the README"]
fn readme() {
    let Some(root) = std::env::var_os("NSS_DEMO").map(PathBuf::from) else {
        return;
    };
    let open = |look| {
        let mut h = harness_with_icons(App::new(Some(root.clone()), None));
        h.set_pixels_per_point(1.25);
        h.step();
        h.set_size(vec2(1280.0, 800.0));
        h.step();
        h.state_mut().set_look(look);
        h.state_mut().set_scenario("File");
        h.run();
        h
    };
    let develop = root.join("imports/develop.nss");
    let at = |text: &str| {
        let all = std::fs::read_to_string(&develop).unwrap();
        all.find(text).unwrap()
    };

    let mut h = open(Look::Light);
    select_at(&mut h, &develop, at("item(title='commit'"));
    shot(&mut h, "readme-menu");
    column_row(&h, "Copy, Windows").click();
    h.run();
    h.get_by_label("Move it").click();
    h.run();
    shot(&mut h, "readme-windows");

    let mut h = open(Look::Light);
    select_at(&mut h, &develop, at("item(title='commit'"));
    open_tab(&mut h, Tab::Preview);
    shot(&mut h, "readme-preview");
    h.get_by_label("Change icon").click();
    h.run();
    shot(&mut h, "readme-icons");

    let mut h = open(Look::Dark);
    open_tab(&mut h, Tab::Theme);
    show_key(&mut h, "item.text.normal");
    shot(&mut h, "readme-theme");

    let mut h = open(Look::Light);
    open_tab(&mut h, Tab::Text);
    select_at(&mut h, &develop, at("item(title='commit'"));
    shot(&mut h, "readme-text");
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Find in the whole project")
        .type_text("notepad");
    h.run();
    settle(&mut h);
    shot(&mut h, "readme-find");
}

/// Starting from the menu Shell shows: without a project, with recent ones, and in More.
#[test]
#[ignore = "writes pictures to look at"]
fn starting_from_shell() {
    let td = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let recent = td.path().join("recent");
    let project = td.path().join("My menu");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("shell.nss"), DEEP).unwrap();
    nss_editor::config::push_recent(&recent, &project).unwrap();
    let install = Install {
        dir: td.path().join("Shell"),
        found_by: FoundBy::Manual,
        config_override: None,
    };
    for (look, name) in LOOKS {
        for size in SIZES {
            for (what, cfg, found) in [
                ("first", td.path().join("new"), Some(install.clone())),
                ("without", td.path().join("new"), None),
                ("recent", recent.clone(), Some(install.clone())),
            ] {
                let mut h = harness_as_started(App::new(None, Some(cfg)).with_install(found));
                h.state_mut().set_look(look);
                resize(&mut h, size);
                h.run();
                settle(&mut h);
                shot(&mut h, &format!("from-shell-{what}-{}-{name}", size.x));
                if what == "first" {
                    open_more(&mut h, &[]);
                    // "Files" can be there, too.
                    h.get_by_role_and_label(Role::Button, "File").scroll_to_me();
                    h.run();
                    h.get_by_role_and_label(Role::Button, "File").click();
                    h.run();
                    shot(&mut h, &format!("from-shell-menu-{}-{name}", size.x));
                }
            }
        }
    }
}

/// Names in two directions: titles, files, a folder and the project.
#[test]
#[ignore = "writes pictures to look at"]
fn two_directions() {
    let text = "menu(title='פתח VS Code') { item(title='עמוד 12 כאן') }\n\
item(title='افتح Paint هنا' cmd='a.exe')\nitem(title='Open פתח with' cmd='a.exe')\n\
modify(where=this.id==id.cut title='גזור Paint')\nimport 'תיקיה Paint/כלים Paint.nss'\n";
    for (look, name) in LOOKS {
        for size in [SIZES[0], ZOOMED, SMALLEST] {
            let td = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
            let root = td.path().join("פרויקט Paint");
            std::fs::create_dir_all(root.join("תיקיה Paint")).unwrap();
            std::fs::write(root.join("shell.nss"), text).unwrap();
            std::fs::write(root.join("תיקיה Paint/כלים Paint.nss"), "item(titel='a')\n").unwrap();
            let mut h = harness_as_started(App::new(Some(root), None));
            h.state_mut().set_look(look);
            // High enough for all of the rows.
            resize(&mut h, vec2(size.x, 1600.0));
            settle(&mut h);
            column_row(&h, "גזור Paint, Windows").click();
            h.run();
            resize(&mut h, size);
            h.run();
            settle(&mut h);
            shot(&mut h, &format!("directions-windows-{}-{name}", size.x));
            for tab in [Tab::Menu, Tab::Files, Tab::Text] {
                open_tab(&mut h, tab);
                settle(&mut h);
                let tab = tab.name().to_lowercase();
                shot(&mut h, &format!("directions-{tab}-{}-{name}", size.x));
            }
            h.get_by_label("Project פרויקט Paint").click();
            h.run();
            settle(&mut h);
            shot(&mut h, &format!("directions-start-{}-{name}", size.x));
        }
    }
}

/// Names in two directions that are too long for where they stand.
#[test]
#[ignore = "writes pictures to look at"]
fn two_directions_cut_off() {
    let hebrew = "פתיחת הקבצים האחרונים בעורך הטקסט של המחשב הזה ועוד הרבה מאוד מילים נוספות";
    let arabic = "فتح الملفات الأخيرة في محرر النصوص على هذا الكمبيوتر وكلمات أخرى كثيرة جدا هنا";
    let titles = [
        hebrew.to_string(),
        arabic.to_string(),
        format!("Open {hebrew}"),
        format!("פתח VS Code {arabic}"),
        "Open the last files in the text editor of this computer and many more words".into(),
    ];
    let items = titles.map(|t| format!("menu(title='{t}') {{ item(title='{t}') }}\n"));
    for (look, name) in LOOKS {
        for size in [SIZES[0], ZOOMED, SMALLEST] {
            let td = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
            let root = td.path().join(hebrew);
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(root.join("shell.nss"), items.concat()).unwrap();
            let mut h = harness_as_started(App::new(Some(root), None));
            h.state_mut().set_look(look);
            resize(&mut h, vec2(size.x, 1600.0));
            settle(&mut h);
            column_row(&h, hebrew).click();
            h.run();
            resize(&mut h, size);
            settle(&mut h);
            shot(&mut h, &format!("cut-menu-{}-{name}", size.x));
            open_tab(&mut h, Tab::Files);
            settle(&mut h);
            shot(&mut h, &format!("cut-files-{}-{name}", size.x));
            let root = h.state().workspace().unwrap().root().to_path_buf();
            let mut h = harness_as_started(App::new(Some(root), None));
            h.state_mut().set_look(look);
            resize(&mut h, size);
            in_high_window(&mut h, |h| {
                column_row(h, "Cut, Windows").click();
                h.run();
                click_in_form(h, "Move it");
                h.get_by_role_and_label(Role::ComboBox, "Submenu").click();
                h.run();
                h.get_by_role_and_label(Role::Button, hebrew).click();
                h.run();
            });
            settle(&mut h);
            shot(&mut h, &format!("cut-move-{}-{name}", size.x));
        }
    }
}

/// A number that can't be read.
#[test]
#[ignore = "writes pictures to look at"]
fn no_number() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open(look);
        open_tab(&mut h, Tab::Settings);
        let field = "showdelay value number";
        show_key(&mut h, "showdelay");
        h.get_by_label(field).focus();
        h.run();
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run();
        h.get_by_label(field).type_text("12x");
        h.run();
        shot(&mut h, &format!("no-number-{name}"));
    }
}
