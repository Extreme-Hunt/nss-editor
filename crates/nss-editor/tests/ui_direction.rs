//! Names in two directions: wherever a title, a file, a folder or a project is named, the Latin
//! beside Hebrew is not mirrored. Everything here is called "… Paint" with a Hebrew word before it,
//! and every page is looked at, so a new place that shows a name without `ui::direction` fails.

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, Shape, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_editor::install::history::{self, LinkSet};
use nss_editor::install::{FoundBy, Install};

const FILES: [(&str, &str); 4] = [
    (
        "shell.nss",
        "import 'תיקיה Paint/כלים Paint.nss'\nimport 'תיקיה Paint/ערכה Paint.nss'\n\
menu(title='תפריט Paint') { item(title='פריט Paint' cmd='a.exe') }\n\
item(title='הסתר Paint' type='taskbar' cmd='a.exe')\n\
item(title='פתח Paint' tip='רמז Paint' cmd='a.exe')\n\
item(title=if(1, 'חישוב Paint', 'x') cmd='a.exe')\n",
    ),
    (
        "תיקיה Paint/כלים Paint.nss",
        "modify(where=this.id==id.cut title='גזור Paint')\nremove(find='מחק Paint')\n\
item(titel='שגוי Paint' title='שגוי Paint' cmd='a.exe')\n",
    ),
    (
        "תיקיה Paint/ערכה Paint.nss",
        "theme\n{\n\tbackground.color=#112233\n}\nsettings\n{\n\tshowdelay=200\n}\n",
    ),
    ("ישן Paint.nss", "item(title='ישן Paint' cmd='a.exe')\n"),
];

fn write(root: &Path) {
    for (file, text) in FILES {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

/// The texts on the screen with "Paint" from right to left, or a Hebrew word from left to right:
/// egui has a text go the way of its first letter.
struct Mirrored(BTreeSet<String>);

fn is_mirrored(text: &str, line: &str) -> bool {
    let is_hebrew = |c: char| ('\u{5d0}'..='\u{5ea}').contains(&c);
    let mut words = text.split(|c| !is_hebrew(c)).filter(|w| !w.is_empty());
    line.contains("aP") || words.any(|w| line.contains(w))
}

impl Mirrored {
    fn look(&mut self, h: &H, page: &str) {
        fn of(shape: &Shape, page: &str, out: &mut BTreeSet<String>) {
            match shape {
                Shape::Vec(all) => all.iter().for_each(|s| of(s, page, out)),
                Shape::Text(t) => {
                    for row in &t.galley.rows {
                        // Without the extra ones egui adds after such a word.
                        let drawn = row.glyphs.iter().filter(|g| g.advance_width > 0.0);
                        let line: String = drawn.map(|g| g.chr).collect();
                        if is_mirrored(t.galley.text(), &line) {
                            out.insert(format!("{page}: {}", t.galley.text()));
                        }
                    }
                }
                _ => {}
            }
        }
        for s in &h.output().shapes {
            of(&s.shape, page, &mut self.0);
        }
    }

    /// With what each button, link and text says when the pointer is on it.
    fn look_closely(&mut self, h: &mut H, page: &str) {
        self.look(h, page);
        let window = h.ctx.content_rect();
        let all: Vec<egui::Rect> = h
            .root()
            .children_recursive()
            .filter(|n| {
                let node = n.accesskit_node();
                node.raw_bounds().is_some()
                    && matches!(
                        node.role(),
                        Role::Button | Role::Link | Role::Label | Role::ListBoxOption | Role::Tab
                    )
            })
            .map(|n| n.rect())
            .filter(|r| window.contains(r.center()))
            .collect();
        for rect in all {
            h.hover_at(rect.center());
            // The tooltip is laid out before it is drawn.
            for _ in 0..3 {
                h.step();
            }
            self.look(h, &format!("{page}, tooltip"));
        }
        h.hover_at(egui::pos2(window.right() - 1.0, 1.0));
        h.run();
    }
}

fn key(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run();
    settle(h);
}

struct Stage {
    td: tempfile::TempDir,
    root: PathBuf,
}

impl Stage {
    fn new() -> Stage {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().join("פרויקט Paint");
        write(&root);
        let shell = td.path().join("מותקן Paint");
        std::fs::create_dir_all(&shell).unwrap();
        for file in ["shell.dll", "shell.nss"] {
            std::fs::write(shell.join(file), "").unwrap();
        }
        Stage { td, root }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.td.path().join(name)
    }

    fn install(&self) -> Install {
        Install {
            dir: self.at("מותקן Paint"),
            found_by: FoundBy::Registry,
            config_override: None,
        }
    }

    fn app(&self, project: Option<PathBuf>) -> App {
        let install = self.install();
        let found = install.clone();
        App::new(project, Some(self.at("cfg")))
            .with_helper_detector(move || Some(found.clone()))
            .with_install(Some(install))
            .with_data_dir(self.at("data"))
    }

    fn open(&self, size: egui::Vec2) -> H {
        let mut h = harness_as_started(self.app(Some(self.root.clone())));
        h.set_size(size);
        h.run();
        settle(&mut h);
        h
    }
}

const WIDE: egui::Vec2 = vec2(1280.0, 800.0);
const NARROW: egui::Vec2 = vec2(640.0, 400.0);

fn click(h: &mut H, role: Role, name: &str) {
    let node = |h: &H, act: &dyn Fn(&egui_kittest::Node)| {
        let nodes: Vec<_> = h.query_all_by_role_and_label(role, name).collect();
        let node = nodes
            .last()
            .unwrap_or_else(|| panic!("no {role:?} {name:?}"));
        act(node);
    };
    node(h, &|n| n.scroll_to_me());
    h.run();
    node(h, &|n| n.click());
    h.run();
    settle(h);
}

/// Clicks the row of the columns; those out of sight aren't there.
fn choose(h: &mut H, row: &str) {
    let size = h.ctx.content_rect().size();
    h.set_size(vec2(size.x, 1600.0));
    h.run();
    click(h, Role::ListBoxOption, row);
    h.set_size(size);
    h.run();
}

#[test]
fn no_name_is_mirrored_on_the_tabs() {
    let mut seen = Mirrored(BTreeSet::new());
    for (size, at) in [(WIDE, "wide"), (NARROW, "narrow")] {
        let stage = Stage::new();
        let mut h = stage.open(size);
        assert!(
            h.query_by_label("Project פרויקט Paint").is_some(),
            "the name itself is what a screen reader gets"
        );
        for tab in Tab::ALL {
            open_tab(&mut h, tab);
            settle(&mut h);
            seen.look_closely(&mut h, &format!("{tab:?}, {at}"));
        }

        // The menu's columns, in a narrow window with the way back.
        let mut h = stage.open(size);
        choose(&mut h, "חישוב Paint");
        seen.look_closely(&mut h, &format!("Menu, an expression, {at}"));
        let mut h = stage.open(size);
        for row in ["תפריט Paint", "פריט Paint"] {
            choose(&mut h, row);
            seen.look_closely(&mut h, &format!("Menu, {row}, {at}"));
        }
        for (button, page) in [("Add property", "Add"), ("Change icon", "Icon")] {
            click_in_form(&mut h, button);
            seen.look_closely(&mut h, &format!("{page}, {at}"));
            key(&mut h, Modifiers::NONE, Key::Escape);
        }

        // One of Windows' entries.
        let mut h = stage.open(size);
        choose(&mut h, "גזור Paint, Windows");
        if size == NARROW {
            key(&mut h, Modifiers::NONE, Key::Enter);
        }
        seen.look_closely(&mut h, &format!("Windows, {at}"));
        click(&mut h, Role::Button, "Move it");
        click(&mut h, Role::ComboBox, "Submenu");
        seen.look(&h, &format!("Move it, Submenu, {at}"));
        click(&mut h, Role::Button, "תפריט Paint");
        click(&mut h, Role::ComboBox, "Place");
        click(&mut h, Role::Button, "Before…");
        seen.look(&h, &format!("Move it, before, {at}"));
        click(&mut h, Role::ComboBox, "Entry");
        seen.look(&h, &format!("Move it, Entry, {at}"));

        // The lists of the rules and the files.
        let mut h = stage.open(size);
        for tab in [Tab::Rules, Tab::Files, Tab::Theme, Tab::Settings] {
            open_tab(&mut h, tab);
            let rows: Vec<String> = h
                .query_all_by_role(Role::ListBoxOption)
                .filter_map(|n| n.accesskit_node().label())
                .take(12)
                .collect();
            for row in rows {
                if h.query_by_role_and_label(Role::ListBoxOption, &row)
                    .is_some()
                {
                    click(&mut h, Role::ListBoxOption, &row);
                    seen.look_closely(&mut h, &format!("{tab:?}, {row}, {at}"));
                }
            }
        }
    }
    assert!(seen.0.is_empty(), "{:#?}", seen.0);
}

#[test]
fn no_name_is_mirrored_on_the_pages_and_dialogs() {
    let mut seen = Mirrored(BTreeSet::new());
    for (size, at) in [(WIDE, "wide"), (NARROW, "narrow")] {
        let stage = Stage::new();
        let old = LinkSet {
            time: "20261209-143000".into(),
            install_dir: stage.at("מותקן Paint"),
            links: [("shell.nss".into(), Some(stage.root.join("shell.nss")))].into(),
            folders: None,
            real: None,
        };
        history::record(&stage.at("data"), old, None).unwrap();
        nss_editor::config::push_recent(&stage.at("cfg"), &stage.root).unwrap();

        // Without a project.
        let mut h = harness_as_started(stage.app(None));
        h.set_size(size);
        h.run();
        seen.look_closely(&mut h, &format!("Start, {at}"));
        h.set_size(WIDE);
        h.run();
        open_more(&mut h, &["File", "Recent"]);
        seen.look(&h, &format!("More, Recent, {at}"));

        let mut h = stage.open(size);
        h.get_by_label("Project פרויקט Paint").click();
        h.run();
        seen.look_closely(&mut h, &format!("Projects, {at}"));
        key(&mut h, Modifiers::NONE, Key::Escape);

        // Find, with a match chosen.
        key(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
        h.event(egui::Event::Text("Paint".into()));
        h.run();
        settle(&mut h);
        seen.look_closely(&mut h, &format!("Find, {at}"));
        key(&mut h, Modifiers::NONE, Key::Enter);
        seen.look_closely(&mut h, &format!("Find, found, {at}"));
        if size == WIDE {
            let file = h
                .query_all_by_role(Role::ListBoxOption)
                .filter_map(|n| n.accesskit_node().label())
                .find(|n| n.starts_with("תיקיה Paint/כלים Paint.nss"))
                .unwrap();
            click(&mut h, Role::ListBoxOption, &file);
            h.get_by_label("4 matches in תיקיה Paint/כלים Paint.nss");
            seen.look(&h, "Find, in a file");

            // One of Windows' entries that the menu doesn't have any more.
            let mut h = stage.open(size);
            choose(&mut h, "גזור Paint, Windows");
            h.get_by_label_contains("Right-click on: ").click();
            h.run();
            click(&mut h, Role::ListBoxOption, "Desktop");
            key(&mut h, Modifiers::NONE, Key::Escape);
            h.get_by_label("'גזור Paint' isn't in this menu");
            seen.look(&h, "Not in the menu");
        }

        // An install that links to a part of the project.
        let install = Install {
            dir: stage.at(&format!("חלק Paint {at}")),
            ..stage.install()
        };
        std::fs::create_dir(&install.dir).unwrap();
        let link = install.dir.join("shell.nss");
        assert!(make_junction(&stage.root.join("תיקיה Paint"), &link));
        let app = App::new(Some(stage.root.clone()), None).with_install(Some(install));
        let mut h = harness_as_started(app);
        h.set_size(size);
        h.run();
        settle(&mut h);
        h.get_by_label_contains("Live, except");
        seen.look_closely(&mut h, &format!("Live, {at}"));

        // What isn't saved, before another project opens.
        let other = stage.at(&format!("אחר Paint {at}"));
        write(&other);
        nss_editor::config::push_recent(&stage.at("cfg"), &other).unwrap();
        let mut h = stage.open(WIDE);
        insert_at_start(&mut h, &stage.root.join("תיקיה Paint/כלים Paint.nss"), "//");
        h.get_by_label("Project פרויקט Paint").click();
        h.run();
        let name = other.file_name().unwrap().to_str().unwrap();
        click(&mut h, Role::ListBoxOption, name);
        h.get_by_role_and_label(Role::Button, "Open").click();
        wait(&mut h);
        h.set_size(size);
        h.run();
        h.get_by_label("Unsaved changes");
        seen.look(&h, &format!("Unsaved changes, {at}"));

        // A situation with a name of its own, that isn't saved.
        let mut h = stage.open(size);
        h.get_by_label_contains("Right-click on: ").click();
        h.run();
        let name = h.query_all_by_role(Role::TextInput).next().is_some();
        assert!(name || size == NARROW);
        seen.look_closely(&mut h, &format!("Situation, {at}"));
        key(&mut h, Modifiers::NONE, Key::Escape);

        for dialog in ["Install folder…", "Reload Shell…", "Switch back…"] {
            // In a small window the submenu lies over the bar, where `open_more` doesn't look.
            h.set_size(WIDE);
            h.run();
            open_more(&mut h, &["Shell", dialog]);
            h.set_size(size);
            h.run();
            seen.look_closely(&mut h, &format!("{dialog} {at}"));
            if dialog == "Switch back…" {
                h.get_by_label("Restore").click();
                h.run();
                seen.look_closely(&mut h, &format!("Restore, {at}"));
            }
            key(&mut h, Modifiers::NONE, Key::Escape);
        }
        h.get_by_label("Apply…").click();
        h.run();
        settle(&mut h);
        seen.look_closely(&mut h, &format!("Apply, {at}"));
        key(&mut h, Modifiers::NONE, Key::Escape);

        // Saving names the file, and a file that changed on disk is asked about.
        let mut h = stage.open(size);
        let file = stage.root.join("תיקיה Paint/כלים Paint.nss");
        insert_at_start(&mut h, &file, "// mine\n");
        h.run();
        seen.look_closely(&mut h, &format!("Changed, {at}"));
        change_on_disk(&mut h, &file, "// theirs\n");
        h.run();
        seen.look_closely(&mut h, &format!("Conflict, {at}"));
        h.get_by_label("View diff").click();
        h.run();
        seen.look_closely(&mut h, &format!("Conflict, diff, {at}"));

        // Lost changes from the last time.
        let mut ws = nss_editor::workspace::Workspace::open(&stage.root).unwrap();
        let now = std::time::Instant::now();
        let doc = ws.doc_mut(&stage.root.join("shell.nss")).unwrap();
        doc.set_text(
            "// mine\n".into(),
            nss_editor::document::EditKind::Other,
            now,
        );
        let mut kept = nss_editor::recovery::Recovery::new(&stage.at("data"));
        kept.write(Some(&ws), now).unwrap();
        drop(kept);
        let mut h = stage.open(size);
        seen.look_closely(&mut h, &format!("Recover, {at}"));
    }
    assert!(seen.0.is_empty(), "{:#?}", seen.0);
}

/// What says why a drop is refused names the entry, too.
#[test]
fn no_name_is_mirrored_beside_the_pointer() {
    let stage = Stage::new();
    let mut h = stage.open(WIDE);
    let mut seen = Mirrored(BTreeSet::new());
    let row = |h: &H, name: &str| column_row(h, name).rect();
    let from = row(&h, "פתח Paint");
    h.hover_at(from.center());
    h.step();
    h.drag_at(from.center());
    h.step();
    for name in ["תפריט Paint", "פתח Paint", "גזור Paint, Windows"] {
        let to = row(&h, name);
        for y in [to.top() + 2.0, to.center().y, to.bottom() - 2.0] {
            h.hover_at(egui::pos2(to.center().x, y));
            for _ in 0..4 {
                h.step();
            }
            seen.look(&h, "a drag");
        }
    }
    h.drop_at(from.center());
    h.run();
    assert!(seen.0.is_empty(), "{:#?}", seen.0);
}

/// The caret of a field counts the letters drawn: one too many puts it too far on.
#[test]
fn an_expression_has_a_letter_drawn_for_each_of_its_own() {
    let stage = Stage::new();
    let mut h = stage.open(WIDE);
    choose(&mut h, "חישוב Paint");
    let expression = "if(1, 'חישוב Paint', 'x')";
    let drawn: Vec<usize> = h
        .output()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == expression => Some(&t.galley),
            _ => None,
        })
        .map(|galley| galley.rows[0].glyphs.len())
        .collect();
    assert_eq!(drawn, [expression.chars().count()]);
}

/// The names here are too long for where they stand: their beginning is there, and "…".
#[test]
fn a_name_that_is_cut_off_keeps_its_beginning() {
    const LONG: [&str; 3] = [
        "אבגדה פתיחת הקבצים האחרונים בעורך הטקסט של המחשב הזה ועוד הרבה מאוד מילים נוספות",
        "ابتث فتح الملفات الأخيرة في محرر النصوص على هذا الكمبيوتر وكلمات أخرى كثيرة جدا هنا",
        "Open אבגדה פתיחת הקבצים האחרונים בעורך הטקסט של המחשב הזה ועוד הרבה מאוד מילים",
    ];
    // The first letters, as they stand on the line: from the right.
    const FIRST: [&str; 3] = ["הדגבא", "ثتبا", "הדגבא"];
    let td = tempfile::tempdir().unwrap();
    let root = td.path().join(LONG[0]);
    std::fs::create_dir(&root).unwrap();
    // Longer than the widest list, too.
    let titles = LONG.map(|name| format!("{name} {name}"));
    let items = titles
        .iter()
        .map(|name| format!("menu(title='{name}') {{ item(title='a') }}\n"));
    let items: String = items.collect();
    std::fs::write(root.join("shell.nss"), items).unwrap();
    let mut h = harness_as_started(App::new(Some(root), None));
    for size in [WIDE, NARROW, vec2(480.0, 320.0)] {
        h.set_size(vec2(size.x, 1600.0));
        h.run();
        settle(&mut h);
        let named = [LONG[0]].into_iter().zip([FIRST[0]]);
        let titled = titles.iter().map(String::as_str).zip(FIRST);
        for (name, first) in named.chain(titled) {
            let output = h.output();
            let drawn: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == name && t.galley.elided => {
                        Some((s.clip_rect, t))
                    }
                    _ => None,
                })
                .collect();
            assert!(!drawn.is_empty(), "{name} at {size}: its text stays whole");
            for (clip, text) in drawn {
                let glyphs = text.galley.rows[0].glyphs.iter();
                let line: String = glyphs
                    .filter(|g| g.advance_width > 0.0)
                    .map(|g| g.chr)
                    .collect();
                assert!(line.contains(first) && line.contains('…'), "{size}: {line}");
                assert!(clip.x_range().contains(text.visual_bounding_rect().right()));
            }
        }
    }

    // The box of a list.
    h.set_size(vec2(WIDE.x, 1600.0));
    h.run();
    click(&mut h, Role::ListBoxOption, "Cut, Windows");
    click(&mut h, Role::Button, "Move it");
    click(&mut h, Role::ComboBox, "Submenu");
    click(&mut h, Role::Button, &titles[0]);
    let list = h.get_by_role_and_label(Role::ComboBox, "Submenu");
    assert_eq!(list.value().as_deref(), Some(titles[0].as_str()));
    let place = list.rect();
    let line = h.output().shapes.iter().find_map(|s| match &s.shape {
        Shape::Text(t) if place.contains(t.pos) => {
            Some(t.galley.rows[0].glyphs.iter().map(|g| g.chr).collect())
        }
        _ => None,
    });
    let line: String = line.unwrap();
    assert!(line.contains(FIRST[0]) && line.contains('…'), "{line}");
}
