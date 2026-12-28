//! What is clicked, right-clicked or dragged is the row that was seen at the press, whenever the
//! list is built anew.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Tab;
use nss_editor::document::EditKind;
use nss_model::edit::TextEdit;
use rowan::TextRange;

/// The names in the entries and in what their rows say.
const NAMES: [&str; 6] = ["qa", "qb", "qc", "qd", "qe", "qf"];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    Menu,
    Preview,
    Rules,
    Variables,
    Images,
    Files,
    Problems,
}

use Place::*;

/// Those whose rows have a menu and can be dragged.
const ROWS: [Place; 5] = [Menu, Preview, Rules, Variables, Images];

impl Place {
    /// The list, and the role of its rows.
    fn list(self) -> (&'static str, Role) {
        match self {
            Menu => ("Columns", Role::ListBoxOption),
            Preview => ("Menu preview", Role::MenuItem),
            Rules => ("Rules", Role::ListBoxOption),
            Variables => ("Variables", Role::ListBoxOption),
            Images => ("Images", Role::ListBoxOption),
            Files => ("In this file", Role::ListBoxOption),
            Problems => ("List of problems", Role::ListBoxOption),
        }
    }

    fn entry(self, name: &str) -> String {
        match self {
            Menu | Preview => format!("item(title='{name}' pos=top cmd='c')\n"),
            Rules => format!("remove(find='{name}')\n"),
            Variables => format!("${name} = 1\n"),
            Images => format!("@{name} = 1\n"),
            Files => format!("item(title='{name}')\n"),
            Problems => format!("item(title='x' {name}='y')\n"),
        }
    }

    fn open(self) -> (tempfile::TempDir, H) {
        let text: String = NAMES.iter().map(|n| self.entry(n)).collect();
        let (td, mut h) = project(&[("shell.nss", text.as_bytes())]);
        match self {
            Menu => open_tab(&mut h, Tab::Menu),
            Preview => open_tab(&mut h, Tab::Preview),
            Files => show_file(&mut h, "shell.nss"),
            Problems => open_in_tree(&mut h, "shell.nss"),
            _ => open_kind(&mut h, self.list().0),
        }
        (td, h)
    }

    /// The rows in sight, from the top.
    fn rows(self, h: &H) -> Vec<(&'static str, Rect)> {
        let (list, role) = self.list();
        let mut lists = h.query_all_by_label(list);
        let of_list = |n: &egui_kittest::Node| {
            self == Menu || self == Preview || n.accesskit_node().role() == Role::ListBox
        };
        let list = lists.find(of_list).expect("the list");
        let rows = list.query_all_by_role(role).filter_map(|n| {
            let label = n.accesskit_node().label()?;
            let name = NAMES.into_iter().find(|name| label.contains(name))?;
            let is_seen = h.ctx.content_rect().contains_rect(n.rect());
            is_seen.then_some((name, n.rect()))
        });
        let mut rows: Vec<_> = rows.collect();
        rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
        rows
    }
}

fn shell(td: &tempfile::TempDir) -> PathBuf {
    td.path().join("shell.nss")
}

fn text(h: &H, file: &Path) -> String {
    let ws = h.state().workspace().unwrap();
    ws.doc(file).unwrap().text().to_string()
}

fn names(text: &str) -> Vec<&'static str> {
    let name = |line: &str| NAMES.into_iter().find(|n| line.contains(n));
    text.lines().filter_map(name).collect()
}

fn selected(h: &mut H) -> Option<&'static str> {
    let (_, entry) = h.state_mut().current_entry()?;
    names(&entry.syntax().text().to_string()).first().copied()
}

/// Deletes `line` of the file, or puts `new` below it, as an edit in the app does.
fn edit(h: &mut H, file: &Path, line: &str, new: Option<String>) {
    let start = text(h, file).find(line).unwrap() as u32;
    let end = start + line.len() as u32;
    let start = if new.is_some() { end } else { start };
    let edit = TextEdit {
        range: TextRange::new(start.into(), end.into()),
        insert: new.unwrap_or_default(),
    };
    h.state_mut()
        .edit_file(file, EditKind::Other, |_| vec![edit])
        .unwrap();
}

/// The refresh that was held comes in the next frame.
fn let_refresh_come(h: &mut H) {
    let ws = h.state_mut().workspace_mut().unwrap();
    ws.set_refresh_delay(Duration::ZERO);
}

fn button(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// The same numbers in each run.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % n as u64) as usize
    }
}

/// Frames, with the refresh coming in one of them.
struct Steps {
    left: usize,
}

impl Steps {
    fn step(&mut self, h: &mut H, event: Option<Event>) {
        if self.left == 0 {
            let_refresh_come(h);
        }
        self.left = self.left.wrapping_sub(1);
        h.input_mut().events.extend(event);
        h.step();
    }

    fn has_come(&self) -> bool {
        self.left > usize::MAX / 2
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Gesture {
    Click,
    Menu,
    Drag,
}

/// One gesture on a row a moment after an edit. What went wrong, if so, and whether it did
/// something.
fn try_one(place: Place, gesture: Gesture, seed: u64) -> Result<bool, String> {
    let mut random = Random((seed << 32) + ((place as u64) << 16) + gesture as u64);
    let r = &mut random;
    let (td, mut h) = place.open();
    let file = shell(&td);
    let rows = place.rows(&h);
    assert!(rows.len() > 1, "{place:?}");
    if r.below(2) == 0 {
        h.hover_at(rows[r.below(rows.len())].1.center());
        let at = rows[r.below(rows.len())].1.center();
        for pressed in [true, false] {
            h.event(button(at, PointerButton::Primary, pressed));
        }
        h.run();
    }
    let rows = place.rows(&h);
    hold_refresh(&mut h);
    let edited = NAMES[r.below(6)];
    let line = place.entry(edited);
    let is_deleted = r.below(3) > 0;
    let new = (!is_deleted).then(|| place.entry("new"));
    edit(&mut h, &file, &line, new);
    let before = text(&h, &file);
    // Only a drag that begins after the build does something.
    let most = if gesture == Gesture::Drag { 7 } else { 14 };
    let mut steps = Steps {
        left: r.below(most),
    };
    let (primary, secondary) = (PointerButton::Primary, PointerButton::Secondary);

    let at = rows[r.below(rows.len())].1.center();
    steps.step(&mut h, Some(Event::PointerMoved(at)));
    for _ in 0..r.below(6) {
        steps.step(&mut h, None);
    }
    // What is seen at the press.
    let seen = place.rows(&h);
    let seen = seen.iter().find(|(_, rect)| rect.contains(at));
    let Some(&(name, _)) = seen else {
        return Ok(false);
    };
    let is_gone = is_deleted && name == edited;
    let wrong = |what: String| Err(format!("{place:?} {gesture:?} {seed}, {name}: {what}"));
    let pause = r.below(6);
    let press = |h: &mut H, steps: &mut Steps, which, pause| {
        steps.step(h, Some(button(at, which, true)));
        for _ in 0..pause {
            steps.step(h, None);
        }
    };
    match gesture {
        Gesture::Click => {
            press(&mut h, &mut steps, primary, pause.min(2));
            steps.step(&mut h, Some(button(at, primary, false)));
            // The status bar is drawn before the list.
            h.step();
            let is_refused = status_text(&h).contains("The file changed; try again");
            let before = selected(&mut h);
            let_refresh_come(&mut h);
            h.run();
            let expected = (!is_gone).then_some(name);
            let now = selected(&mut h);
            // These only say that nothing was selected.
            let expected = match place {
                Files if is_refused => None,
                Problems if is_refused => before,
                _ => expected,
            };
            if now != expected {
                return wrong(format!("selected {now:?}"));
            }
            Ok(true)
        }
        Gesture::Menu => {
            press(&mut h, &mut steps, secondary, pause.min(2));
            steps.step(&mut h, Some(button(at, secondary, false)));
            for _ in 0..2 + r.below(4) {
                steps.step(&mut h, None);
            }
            let delete = h.query_by_label("Delete Del").map(|n| n.rect().center());
            let Some(at) = delete else {
                return match is_gone {
                    true => Ok(false),
                    false => wrong("no menu".into()),
                };
            };
            let is_built = steps.has_come();
            steps.step(&mut h, Some(Event::PointerMoved(at)));
            steps.step(&mut h, Some(button(at, primary, true)));
            steps.step(&mut h, Some(button(at, primary, false)));
            h.step();
            let mut expected = names(&before);
            let now = names(&text(&h, &file));
            if now == expected && !is_built {
                return Ok(false);
            }
            expected.retain(|n| *n != name);
            if now != expected {
                return wrong(format!("deleted: {:?} to {now:?}", names(&before)));
            }
            Ok(true)
        }
        Gesture::Drag => {
            press(&mut h, &mut steps, primary, pause);
            let to = rows[r.below(rows.len())].1;
            let to = to.center() + vec2(0.0, to.height() * [-0.4, 0.4][r.below(2)]);
            for i in 1..=3 {
                let at = at + (to - at) * (i as f32 / 3.0) + vec2(8.0, 0.0);
                steps.step(&mut h, Some(Event::PointerMoved(at)));
            }
            let to = to + vec2(8.0, 0.0);
            steps.step(&mut h, Some(button(to, primary, false)));
            h.step();
            let now = text(&h, &file);
            // It gets another place in the text, or another `pos=`.
            let others = |text: &str| {
                let lines = text.lines().filter(|l| !l.contains(name));
                lines.map(String::from).collect::<Vec<_>>()
            };
            if others(&before) != others(&now) {
                return wrong(format!("moved: {before:?} to {now:?}"));
            }
            Ok(before != now)
        }
    }
}

fn try_all(gesture: Gesture, places: &[Place]) {
    let mut wrong = Vec::new();
    for &place in places {
        let mut done = 0;
        for seed in 0..runs() {
            match try_one(place, gesture, seed) {
                Ok(did) => done += usize::from(did),
                Err(what) => wrong.push(what),
            }
        }
        println!("{place:?} {gesture:?}: {done} of {} did something", runs());
        if done == 0 {
            wrong.push(format!("{place:?}: nothing was done"));
        }
    }
    assert!(wrong.is_empty(), "{}: {wrong:#?}", wrong.len());
}

/// More of them: `NSS_POINTER_RUNS=200`.
fn runs() -> u64 {
    let runs = std::env::var("NSS_POINTER_RUNS").ok();
    runs.and_then(|n| n.parse().ok()).unwrap_or(10)
}

#[test]
fn a_click_is_for_the_row_that_was_pressed() {
    try_all(Gesture::Click, &ROWS);
    try_all(Gesture::Click, &[Files, Problems]);
}

#[test]
fn a_right_click_menu_is_for_the_row_it_was_opened_on() {
    try_all(Gesture::Menu, &ROWS);
}

#[test]
fn a_drag_takes_the_row_that_was_pressed() {
    try_all(Gesture::Drag, &ROWS);
}

/// A new file comes into the list while the button is down.
#[test]
fn a_click_is_for_the_file_that_was_pressed() {
    for tab in [Tab::Files, Tab::Text] {
        let files = ["shell.nss", "m.nss", "z.nss"];
        let (td, mut h) = project(&files.map(|f| (f, "item(title='x')\n".as_bytes())));
        open_tab(&mut h, tab);
        let list = if tab == Tab::Files {
            "Project"
        } else {
            "Project files"
        };
        let row = |h: &H, name: &str| {
            let list = h.get_by_role_and_label(Role::ListBox, list);
            let row = list.query_by_role_and_label(Role::ListBoxOption, name);
            row.map(|r| (r.rect(), r.accesskit_node().is_selected()))
        };
        let at = row(&h, "m.nss").unwrap().0.center();
        h.hover_at(at);
        h.step();
        h.event(button(at, PointerButton::Primary, true));
        h.step();
        std::fs::write(td.path().join("a.nss"), "").unwrap();
        // For the watcher.
        std::thread::sleep(Duration::from_millis(500));
        h.step();
        h.event(button(at, PointerButton::Primary, false));
        h.step();
        settle(&mut h);
        assert!(row(&h, "a.nss").is_some(), "the list is a new one");
        assert_eq!(row(&h, "m.nss").unwrap().1, Some(true), "{tab:?}");
    }
}

/// A look at the whole folder is done beside the window, and its end can come while the button is
/// down, too.
#[test]
fn a_look_at_the_folder_waits_for_a_click() {
    let files = ["shell.nss", "m.nss", "z.nss"];
    let (td, mut h) = project(&files.map(|f| (f, "item(title='x')\n".as_bytes())));
    open_tab(&mut h, Tab::Files);
    let row = |h: &H| {
        let list = h.get_by_role_and_label(Role::ListBox, "Project");
        let row = list.get_by_role_and_label(Role::ListBoxOption, "m.nss");
        (row.rect(), row.accesskit_node().is_selected())
    };
    let at = row(&h).0.center();
    h.hover_at(at);
    h.step();
    let new = td.path().join("a").join("a.nss");
    std::fs::create_dir(new.parent().unwrap()).unwrap();
    std::fs::write(&new, "").unwrap();
    // For the watcher. The next frame starts the look.
    std::thread::sleep(Duration::from_millis(500));
    h.step();
    h.event(button(at, PointerButton::Primary, true));
    h.step();
    std::thread::sleep(Duration::from_millis(500));
    h.step();
    let is_there = |h: &H| h.state().workspace().unwrap().doc(&new).is_some();
    assert!(!is_there(&h), "the click is not over");
    h.event(button(at, PointerButton::Primary, false));
    h.step();
    settle(&mut h);
    common::wait(&mut h);
    assert!(is_there(&h));
    assert_eq!(row(&h).1, Some(true));
}

/// The left button is held while the right one is clicked: what comes of that is nobody's to know.
#[test]
fn a_held_button_does_not_stop_the_refresh() {
    let (td, mut h) = Rules.open();
    let file = shell(&td);
    let at = Rules.rows(&h)[2].1.center();
    hold_refresh(&mut h);
    edit(&mut h, &file, &Rules.entry("qa"), None);
    let mut steps = Steps { left: 0 };
    let (primary, secondary) = (PointerButton::Primary, PointerButton::Secondary);
    steps.step(&mut h, Some(Event::PointerMoved(at)));
    hold_refresh(&mut h);
    edit(&mut h, &file, &Rules.entry("qb"), None);
    let seen = Rules.rows(&h).len();
    let mut steps = Steps { left: 1 };
    steps.step(&mut h, Some(button(at, primary, true)));
    steps.step(&mut h, Some(button(at, secondary, true)));
    steps.step(&mut h, Some(button(at, secondary, false)));
    assert_eq!(Rules.rows(&h).len(), seen, "it may still be a click");
    for _ in 0..6 {
        steps.step(&mut h, None);
    }
    assert_eq!(Rules.rows(&h).len(), seen - 1);
    // Letting go of it, or moving, does nothing to the row that is there now.
    steps.step(&mut h, Some(button(at, primary, false)));
    h.run();
    assert_eq!(selected(&mut h), Some("qd"));
}

/// In a narrow window a click asks for the details. They come with the selection when that has to
/// wait for the new menu.
#[test]
fn a_late_selection_opens_the_details_that_were_asked_for() {
    for place in [Menu, Preview, Rules] {
        for by_key in [false, true] {
            let (td, mut h) = place.open();
            h.set_size(vec2(640.0, 480.0));
            h.run();
            hold_refresh(&mut h);
            edit(&mut h, &shell(&td), &place.entry("qa"), None);
            h.step();
            let at = place.rows(&h)[1].1.center();
            h.hover_at(at);
            h.event(button(at, PointerButton::Primary, true));
            h.event(button(at, PointerButton::Primary, false));
            h.run();
            if by_key {
                h.key_press(Key::Enter);
                h.run();
            }
            let has_details = |h: &H| h.query_by_label("Details panel").is_some();
            assert!(!has_details(&h), "{place:?}");
            assert_eq!(selected(&mut h), None);
            let_refresh_come(&mut h);
            h.run();
            assert_eq!(selected(&mut h), Some("qb"), "{place:?}");
            assert!(has_details(&h), "{place:?} {by_key}");
            if by_key && place != Preview {
                let mut all = h.root().children_recursive();
                let field = all.find(|n| n.is_focused()).expect("a field");
                assert_eq!(field.accesskit_node().role(), Role::TextInput);
            }
        }
    }
}

/// A right-click asks for no details.
#[test]
fn a_late_selection_of_a_right_click_opens_no_details() {
    for place in [Menu, Preview, Rules] {
        let (td, mut h) = place.open();
        h.set_size(vec2(640.0, 480.0));
        h.run();
        hold_refresh(&mut h);
        edit(&mut h, &shell(&td), &place.entry("qa"), None);
        h.step();
        for (row, which) in [(2, PointerButton::Primary), (1, PointerButton::Secondary)] {
            let at = place.rows(&h)[row].1.center();
            h.hover_at(at);
            h.event(button(at, which, true));
            h.event(button(at, which, false));
            h.run();
        }
        let_refresh_come(&mut h);
        h.run();
        assert_eq!(selected(&mut h), Some("qb"), "{place:?}");
        assert!(h.query_by_label("Details panel").is_none(), "{place:?}");
    }
}

/// The row of an entry that was deleted is there, and looks chosen, until the refresh.
#[test]
fn a_click_on_a_deleted_row_in_files_does_not_leave_its_neighbour_selected() {
    let (_td, mut h) = Files.open();
    let click = |h: &mut H| {
        // The form comes beside the list.
        let at = Files.rows(h)[1].1.center();
        h.hover_at(at);
        h.event(button(at, PointerButton::Primary, true));
        h.event(button(at, PointerButton::Primary, false));
        h.run();
    };
    click(&mut h);
    assert_eq!(selected(&mut h), Some("qb"));
    hold_refresh(&mut h);
    h.key_press(Key::Delete);
    h.run();
    assert_eq!(selected(&mut h), Some("qc"));
    click(&mut h);
    assert_eq!(selected(&mut h), None);
    assert!(status_text(&h).contains("The file changed; try again"));
}
