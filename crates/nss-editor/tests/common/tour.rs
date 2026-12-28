//! A tour of the window for tests that look at how names are drawn: the project, its files, its
//! entries and the install have the names that the test gives, and the test looks at each stop.
//!
//! A new page or dialog belongs in here. Not reached: the dialog while something is copied or
//! opened, the list of fonts, and what some disabled buttons say of why.

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, Vec2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_editor::config::push_recent;
use nss_editor::document::EditKind;
use nss_editor::install::history::{self, LinkSet};
use nss_editor::install::{FoundBy, Install};
use nss_editor::recovery::Recovery;
use nss_editor::workspace::Workspace;

use crate::common::*;

pub const WIDE: Vec2 = vec2(1280.0, 800.0);
pub const NARROW: Vec2 = vec2(640.0, 400.0);

/// What has a name.
#[derive(Clone, Copy)]
pub enum Word {
    // Entries.
    Menu,
    Item,
    Tip,
    Hidden,
    /// The title is an expression with this as its value.
    Expression,
    /// Windows' Cut, renamed.
    Cut,
    Removed,
    // Files of the project.
    Tools,
    Theme,
    Unused,
    Missing,
    // Folders.
    Project,
    Other,
    Shell,
    /// An install that loads a part of the project.
    Linked,
}

pub trait Names {
    /// The title of an entry.
    fn title(&self, word: Word) -> String;
    /// The name of a folder, or of a file without `.nss`; one in the project may be in a folder.
    fn file(&self, word: Word) -> String;
    /// A folder in the project.
    fn part(&self) -> String;
    /// What to find in the project; it is in the tools file.
    fn search(&self) -> String;
}

/// What the test sees at a stop.
#[derive(Clone, Copy, PartialEq)]
pub enum Sight {
    Page,
    /// A list or menu that is open, which closes when the window or the pointer moves.
    List,
}

/// Called with the window, the name of the stop and what is there.
pub type Look<'a> = &'a mut dyn FnMut(&mut H, &str, Sight);

/// The folders that the tour is about.
pub struct Stage<'a> {
    td: tempfile::TempDir,
    names: &'a dyn Names,
    pub root: PathBuf,
}

impl<'a> Stage<'a> {
    pub fn new(names: &'a dyn Names) -> Stage<'a> {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().join(names.file(Word::Project));
        let stage = Stage { td, names, root };
        stage.write(&stage.root);
        let shell = stage.at(Word::Shell);
        std::fs::create_dir_all(&shell).unwrap();
        for file in ["shell.dll", "shell.nss"] {
            std::fs::write(shell.join(file), "").unwrap();
        }
        stage
    }

    fn write(&self, root: &Path) {
        use Word::*;
        let title = |word| self.names.title(word);
        let file = |word| format!("{}.nss", self.names.file(word));
        let write = |name: &str, text: String| {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        std::fs::create_dir_all(root.join(self.names.part())).unwrap();
        let (tools, theme, missing) = (file(Tools), file(Theme), file(Missing));
        let (menu, item, tip) = (title(Menu), title(Item), title(Tip));
        let (hidden, expression) = (title(Hidden), title(Expression));
        write(
            "shell.nss",
            format!(
                "import '{tools}'\nimport '{theme}'\nimport '{missing}'\n\
                 menu(title='{menu}') {{ item(title='{item}' cmd='a.exe') }}\n\
                 item(title='{hidden}' type='taskbar' cmd='a.exe')\n\
                 item(title='{tip}' tip='{item}' cmd='{item}')\n\
                 item(title=if(1, '{expression}', 'x') cmd='a.exe')\n\
                 other\n{{\n\tname='{item}'\n}}\n"
            ),
        );
        // From where the tools are.
        let theme_there = theme.rsplit('/').next().unwrap();
        let (cut, removed) = (title(Cut), title(Removed));
        write(
            &tools,
            format!(
                "modify(where=this.id==id.cut title='{cut}')\nremove(find='{removed}')\n\
                 import '{theme_there}'\nitem(titel='{item}' title='{item}' cmd='a.exe')\n"
            ),
        );
        // The colour of the menu's text is nowhere else: see `ui_long_names`.
        let colours = "\tbackground.color=#112233\n\titem.text.normal=#010203\n\
                       \titem.text.select=#010203\n";
        write(
            &theme,
            format!("theme\n{{\n{colours}}}\nsettings\n{{\n\tshowdelay=200\n}}\n"),
        );
        write(&file(Unused), format!("item(title='{item}')\n"));
    }

    fn at(&self, folder: Word) -> PathBuf {
        self.td.path().join(self.names.file(folder))
    }

    fn data(&self) -> PathBuf {
        self.td.path().join("data")
    }

    fn config(&self) -> PathBuf {
        self.td.path().join("cfg")
    }

    fn tools(&self) -> PathBuf {
        self.root
            .join(format!("{}.nss", self.names.file(Word::Tools)))
    }

    fn install(&self) -> Install {
        Install {
            dir: self.at(Word::Shell),
            found_by: FoundBy::Registry,
            config_override: None,
        }
    }

    fn app(&self, project: Option<PathBuf>) -> App {
        let found = self.install();
        App::new(project, Some(self.config()))
            .with_helper_detector(move || Some(found.clone()))
            .with_install(Some(self.install()))
            .with_data_dir(self.data())
    }

    pub fn open(&self, size: Vec2) -> H {
        let mut h = harness_as_started(self.app(Some(self.root.clone())));
        resize(&mut h, size);
        h
    }
}

pub fn resize(h: &mut H, size: Vec2) {
    h.set_size(size);
    h.run();
    settle(h);
}

/// High enough for all of a page.
pub fn stretch(h: &mut H) {
    let width = h.ctx.content_rect().width();
    resize(h, vec2(width, 1600.0));
}

fn key(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run();
    settle(h);
}

/// Presses the last widget whose name starts so, in a window high enough to have it in sight.
pub fn press(h: &mut H, role: Role, start: &str) {
    let size = h.ctx.content_rect().size();
    stretch(h);
    let find = |h: &H, act: &dyn Fn(&egui_kittest::Node)| {
        let is_it = |n: &egui_kittest::Node| {
            let label = n.accesskit_node().label();
            label.is_some_and(|l| l.starts_with(start))
        };
        let nodes: Vec<_> = h.query_all_by_role(role).filter(is_it).collect();
        act(nodes
            .last()
            .unwrap_or_else(|| panic!("no {role:?} {start:?}")));
    };
    find(h, &|n| n.scroll_to_me());
    h.run();
    find(h, &|n| n.click());
    h.run();
    settle(h);
    resize(h, size);
}

/// The tabs, what is chosen on them, and the pages for an entry.
pub fn tabs(names: &dyn Names, sizes: &[Vec2], look: Look) {
    let stage = Stage::new(names);
    for &size in sizes {
        let mut h = stage.open(size);
        for tab in Tab::ALL {
            open_tab(&mut h, tab);
            settle(&mut h);
            look(&mut h, &format!("{tab:?}"), Sight::Page);
        }
        entries(&stage, size, look);
        windows_entry(&stage, size, look);
        for tab in [Tab::Rules, Tab::Files, Tab::Theme, Tab::Settings] {
            rows(&stage, size, tab, look);
        }
        lists_of_files(&stage, size, look);
        // The file a value is set in.
        for (tab, rows) in [
            (Tab::Theme, ["Background", "Color"]),
            (Tab::Settings, ["General", "Show delay"]),
        ] {
            let mut h = stage.open(size);
            open_tab(&mut h, tab);
            for row in rows {
                press(&mut h, Role::ListBoxOption, row);
            }
            stretch(&mut h);
            h.get_by_label("Set in");
            resize(&mut h, size);
            look(&mut h, &format!("{tab:?}, a value"), Sight::Page);
        }
    }
}

fn entries(stage: &Stage, size: Vec2, look: Look) {
    let title = |word| stage.names.title(word);
    let mut h = stage.open(size);
    press(&mut h, Role::ListBoxOption, &title(Word::Expression));
    look(&mut h, "Menu, an expression", Sight::Page);

    let mut h = stage.open(size);
    press(&mut h, Role::ListBoxOption, &title(Word::Menu));
    look(&mut h, "Menu, a submenu", Sight::Page);
    press(&mut h, Role::ListBoxOption, &title(Word::Item));
    look(&mut h, "Menu, an entry", Sight::Page);
    show_details(&mut h, size);
    look(&mut h, "Menu, an entry's details", Sight::Page);
    for button in ["Add property", "Change icon"] {
        press(&mut h, Role::Button, button);
        look(&mut h, button, Sight::Page);
        key(&mut h, Modifiers::NONE, Key::Escape);
    }
}

/// They take the place of the columns in a small window.
fn show_details(h: &mut H, size: Vec2) {
    if size != WIDE {
        key(h, Modifiers::NONE, Key::Enter);
    }
}

fn windows_entry(stage: &Stage, size: Vec2, look: Look) {
    let mut h = stage.open(size);
    press(&mut h, Role::ListBoxOption, &stage.names.title(Word::Cut));
    show_details(&mut h, size);
    look(&mut h, "Windows", Sight::Page);
    press(&mut h, Role::Button, "Move it");
    press(&mut h, Role::ComboBox, "Submenu");
    look(&mut h, "Move it, Submenu", Sight::List);
    press(&mut h, Role::Button, &stage.names.title(Word::Menu));
    press(&mut h, Role::ComboBox, "Place");
    press(&mut h, Role::Button, "Before…");
    look(&mut h, "Move it, before", Sight::Page);
    press(&mut h, Role::ComboBox, "Entry");
    look(&mut h, "Move it, Entry", Sight::List);
}

/// Each row of the tab's list, chosen.
fn rows(stage: &Stage, size: Vec2, tab: Tab, look: Look) {
    let start = || {
        let mut h = stage.open(size);
        open_tab(&mut h, tab);
        stretch(&mut h);
        h
    };
    let mut h = start();
    let rows = h.query_all_by_role(Role::ListBoxOption);
    let rows: Vec<String> = rows.filter_map(|n| n.accesskit_node().label()).collect();
    assert!(!rows.is_empty(), "{tab:?}");
    for row in rows {
        // In a small window it may lead to another page.
        let is_there = |h: &H| {
            let mut all = h.query_all_by_role_and_label(Role::ListBoxOption, &row);
            all.next().is_some()
        };
        stretch(&mut h);
        if !is_there(&h) {
            h = start();
        }
        press(&mut h, Role::ListBoxOption, &row);
        resize(&mut h, size);
        let short: String = row.chars().take(12).collect();
        look(&mut h, &format!("{tab:?}, {short}"), Sight::Page);
    }
}

/// The lists and menus that name files.
fn lists_of_files(stage: &Stage, size: Vec2, look: Look) {
    let file = |word| format!("{}.nss", stage.names.file(word));
    let mut h = stage.open(size);
    open_tab(&mut h, Tab::Files);
    press(&mut h, Role::Button, "Add to the project");
    press(&mut h, Role::Button, "Import a file");
    h.get_by_role_and_label(Role::Button, &file(Word::Unused));
    look(&mut h, "Files, Import a file", Sight::List);

    let mut h = stage.open(size);
    open_tab(&mut h, Tab::Text);
    h.state_mut().open_file(&stage.tools());
    wait(&mut h);
    // Not in a wide window first: the menu closes when that gets small.
    h.get_by_label("Top bar").get_by_label("More").click();
    h.run();
    // Both may be further down.
    h.get_by_role_and_label(Role::Button, "File").scroll_to_me();
    h.run();
    // Opens as the pointer comes.
    let entry = h.get_by_role_and_label(Role::Button, "File").rect();
    h.hover_at(entry.center());
    h.run();
    let tools = file(Word::Tools);
    let save = format!("Save {}", tools.rsplit('/').next().unwrap());
    h.get_by_label_contains(&save).scroll_to_me();
    h.run();
    let entry = h.get_by_label_contains(&save).rect();
    h.hover_at(entry.center());
    h.run();
    look(&mut h, "More, Save", Sight::List);

    let mut h = stage.open(size);
    open_tab(&mut h, Tab::Theme);
    for row in ["Background", "Color"] {
        press(&mut h, Role::ListBoxOption, row);
    }
    press(&mut h, Role::ComboBox, "New keys go to");
    h.get_by_role_and_label(Role::Button, &file(Word::Tools));
    look(&mut h, "Theme, New keys go to", Sight::List);
}

/// The pages that take the window's place, and the dialogs.
pub fn pages(names: &dyn Names, sizes: &[Vec2], look: Look) {
    for &size in sizes {
        let stage = Stage::new(names);
        let old = LinkSet {
            time: "20261209-143000".into(),
            install_dir: stage.at(Word::Shell),
            links: [("shell.nss".into(), Some(stage.root.join("shell.nss")))].into(),
            folders: None,
            real: None,
        };
        history::record(&stage.data(), old, None).unwrap();
        let other = stage.at(Word::Other);
        stage.write(&other);
        push_recent(&stage.config(), &stage.root).unwrap();
        push_recent(&stage.config(), &other).unwrap();

        projects(&stage, size, look);
        find(&stage, size, look);
        situation(&stage, size, look);
        shell(&stage, size, look);
        half_live(&stage, size, look);
        questions(&stage, size, look);
    }
}

fn projects(stage: &Stage, size: Vec2, look: Look) {
    let mut h = harness_as_started(stage.app(None));
    resize(&mut h, size);
    look(&mut h, "Start", Sight::Page);
    resize(&mut h, WIDE);
    open_more(&mut h, &["File", "Recent"]);
    look(&mut h, "More, Recent", Sight::List);

    let mut h = stage.open(size);
    press(&mut h, Role::Button, "Project ");
    look(&mut h, "Projects", Sight::Page);
}

fn find(stage: &Stage, size: Vec2, look: Look) {
    let mut h = stage.open(size);
    key(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    h.event(egui::Event::Text(stage.names.search()));
    h.run();
    settle(&mut h);
    look(&mut h, "Find", Sight::Page);
    key(&mut h, Modifiers::NONE, Key::Enter);
    look(&mut h, "Find, found", Sight::Page);
    if size == WIDE {
        let file = format!("{}.nss", stage.names.file(Word::Tools));
        press(&mut h, Role::ListBoxOption, &file);
        h.get_by_label_contains(&format!(" matches in {file}"));
        look(&mut h, "Find, in a file", Sight::Page);
    }
}

fn situation(stage: &Stage, size: Vec2, look: Look) {
    let cut = stage.names.title(Word::Cut);
    let mut h = stage.open(size);
    press(&mut h, Role::ListBoxOption, &cut);
    press(&mut h, Role::Button, "Right-click on: ");
    let has_name = h.query_all_by_role(Role::TextInput).next().is_some();
    assert!(has_name || size != WIDE);
    look(&mut h, "Situation", Sight::Page);
    // Windows' Cut isn't there.
    press(&mut h, Role::ListBoxOption, "Desktop");
    key(&mut h, Modifiers::NONE, Key::Escape);
    if size == WIDE {
        h.get_by_label(&format!("'{cut}' isn't in this menu"));
    }
    look(&mut h, "Not in the menu", Sight::Page);
}

fn shell(stage: &Stage, size: Vec2, look: Look) {
    let mut h = stage.open(size);
    for dialog in ["Install folder…", "Reload Shell…", "Switch back…"] {
        // In a small window the submenu lies over the bar, where `open_more` doesn't look.
        resize(&mut h, WIDE);
        open_more(&mut h, &["Shell", dialog]);
        resize(&mut h, size);
        look(&mut h, dialog, Sight::Page);
        if dialog == "Switch back…" {
            press(&mut h, Role::Button, "Restore");
            look(&mut h, "Restore", Sight::Page);
        }
        key(&mut h, Modifiers::NONE, Key::Escape);
    }
    h.get_by_label("Apply…").click();
    h.run();
    settle(&mut h);
    look(&mut h, "Apply", Sight::Page);
}

/// An install that links to a part of the project.
fn half_live(stage: &Stage, size: Vec2, look: Look) {
    let install = Install {
        dir: stage.at(Word::Linked),
        ..stage.install()
    };
    std::fs::create_dir(&install.dir).unwrap();
    let link = install.dir.join("shell.nss");
    assert!(make_junction(&stage.root.join(stage.names.part()), &link));
    let app = App::new(Some(stage.root.clone()), None).with_install(Some(install));
    let mut h = harness_as_started(app);
    resize(&mut h, size);
    h.get_by_label_contains("Live, except");
    look(&mut h, "Live", Sight::Page);
}

/// What the app asks about texts that are not saved.
fn questions(stage: &Stage, size: Vec2, look: Look) {
    // Before another project opens.
    let mut h = stage.open(WIDE);
    insert_at_start(&mut h, &stage.tools(), "//");
    press(&mut h, Role::Button, "Project ");
    let other = stage.names.file(Word::Other);
    press(&mut h, Role::ListBoxOption, &other);
    h.get_by_role_and_label(Role::Button, "Open").click();
    wait(&mut h);
    resize(&mut h, size);
    h.get_by_label("Unsaved changes");
    look(&mut h, "Unsaved changes", Sight::Page);

    // A file that changed on disk.
    let mut h = stage.open(size);
    insert_at_start(&mut h, &stage.tools(), "// mine\n");
    h.run();
    look(&mut h, "Changed", Sight::Page);
    change_on_disk(&mut h, &stage.tools(), "// theirs\n");
    h.run();
    look(&mut h, "Conflict", Sight::Page);
    press(&mut h, Role::Button, "View diff");
    look(&mut h, "Conflict, diff", Sight::Page);

    // What the last time left behind.
    let mut ws = Workspace::open(&stage.root).unwrap();
    let now = Instant::now();
    let doc = ws.doc_mut(&stage.tools()).unwrap();
    doc.set_text("// mine\n".into(), EditKind::Other, now);
    let mut kept = Recovery::new(&stage.data());
    kept.write(Some(&ws), now).unwrap();
    drop(kept);
    let mut h = stage.open(size);
    h.get_by_label("Restore");
    look(&mut h, "Recover", Sight::Page);
}
