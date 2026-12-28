//! Titles, files and folders of 120 letters, in Latin and in Hebrew: no text goes on beyond the
//! right edge of where it is drawn, on any page, in a wide, a small and the smallest window.
//! Fields are left out: what is typed scrolls in them. So is the drawn menu, which is as wide as
//! the real one.

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, Rect, Shape, Vec2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_editor::install::history::{self, LinkSet};
use nss_editor::install::{FoundBy, Install};

const SIZES: [Vec2; 3] = [vec2(1280.0, 800.0), vec2(640.0, 400.0), vec2(480.0, 320.0)];

#[derive(Clone, Copy, PartialEq)]
enum Script {
    Latin,
    Hebrew,
}

impl Script {
    /// A name of 120 letters and spaces; `first` tells one from another.
    fn name(self, first: u32) -> String {
        let (start, words) = match self {
            Script::Latin => (
                'A',
                "bout the last files in the text editor of this computer ",
            ),
            Script::Hebrew => ('א', "פתיחת הקבצים האחרונים בעורך הטקסט של המחשב הזה ועוד "),
        };
        let first = char::from_u32(start as u32 + first).unwrap();
        let name: String = std::iter::once(first)
            .chain(words.chars().cycle())
            .take(120)
            .collect();
        name.trim_end().to_string()
    }

    /// One long word.
    fn file(self, first: u32) -> String {
        self.name(first).replace(' ', "")
    }
}

const MENU: u32 = 0;
const ITEM: u32 = 1;
const CUT: u32 = 2;
const TOOLS: u32 = 3;
const THEME: u32 = 4;
const PROJECT: u32 = 5;
const SHELL: u32 = 6;
const OTHER: u32 = 7;
const UNUSED: u32 = 8;
const MISSING: u32 = 9;

struct Stage {
    td: tempfile::TempDir,
    script: Script,
    root: PathBuf,
}

impl Stage {
    fn new(script: Script) -> Stage {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().join(script.file(PROJECT));
        let stage = Stage { td, script, root };
        stage.write(&stage.root);
        let shell = stage.at(SHELL);
        std::fs::create_dir_all(&shell).unwrap();
        for file in ["shell.dll", "shell.nss"] {
            std::fs::write(shell.join(file), "").unwrap();
        }
        stage
    }

    fn write(&self, root: &std::path::Path) {
        let s = self.script;
        let (menu, item, cut) = (s.name(MENU), s.name(ITEM), s.name(CUT));
        let (tools, theme) = (s.file(TOOLS), s.file(THEME));
        let missing = s.file(MISSING);
        std::fs::create_dir_all(root).unwrap();
        let write = |name: &str, text: String| std::fs::write(root.join(name), text).unwrap();
        write(
            "shell.nss",
            format!(
                "import '{tools}.nss'\nimport '{theme}.nss'\nimport '{missing}.nss'\n\
menu(title='{menu}') {{ item(title='{item}' cmd='a.exe') }}\n\
item(title='{item}' tip='{item}' cmd='{item}')\n\
item(title=if(1, '{item}', 'x') cmd='a.exe')\n\
other\n{{\n\tname='{item}'\n}}\n"
            ),
        );
        write(
            &format!("{tools}.nss"),
            format!(
                "modify(where=this.id==id.cut title='{cut}')\nremove(find='{cut}')\n\
import '{theme}.nss'\nitem(titel='{item}' title='{item}' cmd='a.exe')\n"
            ),
        );
        write(
            &format!("{theme}.nss"),
            "theme\n{\n\tbackground.color=#112233\n\titem.text.normal=#010203\n\titem.text.select=#010203\n}\nsettings\n{\n\tshowdelay=200\n}\n".into(),
        );
        write(
            &format!("{}.nss", s.file(UNUSED)),
            format!("item(title='{item}')\n"),
        );
    }

    fn at(&self, first: u32) -> PathBuf {
        self.td.path().join(self.script.file(first))
    }

    fn tools(&self) -> PathBuf {
        self.root.join(format!("{}.nss", self.script.file(TOOLS)))
    }

    fn install(&self) -> Install {
        Install {
            dir: self.at(SHELL),
            found_by: FoundBy::Registry,
            config_override: None,
        }
    }

    fn app(&self, project: Option<PathBuf>) -> App {
        let found = self.install();
        App::new(project, Some(self.td.path().join("cfg")))
            .with_helper_detector(move || Some(found.clone()))
            .with_install(Some(self.install()))
            .with_data_dir(self.td.path().join("data"))
    }

    fn open(&self, size: Vec2) -> H {
        let mut h = harness_as_started(self.app(Some(self.root.clone())));
        resize(&mut h, size);
        h
    }
}

fn resize(h: &mut H, size: Vec2) {
    h.set_size(size);
    h.run();
    settle(h);
}

fn key(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run();
    settle(h);
}

/// Presses the last widget whose name starts so, in a window high enough to have it in sight.
fn press(h: &mut H, role: Role, start: &str) {
    let size = h.ctx.content_rect().size();
    resize(h, vec2(size.x, 1600.0));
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

/// The texts that go on beyond their edge, by the page.
#[derive(Default)]
struct Beyond(BTreeSet<String>);

impl Beyond {
    /// At this size, and with all that is further down.
    fn look(&mut self, h: &mut H, page: &str) {
        self.look_once(h, page);
        let size = h.ctx.content_rect().size();
        resize(h, vec2(size.x, 1600.0));
        self.look_once(h, page);
        resize(h, size);
    }

    fn look_once(&mut self, h: &H, page: &str) {
        let width = h.ctx.content_rect().width();
        let mut fields = Vec::new();
        for n in h.root().children_recursive() {
            let node = n.accesskit_node();
            if node.raw_bounds().is_none() {
                continue;
            }
            match node.role() {
                Role::TextInput | Role::MultilineTextInput => fields.push(n.rect()),
                // What is out of sight isn't drawn, but it is there.
                Role::Button | Role::CheckBox | Role::ComboBox | Role::Label | Role::Link
                    if n.rect().right() > width + 1.0 =>
                {
                    let name = node.label().or(node.value()).unwrap_or_default();
                    self.add(page, width, &name);
                }
                _ => {}
            }
        }
        for s in &h.output().shapes {
            let clip = s.clip_rect;
            if !fields.iter().any(|f| f.expand(4.0).contains_rect(clip)) {
                self.of(&s.shape, clip, page, width);
            }
        }
    }

    fn of(&mut self, shape: &Shape, clip: Rect, page: &str, width: f32) {
        match shape {
            Shape::Vec(all) => all.iter().for_each(|s| self.of(s, clip, page, width)),
            Shape::Text(t) => {
                let text = t.visual_bounding_rect();
                let is_drawn = text.is_positive() && clip.y_range().intersects(text.y_range());
                let edge = clip.right().min(width);
                if is_drawn && !is_in_the_menu(t) && text.right() > edge + 0.5 {
                    self.add(page, width, t.galley.text());
                }
            }
            _ => {}
        }
    }

    fn add(&mut self, page: &str, width: f32, text: &str) {
        let text: String = text.chars().take(60).collect();
        self.0.insert(format!("{page}, {width}: {text}"));
    }
}

/// Whether it is in the drawn menu: the theme's colour is on nothing else, nor is the arrow.
fn is_in_the_menu(t: &egui::epaint::TextShape) -> bool {
    let colour = egui::Color32::from_rgb(1, 2, 3);
    let glyphs = &t.galley.job.sections;
    let is_so = t.override_text_color == Some(colour) || t.fallback_color == colour;
    is_so || glyphs.iter().all(|s| s.format.color == colour) || t.galley.text() == "›"
}

fn the_tabs(script: Script) {
    let mut beyond = Beyond::default();
    let stage = Stage::new(script);
    let [menu, item, cut] = [MENU, ITEM, CUT].map(|n| script.name(n));
    for size in SIZES {
        let mut h = stage.open(size);
        for tab in Tab::ALL {
            open_tab(&mut h, tab);
            settle(&mut h);
            beyond.look(&mut h, &format!("{tab:?}"));
        }

        let mut h = stage.open(size);
        press(&mut h, Role::ListBoxOption, &menu);
        beyond.look(&mut h, "Menu, a submenu");
        press(&mut h, Role::ListBoxOption, &item);
        if size != SIZES[0] {
            key(&mut h, Modifiers::NONE, Key::Enter);
        }
        beyond.look(&mut h, "Menu, an entry");
        for button in ["Add property", "Change icon"] {
            press(&mut h, Role::Button, button);
            beyond.look(&mut h, button);
            key(&mut h, Modifiers::NONE, Key::Escape);
        }

        // One of Windows' entries.
        let mut h = stage.open(size);
        press(&mut h, Role::ListBoxOption, &cut);
        if size != SIZES[0] {
            key(&mut h, Modifiers::NONE, Key::Enter);
        }
        beyond.look(&mut h, "Windows");
        press(&mut h, Role::Button, "Move it");
        press(&mut h, Role::ComboBox, "Submenu");
        beyond.look_once(&h, "Move it, Submenu");
        press(&mut h, Role::Button, &menu);
        press(&mut h, Role::ComboBox, "Place");
        press(&mut h, Role::Button, "Before…");
        press(&mut h, Role::ComboBox, "Entry");
        beyond.look_once(&h, "Move it, Entry");

        // What is in the lists of the rules, the files and the rest.
        // The file a value is set in.
        let set = [
            (Tab::Theme, &["Background", "Color"][..]),
            (Tab::Settings, &["General", "Show delay"]),
        ];
        for (tab, rows) in set {
            let mut h = stage.open(size);
            open_tab(&mut h, tab);
            for row in rows {
                press(&mut h, Role::ListBoxOption, row);
            }
            resize(&mut h, vec2(size.x, 1600.0));
            h.get_by_label("Set in");
            beyond.look_once(&h, &format!("{tab:?}, a value"));
        }
        for tab in [Tab::Rules, Tab::Files] {
            let start = || {
                let mut h = stage.open(size);
                open_tab(&mut h, tab);
                resize(&mut h, vec2(size.x, 1600.0));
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
                if !is_there(&h) {
                    h = start();
                }
                press(&mut h, Role::ListBoxOption, &row);
                let short: String = row.chars().take(12).collect();
                beyond.look_once(&h, &format!("{tab:?}, {short}"));
            }
        }
    }
    assert!(beyond.0.is_empty(), "{:#?}", beyond.0);
}

#[test]
fn a_long_latin_name_stays_on_the_tabs() {
    the_tabs(Script::Latin);
}

#[test]
fn a_long_hebrew_name_stays_on_the_tabs() {
    the_tabs(Script::Hebrew);
}

fn the_pages_and_dialogs(script: Script) {
    let mut beyond = Beyond::default();
    for size in SIZES {
        let stage = Stage::new(script);
        let old = LinkSet {
            time: "20261209-143000".into(),
            install_dir: stage.at(SHELL),
            links: [("shell.nss".into(), Some(stage.root.join("shell.nss")))].into(),
            folders: None,
            real: None,
        };
        history::record(&stage.td.path().join("data"), old, None).unwrap();
        let cfg = stage.td.path().join("cfg");
        let other = stage.at(OTHER);
        stage.write(&other);
        nss_editor::config::push_recent(&cfg, &stage.root).unwrap();
        nss_editor::config::push_recent(&cfg, &other).unwrap();

        let mut h = harness_as_started(stage.app(None));
        resize(&mut h, size);
        beyond.look(&mut h, "Start");
        resize(&mut h, SIZES[0]);
        open_more(&mut h, &["File", "Recent"]);
        beyond.look_once(&h, "More, Recent");

        let mut h = stage.open(size);
        press(&mut h, Role::Button, "Project ");
        beyond.look(&mut h, "Projects");
        key(&mut h, Modifiers::NONE, Key::Escape);

        key(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
        h.event(egui::Event::Text(script.name(ITEM)));
        h.run();
        settle(&mut h);
        beyond.look(&mut h, "Find");
        key(&mut h, Modifiers::NONE, Key::Enter);
        beyond.look(&mut h, "Find, found");

        // An entry that the menu doesn't have any more.
        let mut h = stage.open(size);
        press(&mut h, Role::ListBoxOption, &script.name(CUT));
        press(&mut h, Role::Button, "Right-click on: ");
        beyond.look(&mut h, "Situation");
        press(&mut h, Role::ListBoxOption, "Desktop");
        key(&mut h, Modifiers::NONE, Key::Escape);
        beyond.look(&mut h, "Not in the menu");

        for dialog in ["Install folder…", "Reload Shell…", "Switch back…"] {
            resize(&mut h, SIZES[0]);
            open_more(&mut h, &["Shell", dialog]);
            resize(&mut h, size);
            beyond.look(&mut h, dialog);
            if dialog == "Switch back…" {
                press(&mut h, Role::Button, "Restore");
                beyond.look(&mut h, "Restore");
            }
            key(&mut h, Modifiers::NONE, Key::Escape);
        }
        h.get_by_label("Apply…").click();
        h.run();
        settle(&mut h);
        beyond.look(&mut h, "Apply");

        // What isn't saved, before another project opens.
        let mut h = stage.open(SIZES[0]);
        insert_at_start(&mut h, &stage.tools(), "//");
        press(&mut h, Role::Button, "Project ");
        press(&mut h, Role::ListBoxOption, &script.file(OTHER));
        h.get_by_role_and_label(Role::Button, "Open").click();
        wait(&mut h);
        resize(&mut h, size);
        h.get_by_label("Unsaved changes");
        beyond.look(&mut h, "Unsaved changes");

        // A file that changed on disk.
        let mut h = stage.open(size);
        insert_at_start(&mut h, &stage.tools(), "// mine\n");
        h.run();
        beyond.look(&mut h, "Changed");
        change_on_disk(&mut h, &stage.tools(), "// theirs\n");
        h.run();
        beyond.look(&mut h, "Conflict");
        press(&mut h, Role::Button, "View diff");
        beyond.look(&mut h, "Conflict, diff");

        // Lost changes from the last time.
        let mut ws = nss_editor::workspace::Workspace::open(&stage.root).unwrap();
        let now = std::time::Instant::now();
        let kind = nss_editor::document::EditKind::Other;
        let doc = ws.doc_mut(&stage.tools()).unwrap();
        doc.set_text("// mine\n".into(), kind, now);
        let mut kept = nss_editor::recovery::Recovery::new(&stage.td.path().join("data"));
        kept.write(Some(&ws), now).unwrap();
        drop(kept);
        let mut h = stage.open(size);
        beyond.look(&mut h, "Recover");
    }
    assert!(beyond.0.is_empty(), "{:#?}", beyond.0);
}

#[test]
fn a_long_latin_name_stays_on_the_pages_and_dialogs() {
    the_pages_and_dialogs(Script::Latin);
}

#[test]
fn a_long_hebrew_name_stays_on_the_pages_and_dialogs() {
    the_pages_and_dialogs(Script::Hebrew);
}

/// What a file holds is cut off in a small window; its name and its tooltip say all of it.
#[test]
fn a_line_that_is_cut_off_is_whole_in_its_tooltip() {
    for script in [Script::Latin, Script::Hebrew] {
        let stage = Stage::new(script);
        let mut h = stage.open(SIZES[2]);
        open_tab(&mut h, Tab::Files);
        press(&mut h, Role::ListBoxOption, "shell.nss");
        let holds = h.get_by_label_contains("Holds ");
        let place = holds.rect();
        let whole = holds.accesskit_node().value().unwrap();
        assert!(whole.ends_with("and imports."), "{whole}");
        let drawn = |h: &H| {
            let shapes = &h.output().shapes;
            let texts = shapes.iter().filter_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == whole => Some(t.galley.elided),
                _ => None,
            });
            texts.collect::<Vec<_>>()
        };
        assert_eq!(drawn(&h), [true]);
        h.hover_at(place.center());
        for _ in 0..4 {
            h.step();
        }
        assert_eq!(drawn(&h), [true, false]);
    }
}
