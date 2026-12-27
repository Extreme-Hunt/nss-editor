//! Selection sync between outline, problems, inspector and the text cursor;
//! diagnostic hover; the external-change prompt.

mod common;

use std::time::{Duration, Instant};

use common::*;
use eframe::egui::accesskit::Toggled;
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{Selection, Tab};
use nss_editor::document::EditKind;
use nss_editor::workspace::FsChange;
use nss_model::outline::OutlineNode;
use rowan::{TextRange, TextSize};

/// Scrolls a labelled row of a labelled region into view, then clicks it.
fn click_row(harness: &mut H, part: &'static str, label: &str) {
    region(harness, part).get_by_label(label).scroll_to_me();
    harness.run();
    region(harness, part).get_by_label(label).click();
    harness.run();
}

fn is_selected_row(harness: &mut H, part: &'static str, label: &str) -> bool {
    let label = label.to_string();
    region(harness, part)
        .query_by(move |n| {
            n.label().as_deref() == Some(&label) && n.toggled() == Some(Toggled::True)
        })
        .is_some()
}

fn find<'a>(nodes: &'a [OutlineNode], label: &str) -> Option<&'a OutlineNode> {
    nodes.iter().find_map(|n| {
        if n.label == label {
            Some(n)
        } else {
            find(&n.children, label)
        }
    })
}

fn outline_node(harness: &H, label: &str) -> OutlineNode {
    let outline = harness.state().workspace().unwrap().outline();
    find(&outline.menus, label).unwrap().clone()
}

fn at(byte: usize) -> TextSize {
    TextSize::new(byte as u32)
}

#[test]
fn outline_click_selects_and_moves_cursor() {
    let (td, mut harness) = fixture();
    let menu = outline_node(&harness, "&Develop");
    click_row(&mut harness, "Outline", "Develop");

    let app = harness.state();
    assert!(app.active().unwrap().ends_with("develop.nss"));
    let sel = app.selection().unwrap();
    assert_eq!(sel.file, develop(&td));
    assert_eq!(sel.range, menu.range);
    let text = active_text(&harness);
    let start = text
        .find("menu(mode=\"multiple\" title='&Develop'")
        .unwrap();
    assert_eq!(sel.range.start(), at(start));
    // The caret moves to the entry without taking keyboard focus: Del deletes the entry.
    assert_eq!(harness.state().caret_byte(), Some(start));
    assert!(!harness.ctx.egui_wants_keyboard_input());
}

#[test]
fn cursor_selects_outline_entry() {
    let (_td, mut harness) = fixture();
    let develop_menu = outline_node(&harness, "&Develop");
    let git = outline_node(&harness, "git");
    harness.state_mut().select(Selection {
        file: develop_menu.file.clone(),
        range: develop_menu.range,
    });
    harness.run();
    let text = active_text(&harness);
    let g = text.find("title='git'").unwrap() + "title='".len();
    harness.state_mut().set_cursor_byte(g);
    harness.run();

    assert_eq!(harness.state().cursor_byte(), Some(g));
    assert_eq!(harness.state().selection().unwrap().range, git.range);
    // The row is shown (its parent opened) and highlighted.
    assert!(is_selected_row(&mut harness, "Outline", "git"));
    assert!(!is_selected_row(&mut harness, "Outline", "Develop"));
    harness
        .get_by_label("Inspector")
        .get_by_label("menu  \"git\"");
    let title = harness
        .get_by_label("Inspector")
        .get_by_label("title")
        .get_by_label("title value")
        .value();
    assert_eq!(title.as_deref(), Some("git"));
}

#[test]
fn inspector_lists_props_and_flags() {
    let (_td, mut harness) =
        project(&[("shell.nss", b"item(title='x' admin cmd='notepad.exe')\n")]);
    click_row(&mut harness, "Outline", "x");
    let inspector = harness.get_by_label("Inspector");
    inspector.get_by_label("item  \"x\"");
    let value = |row: &str| {
        inspector
            .get_by_label(row)
            .get_by_label(&format!("{row} value"))
            .value()
    };
    assert_eq!(value("title").as_deref(), Some("x"));
    assert_eq!(value("cmd").as_deref(), Some("notepad.exe"));
    assert_eq!(value("admin").as_deref(), Some("admin"));
}

#[test]
fn file_outline_shows_active_file() {
    let (_td, mut harness) = fixture();
    open_develop(&mut harness);
    // Project mode: grouped, and Rules has the modify rules with their count.
    let grouped = |h: &mut H| {
        region(h, "Outline")
            .query_by_label_contains("modify rules (")
            .is_some()
    };
    open_tab(&mut harness, Tab::Rules);
    assert!(grouped(&mut harness));
    open_tab(&mut harness, Tab::Menu);
    assert!(
        region(&mut harness, "Outline")
            .query_by_label("menus")
            .is_some()
    );
    region(&mut harness, "Outline").get_by_label("File").click();
    harness.run();
    let outline = region(&mut harness, "Outline");
    assert!(outline.query_by_label("menus").is_none());
    outline.get_by_label("Open with VS Code");
    outline.get_by_label("Develop");
    // Pin/Unpin lives in shell.nss, not the active file.
    assert!(outline.query_by_label("Pin/Unpin").is_none());
}

#[test]
fn problem_click_jumps() {
    let (td, mut harness) = fixture();
    let shell = td.path().join("shell.nss");
    let ws = harness.state_mut().workspace_mut().unwrap();
    let doc = ws.doc_mut(&shell).unwrap();
    let text = format!("{}\nitem(titel='x')\n", doc.text());
    let now = Instant::now();
    doc.set_text(text.clone(), EditKind::Other, now);
    ws.edited(now);
    std::thread::sleep(Duration::from_millis(200));
    harness.run();

    let row = "unknown property 'titel' (did you mean 'title'?)";
    let label = harness
        .get_by_label("Problems")
        .get_by_label_contains(row)
        .accesskit_node()
        .label()
        .unwrap();
    assert!(label.contains("shell.nss:"), "{label}");
    assert!(label.contains("warning"), "{label}");
    click_row(&mut harness, "Problems", &label);

    let app = harness.state();
    assert_eq!(app.active(), Some(shell.as_path()));
    assert_eq!(app.caret_byte(), Some(text.find("titel='x'").unwrap()));
    assert!(!harness.ctx.egui_wants_keyboard_input());
}

/// A BOM, CRLF line ends and multi-byte characters before the entries.
const NON_ASCII: &[u8] =
    "\u{feff}// äöü 😀\r\nitem(title='x')\r\n// ß 😀\r\nitem(title='y')\r\n".as_bytes();

#[test]
fn outline_click_places_cursor_after_non_ascii() {
    let (_td, mut harness) = project(&[("shell.nss", NON_ASCII)]);
    click_row(&mut harness, "Outline", "x");
    let text = active_text(&harness);
    assert!(!text.starts_with('\u{feff}'));
    let i = text.find("item(title='x')").unwrap();
    assert_eq!(harness.state().caret_byte(), Some(i));
    assert!(is_selected_row(&mut harness, "Outline", "x"));
}

#[test]
fn cursor_after_non_ascii_selects_the_right_entry() {
    let (_td, mut harness) = project(&[("shell.nss", NON_ASCII)]);
    click_row(&mut harness, "Outline", "x");
    let text = active_text(&harness);
    let y = text.find("'y'").unwrap() + 1;
    open_tab(&mut harness, Tab::Text);
    harness.state_mut().set_cursor_byte(y);
    harness.run();
    assert_eq!(harness.state().cursor_byte(), Some(y));
    let start = text.find("item(title='y')").unwrap();
    let end = start + "item(title='y')".len();
    assert_eq!(
        harness.state().selection().unwrap().range,
        TextRange::new(at(start), at(end))
    );
    assert!(is_selected_row(&mut harness, "Outline", "y"));
    assert!(!is_selected_row(&mut harness, "Outline", "x"));
}

#[test]
fn problem_after_non_ascii_jumps_to_the_property() {
    let src = "\u{feff}// äöü 😀\r\nitem(titel='x')\r\n";
    let (_td, mut harness) = project(&[("shell.nss", src.as_bytes())]);
    let label = harness
        .get_by_label("Problems")
        .get_by_label_contains("unknown property 'titel'")
        .accesskit_node()
        .label()
        .unwrap();
    // Line and column count characters, not bytes.
    assert!(label.contains("shell.nss:2:6"), "{label}");
    click_row(&mut harness, "Problems", &label);
    let text = active_text(&harness);
    assert_eq!(
        harness.state().caret_byte(),
        Some(text.find("titel").unwrap())
    );
}

#[test]
fn stale_selection_range_is_clamped() {
    let (td, mut harness) = project(&[("shell.nss", b"item(title='x')\n")]);
    // A range far past the end of the text, e.g. from a diagnostic computed
    // before the text shrank.
    harness.state_mut().select(Selection {
        file: td.path().join("shell.nss"),
        range: TextRange::new(at(500), at(600)),
    });
    harness.run();
    let len = active_text(&harness).len();
    assert_eq!(harness.state().caret_byte(), Some(len));
}

#[test]
fn diagnostic_hover_shows_message() {
    let (_td, mut harness) = project(&[(
        "shell.nss",
        b"item(titel='aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa')\n",
    )]);
    open_in_tree(&mut harness, "shell.nss");
    let tip = "unknown property 'titel' (did you mean 'title'?)";
    assert!(harness.query_by_label(tip).is_none());
    let editor = harness
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .rect();
    // Well inside the property on the first line.
    harness.hover_at(editor.min + egui::vec2(150.0, 8.0));
    harness.run();
    harness.get_by_label(tip);

    // Below the text: nothing to report.
    harness.hover_at(editor.min + egui::vec2(150.0, 200.0));
    harness.run();
    assert!(harness.query_by_label(tip).is_none());
}

fn conflict_on_develop(td: &tempfile::TempDir, harness: &mut H) -> String {
    open_develop(harness);
    type_in_editor(harness, "x");
    let mine = active_text(harness);
    change_on_disk(harness, &develop(td), "a line from the other editor\n");
    mine
}

#[test]
fn conflict_prompt_reload_keep_diff() {
    let (td, mut harness) = fixture();
    let mine = conflict_on_develop(&td, &mut harness);
    harness.get_by_label("Reload");
    harness.get_by_label("Keep mine");
    harness.get_by_label("View diff").click();
    harness.run();
    harness.get_by_label("+a line from the other editor");

    harness.get_by_label("Keep mine").click();
    harness.run();
    assert!(harness.query_by_label("Keep mine").is_none());
    assert!(
        harness
            .query_by_label("+a line from the other editor")
            .is_none()
    );
    assert_eq!(active_text(&harness), mine);
    assert!(harness.state().workspace().unwrap().conflicts().is_empty());
}

#[test]
fn shortcuts_do_nothing_behind_the_conflict_prompt() {
    let (td, mut harness) = fixture();
    let mine = conflict_on_develop(&td, &mut harness);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert_eq!(active_text(&harness), mine);
    harness.get_by_label("Keep mine");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    assert!(!status_text(&harness).contains("Could not save"));
    assert_eq!(
        std::fs::read_to_string(develop(&td)).unwrap(),
        "a line from the other editor\n"
    );
}

#[test]
fn conflict_reload_takes_disk_text_and_is_undoable() {
    let (td, mut harness) = fixture();
    let mine = conflict_on_develop(&td, &mut harness);
    harness.get_by_label("Reload").click();
    harness.run();
    assert!(harness.query_by_label("Keep mine").is_none());
    assert_eq!(active_text(&harness), "a line from the other editor\n");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert_eq!(active_text(&harness), mine);
}

#[test]
fn deleted_conflict_warns_reload_cannot_be_undone() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    let path = develop(&td);
    std::fs::remove_file(&path).unwrap();
    harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .handle_fs_change(FsChange::Removed(path.clone()));
    harness.run();
    harness.get_by_label_contains("can't be undone");
    assert!(harness.query_by_label("View diff").is_none());
    harness.get_by_label("Reload").click();
    harness.run();
    assert!(harness.state().workspace().unwrap().doc(&path).is_none());
    assert!(!has_tab(&harness, "develop.nss ●"));
}

#[test]
fn own_save_raises_no_prompt() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    // The watcher reports our own write.
    let path = develop(&td);
    harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .handle_fs_change(FsChange::Modified(path));
    harness.run();
    assert!(harness.query_by_label("Keep mine").is_none());
    assert!(harness.state().workspace().unwrap().conflicts().is_empty());
}

/// Replaces a document's text as an edit would, then waits out the debounce.
fn edit_and_refresh(harness: &mut H, path: &std::path::Path, text: String) {
    let ws = harness.state_mut().workspace_mut().unwrap();
    let now = Instant::now();
    ws.doc_mut(path)
        .unwrap()
        .set_text(text, EditKind::Other, now);
    ws.edited(now);
    std::thread::sleep(Duration::from_millis(200));
    harness.run();
}

#[test]
fn outline_nodes_stay_open_after_edit_above() {
    let (td, mut harness) = fixture();
    let git = outline_node(&harness, "git");
    let pin = outline_node(&harness, "Pin/Unpin");
    open_tab(&mut harness, Tab::Menu);
    // Selecting `git` opens `&Develop`; then select elsewhere.
    harness.state_mut().select(Selection {
        file: git.file.clone(),
        range: git.range,
    });
    harness.run();
    harness.state_mut().select(Selection {
        file: pin.file.clone(),
        range: pin.range,
    });
    harness.run();
    assert!(
        region(&mut harness, "Outline")
            .query_by_label("git")
            .is_some()
    );

    // Text inserted above `&Develop` shifts every offset below it.
    let path = develop(&td);
    let text = format!("// above\n{}", disk(&td));
    edit_and_refresh(&mut harness, &path, text);
    assert!(
        region(&mut harness, "Outline")
            .query_by_label("git")
            .is_some()
    );
}

#[test]
fn selection_follows_text_changed_under_cursor() {
    let (td, mut harness) = project(&[("shell.nss", b"item(title='x')\nitem(title='y')\n")]);
    click_row(&mut harness, "Outline", "x");
    // The text changes under the focused editor's cursor, which does not move.
    open_tab(&mut harness, Tab::Text);
    harness
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .focus();
    harness.run();
    assert_eq!(harness.state().cursor_byte(), Some(0));
    let grown = "item(title='x' admin)";
    let path = td.path().join("shell.nss");
    edit_and_refresh(&mut harness, &path, format!("{grown}\nitem(title='y')\n"));
    assert_eq!(
        harness.state().selection().unwrap().range,
        TextRange::new(at(0), at(grown.len()))
    );
    assert!(is_selected_row(&mut harness, "Outline", "x"));
}

#[test]
fn no_hover_tooltip_over_blank_space() {
    // The missing `)` is reported at the very end of the text.
    let (_td, mut harness) = project(&[("shell.nss", b"item(title='x'")]);
    open_in_tree(&mut harness, "shell.nss");
    let ws = harness.state().workspace().unwrap();
    let d = ws
        .diagnostics()
        .iter()
        .find(|d| usize::from(d.range.end()) == "item(title='x'".len())
        .expect("a diagnostic at the end of the text")
        .clone();
    let editor = harness
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .rect();
    // Far below the only line: nearest-cursor snapping would land on the end.
    harness.hover_at(editor.min + egui::vec2(150.0, 200.0));
    harness.run();
    assert!(harness.query_by_label(&d.message).is_none());
}

#[test]
fn conflict_diff_follows_new_disk_text() {
    let (td, mut harness) = fixture();
    conflict_on_develop(&td, &mut harness);
    harness.get_by_label("View diff").click();
    harness.run();
    harness.get_by_label("+a line from the other editor");
    change_on_disk(&mut harness, &develop(&td), "a second version\n");
    harness.get_by_label("+a second version");
    assert!(
        harness
            .query_by_label("+a line from the other editor")
            .is_none()
    );
}

#[test]
fn pending_cursor_for_another_file_is_dropped() {
    let (td, mut harness) = fixture();
    open_in_tree(&mut harness, "shell.nss");
    // Requested for shell.nss, but another file becomes active first.
    harness.state_mut().set_cursor_byte(5);
    harness.state_mut().open_file(&develop(&td));
    harness.run();
    harness.state_mut().open_file(&td.path().join("shell.nss"));
    harness.run();
    assert_ne!(harness.state().cursor_byte(), Some(5));
}

#[test]
fn conflict_prompt_focuses_what_loses_nothing() {
    let focused = |h: &H, name: &str| h.get_by_label(name).is_focused();
    let (td, mut harness) = fixture();
    conflict_on_develop(&td, &mut harness);
    assert!(focused(&harness, "View diff"));
    // The path is written one way.
    let path = harness
        .get_by_label_contains("was changed by another program")
        .accesskit_node()
        .value()
        .unwrap();
    assert!(
        !path.contains(if cfg!(windows) { '/' } else { '\\' }),
        "{path}"
    );

    harness.get_by_label("Keep mine").click();
    harness.run();
    let path = develop(&td);
    std::fs::remove_file(&path).unwrap();
    harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .handle_fs_change(FsChange::Removed(path));
    harness.run();
    assert!(focused(&harness, "Keep mine"));
}

/// The diff uses the room of the window, also when it opens in a dialog that was small.
#[test]
fn conflict_diff_is_tall_enough_to_read() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    let lines = "other\n".repeat(60);
    change_on_disk(&mut harness, &develop(&td), &lines);
    harness.set_size(egui::vec2(760.0, 560.0));
    harness.run();
    harness.get_by_label("View diff").click();
    harness.run();
    let window = harness.ctx.content_rect();
    let shown = harness
        .output()
        .shapes
        .iter()
        .filter(|s| match &s.shape {
            egui::Shape::Text(t) => {
                t.galley.text().starts_with(['+', '-'])
                    && s.clip_rect.intersect(window).contains(t.pos)
            }
            _ => false,
        })
        .count();
    assert!(shown >= 12, "{shown}");
}
