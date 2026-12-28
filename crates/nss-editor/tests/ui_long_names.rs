//! Titles, files and folders of 120 letters, in Latin and in Hebrew: no text goes on beyond the
//! right edge of where it is drawn, on any page of the tour, in a wide, a small and the smallest
//! window. What the tour doesn't reach is in `common/tour.rs`.
//! Fields are left out: what is typed scrolls in them. So is the drawn menu, which is as wide as
//! the real one. Nor are
//! tooltips looked at.

mod common;
#[path = "common/tour.rs"]
mod tour;

use std::collections::BTreeSet;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Rect, Shape, Vec2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Tab;
use tour::{NARROW, Names, Sight, Stage, WIDE, Word, press, resize, stretch};

const SIZES: [Vec2; 3] = [WIDE, NARROW, vec2(480.0, 320.0)];

enum Script {
    Latin,
    Hebrew,
}

impl Names for Script {
    /// A name of 120 letters and spaces; the first one tells one from another.
    fn title(&self, word: Word) -> String {
        let (start, words) = match self {
            Script::Latin => (
                'A',
                "bout the last files in the text editor of this computer ",
            ),
            Script::Hebrew => ('א', "פתיחת הקבצים האחרונים בעורך הטקסט של המחשב הזה ועוד "),
        };
        let first = char::from_u32(start as u32 + word as u32).unwrap();
        let name: String = std::iter::once(first)
            .chain(words.chars().cycle())
            .take(120)
            .collect();
        name.trim_end().to_string()
    }

    /// One long word.
    fn file(&self, word: Word) -> String {
        self.title(word).replace(' ', "")
    }

    /// Short, as Windows' links can't lead to a longer path.
    fn part(&self) -> String {
        "part".into()
    }

    fn search(&self) -> String {
        self.title(Word::Item)
    }
}

/// The texts that go on beyond their edge, by the page.
#[derive(Default)]
struct Beyond(BTreeSet<String>);

impl Beyond {
    /// At this size, and with all that is further down.
    fn look(&mut self, h: &mut H, page: &str) {
        self.look_once(h, page);
        let size = h.ctx.content_rect().size();
        stretch(h);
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

impl Beyond {
    fn stop(&mut self, h: &mut H, page: &str, sight: Sight) {
        match sight {
            Sight::Page => self.look(h, page),
            Sight::List => self.look_once(h, page),
        }
    }
}

fn the_tabs(script: Script) {
    let mut beyond = Beyond::default();
    tour::tabs(&script, &SIZES, &mut |h, page, sight| {
        beyond.stop(h, page, sight);
    });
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
    tour::pages(&script, &SIZES, &mut |h, page, sight| {
        beyond.stop(h, page, sight);
    });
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
        let stage = Stage::new(&script);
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
