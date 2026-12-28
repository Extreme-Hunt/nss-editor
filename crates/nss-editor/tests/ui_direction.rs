//! Names in two directions: wherever a title, a file, a folder or a project is named, the Latin
//! beside Hebrew is not mirrored. Everything here is called "… Paint" with a Hebrew word before it,
//! and every page of the tour is looked at: one that shows a name without `ui::direction` fails.
//! What the tour doesn't reach is in `common/tour.rs`.

mod common;
#[path = "common/tour.rs"]
mod tour;

use std::collections::BTreeSet;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Shape, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::App;
use tour::{NARROW, Names, Sight, Stage, WIDE, Word, press, resize};

struct Hebrew;

impl Names for Hebrew {
    fn title(&self, word: Word) -> String {
        let word = match word {
            Word::Menu => "תפריט",
            Word::Item => "פריט",
            Word::Tip => "פתח",
            Word::Hidden => "הסתר",
            Word::Expression => "חישוב",
            Word::Cut => "גזור",
            Word::Removed => "מחק",
            _ => unreachable!("no entry"),
        };
        format!("{word} Paint")
    }

    fn file(&self, word: Word) -> String {
        let name = match word {
            Word::Tools => "תיקיה Paint/כלים",
            Word::Theme => "תיקיה Paint/ערכה",
            Word::Unused => "ישן",
            Word::Missing => "חסר",
            Word::Project => "פרויקט",
            Word::Other => "אחר",
            Word::Shell => "מותקן",
            Word::Linked => "חלק",
            _ => unreachable!("no file"),
        };
        format!("{name} Paint")
    }

    fn part(&self) -> String {
        "תיקיה Paint".into()
    }

    fn search(&self) -> String {
        "Paint".into()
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

impl Mirrored {
    fn stop(&mut self, h: &mut H, page: &str, sight: Sight) {
        let page = format!("{page}, {}", h.ctx.content_rect().width());
        match sight {
            Sight::Page => self.look_closely(h, &page),
            Sight::List => self.look(h, &page),
        }
    }
}

#[test]
fn no_name_is_mirrored_on_the_tabs() {
    let h = Stage::new(&Hebrew).open(WIDE);
    assert!(
        h.query_by_label("Project פרויקט Paint").is_some(),
        "the name itself is what a screen reader gets"
    );
    let mut seen = Mirrored(BTreeSet::new());
    tour::tabs(&Hebrew, &[WIDE, NARROW], &mut |h, page, sight| {
        seen.stop(h, page, sight);
    });
    assert!(seen.0.is_empty(), "{:#?}", seen.0);
}

#[test]
fn no_name_is_mirrored_on_the_pages_and_dialogs() {
    let mut seen = Mirrored(BTreeSet::new());
    tour::pages(&Hebrew, &[WIDE, NARROW], &mut |h, page, sight| {
        seen.stop(h, page, sight);
    });
    assert!(seen.0.is_empty(), "{:#?}", seen.0);
}

/// What says why a drop is refused names the entry, too.
#[test]
fn no_name_is_mirrored_beside_the_pointer() {
    let stage = Stage::new(&Hebrew);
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
    let stage = Stage::new(&Hebrew);
    let mut h = stage.open(WIDE);
    press(&mut h, Role::ListBoxOption, "חישוב Paint");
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
        resize(&mut h, vec2(size.x, 1600.0));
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
    resize(&mut h, vec2(WIDE.x, 1600.0));
    press(&mut h, Role::ListBoxOption, "Cut, Windows");
    press(&mut h, Role::Button, "Move it");
    press(&mut h, Role::ComboBox, "Submenu");
    press(&mut h, Role::Button, &titles[0]);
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
