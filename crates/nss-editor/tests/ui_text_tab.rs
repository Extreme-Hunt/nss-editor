//! What the Text tab has beside the text: the files with their problems, the problems with what
//! can be done about them, and the form of the entry at the caret under a picture of its menu.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Tab;

const SHELL: &str = "import 'imports/tools.nss'\nimport 'imports/gone.nss'\nitem(title='Copy path' cmd='a')\n// The end.\n";
const TOOLS: &str = "menu(title='Develop')\n{\n    item(title='Notepad' cmd='notepad.exe')\n    item(title='Neovim' titel='x' cmd='nvim.exe')\n}\n$used = 1\n";
const NOTHING: &str = "Put the cursor in an entry to see its form.";

fn start() -> (tempfile::TempDir, H) {
    project(&[
        ("shell.nss", SHELL.as_bytes()),
        ("imports/tools.nss", TOOLS.as_bytes()),
        ("loose.nss", b"item(title='Loose' cmd='b')\n"),
    ])
}

fn small(h: &mut H) {
    h.set_size(vec2(640.0, 400.0));
    h.run();
}

/// Puts the caret in the open text at the start of `needle`, as a click does.
fn caret_at(h: &mut H, needle: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    let at = active_text(h).find(needle).expect(needle);
    h.state_mut().set_cursor_byte(at);
    h.run();
}

fn title(h: &H) -> Option<String> {
    let field = h.query_by_label("title value")?;
    field.accesskit_node().value()
}

fn editor_focused(h: &H) -> bool {
    let editor = h.get_by_role(Role::MultilineTextInput);
    editor.accesskit_node().is_focused()
}

/// The names of the rows of the problems.
fn problems(h: &H) -> Vec<String> {
    let rows = list_rows(h, "List of problems");
    rows.into_iter().map(|(name, _)| name).collect()
}

#[test]
fn the_text_tab_lists_problems_per_file() {
    let (_td, mut h) = start();
    let rows = list_rows(&h, "Project files");
    let rows: Vec<_> = rows.iter().map(|(n, a)| (n.as_str(), a.as_str())).collect();
    let expected = [
        ("shell.nss", "1 problem"),
        ("imports/tools.nss", "1 problem"),
        ("loose.nss", "Shell doesn't read it"),
    ];
    assert_eq!(rows, expected);
    assert_eq!(problems(&h).len(), 2);
    // They follow the text, in which the number was.
    open_in_tree(&mut h, "tools.nss");
    let fixed = TOOLS.replace(" titel='x'", "");
    let file = h.state().active().unwrap().to_path_buf();
    let doc = h.state_mut().workspace_mut().unwrap().doc_mut(&file);
    doc.unwrap().set_text(
        fixed,
        nss_editor::document::EditKind::Other,
        std::time::Instant::now(),
    );
    h.state_mut()
        .workspace_mut()
        .unwrap()
        .edited(std::time::Instant::now());
    settle(&mut h);
    let rows = list_rows(&h, "Project files");
    assert_eq!(rows[1], ("imports/tools.nss ●".into(), String::new()));
}

#[test]
fn a_problem_can_be_put_right_in_the_list() {
    let (td, mut h) = start();
    h.get_by_label("Change to “title”").click();
    h.run();
    settle(&mut h);
    let tools = td.path().join("imports").join("tools.nss");
    let text = |h: &H, file: &std::path::Path| {
        let ws = h.state().workspace().unwrap();
        ws.doc(file).unwrap().text().to_string()
    };
    assert_eq!(text(&h, &tools), TOOLS.replace("titel=", "title="));
    // One step takes it back.
    let doc = h.state_mut().workspace_mut().unwrap().doc_mut(&tools);
    assert!(doc.unwrap().undo());
    assert_eq!(text(&h, &tools), TOOLS);

    h.get_by_label("Create the file").click();
    h.run();
    settle(&mut h);
    let gone = td.path().join("imports").join("gone.nss");
    assert_eq!(text(&h, &gone), "");
    assert!(!problems(&h).iter().any(|p| p.contains("gone.nss")));
    // Written with the others.
    assert!(!gone.exists());
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
    h.run();
    assert!(gone.exists());
}

#[test]
fn the_form_follows_the_caret() {
    let (_td, mut h) = start();
    open_in_tree(&mut h, "tools.nss");
    caret_at(&mut h, "'Notepad'");
    assert_eq!(title(&h).as_deref(), Some("Notepad"));
    assert!(editor_focused(&h));
    // The keys go on in the text.
    h.key_press(Key::ArrowDown);
    h.run();
    assert_eq!(title(&h).as_deref(), Some("Neovim"));
    assert!(editor_focused(&h));

    open_in_tree(&mut h, "shell.nss");
    caret_at(&mut h, "// The end");
    assert_eq!(title(&h), None);
    h.get_by_label(NOTHING);
    // Back in the other file, it is of the caret there.
    open_in_tree(&mut h, "tools.nss");
    assert_eq!(title(&h).as_deref(), Some("Neovim"));
}

#[test]
fn the_small_menu_shows_the_entrys_submenu() {
    let picture = |h: &H| h.query_by_label("Picture of the menu").is_some();
    let (_td, mut h) = start();
    open_in_tree(&mut h, "tools.nss");
    caret_at(&mut h, "'Notepad'");
    let all = h.get_by_label("Picture of the menu");
    let said = all.accesskit_node();
    let said = said.data().description().unwrap_or_default().to_string();
    assert_eq!(said, "Notepad, Neovim");

    // One per build and entry: moving in the entry and more frames make none.
    let made = h.state().pictures_made();
    caret_at(&mut h, "cmd='notepad.exe'");
    h.run_steps(5);
    assert_eq!(h.state().pictures_made(), made);
    caret_at(&mut h, "'Neovim'");
    assert_eq!(h.state().pictures_made(), made + 1);

    // A variable is no entry of the menu, nor is anything Shell doesn't read.
    caret_at(&mut h, "$used");
    assert!(!picture(&h));
    open_in_tree(&mut h, "loose.nss");
    caret_at(&mut h, "'Loose'");
    assert_eq!(title(&h).as_deref(), Some("Loose"));
    assert!(!picture(&h));
}

#[test]
fn a_narrow_text_has_the_files_and_the_form_behind_buttons() {
    let (_td, mut h) = start();
    open_in_tree(&mut h, "tools.nss");
    caret_at(&mut h, "'Notepad'");
    small(&mut h);
    let editor = |h: &H| h.query_by_role(Role::MultilineTextInput).is_some();
    let focused = |h: &H, label: &str| h.get_by_label(label).accesskit_node().is_focused();
    assert!(editor(&h) && title(&h).is_none());

    h.get_by_label("Form of the entry").click();
    h.run();
    assert_eq!(title(&h).as_deref(), Some("Notepad"));
    assert!(!editor(&h));
    h.key_press(Key::Escape);
    h.run();
    assert!(editor(&h) && focused(&h, "Form of the entry"));

    h.get_by_label("Files of the text").click();
    h.run();
    assert!(!editor(&h));
    h.get_by_label("Back to Text").click();
    h.run();
    assert!(focused(&h, "Files of the text"));
    h.get_by_label("Files of the text").click();
    h.run();
    file_row(&h, "loose.nss").click();
    h.run();
    assert!(editor(&h));
    assert!(h.state().active().unwrap().ends_with("loose.nss"));
}

#[test]
fn a_low_text_keeps_the_problems_heading_and_two_rows() {
    for (width, height) in [(640.0, 400.0), (900.0, 400.0), (1280.0, 400.0)] {
        let (_td, mut h) = start();
        open_in_tree(&mut h, "shell.nss");
        h.set_size(vec2(width, height));
        h.run();
        let editor = h.get_by_role(Role::MultilineTextInput).rect();
        let heading = h.get_by_label("Problems (2)").rect();
        let above = h.get_by_label("Tabs").get_by_label("shell.nss").rect();
        assert!(above.bottom() + 40.0 < heading.top(), "{editor} {heading}");
        assert!(heading.height() > 10.0);
        let bar = status_top(&h);
        let list = h.get_by_role_and_label(Role::ListBox, "List of problems");
        let rows: Vec<egui::Rect> = list
            .query_all_by_role(Role::ListBoxOption)
            .map(|n| n.rect())
            .collect();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].top() >= heading.bottom(), "{rows:?} {heading}");
        assert!(rows[1].bottom() <= bar + 1.0, "{rows:?} {bar}");
    }
}

/// What can't be read right is said where the file is used, and leads to the text.
#[test]
fn a_file_with_parse_errors_shows_its_problems_in_every_tab_that_uses_it() {
    let broken = "item(title='One' cmd='a')\nmodify(find='x' vis=)\ntheme { name = }\nsettings { priority = }\n";
    let (_td, mut h) = project(&[
        ("shell.nss", b"import 'imports/develop.nss'\n"),
        ("imports/develop.nss", broken.as_bytes()),
        ("loose.nss", b"item(title=)\n"),
    ]);
    let count = {
        let ws = h.state().workspace().unwrap();
        let of = |d: &&nss_model::diagnostics::Diagnostic| d.file.ends_with("develop.nss");
        ws.diagnostics().iter().filter(of).count()
    };
    assert!(count > 1);
    let link = format!("{count} problems in imports/develop.nss");
    for tab in [
        Tab::Menu,
        Tab::Preview,
        Tab::Rules,
        Tab::Theme,
        Tab::Settings,
    ] {
        open_tab(&mut h, tab);
        // Shell doesn't read the loose one, so nothing here comes from it.
        assert!(h.query_by_label_contains("in loose.nss").is_none());
        let notice = h.get_by_label(&link).rect();
        let first = h.query_all_by_role(Role::ListBoxOption).next();
        let below = match tab {
            Tab::Preview => h.state().preview_rect().unwrap(),
            _ => first.expect("a row").rect(),
        };
        assert!(
            notice.bottom() <= below.top() + 1.0,
            "{tab:?}: {notice} {below}"
        );
        h.get_by_label(&link).click();
        h.run();
        assert_eq!(h.state().tab(), Tab::Text, "{tab:?}");
        assert!(h.state().active().unwrap().ends_with("develop.nss"));
    }
    show_file(&mut h, "imports/develop.nss");
    h.get_by_label(&link);
    show_file(&mut h, "loose.nss");
    h.get_by_label_contains("in loose.nss");
}

fn form_left(h: &H) -> f32 {
    h.get_by_label("title value").rect().left()
}

/// "×" is on the line of the file it closes: where there is no room for both, both go to the next.
#[test]
fn the_button_that_closes_a_file_is_beside_its_name() {
    let names = [
        "terminal",
        "file-manage",
        "develop",
        "modify",
        "theme",
        "goto",
    ];
    let mut files = vec![("shell.nss".to_string(), String::new())];
    files.extend(names.map(|n| (format!("{n}.nss"), "item(title='A' cmd='a')\n".to_string())));
    files[0].1 = names.map(|n| format!("import '{n}.nss'\n")).concat();
    let files: Vec<_> = files.iter().map(|(n, t)| (&n[..], t.as_bytes())).collect();
    let (_td, mut h) = project(&files);
    for name in names {
        open_in_tree(&mut h, &format!("{name}.nss"));
    }
    let mut lines = 0;
    for width in (480..1400).step_by(20) {
        h.set_size(vec2(width as f32, 800.0));
        h.run();
        let Some(tabs) = h.query_by_label("Tabs") else {
            continue;
        };
        let mut tops = Vec::new();
        for name in names {
            let file = tabs.get_by_label(&format!("{name}.nss")).rect();
            let close = tabs.get_by_label(&format!("Close {name}.nss")).rect();
            let gap = close.left() - file.right();
            assert!(
                (file.center().y - close.center().y).abs() < 2.0 && (0.0..12.0).contains(&gap),
                "{name} at {width}: {file:?} {close:?}"
            );
            tops.push(file.top() as i32);
        }
        tops.dedup();
        lines = lines.max(tops.len());
    }
    assert!(lines > 1, "it never took a second line");
}

/// The code and what is beside it, by the edges that a user sees.
fn editor_width(h: &H) -> f32 {
    let files = h.query_by_role_and_label(Role::ListBox, "Project files");
    // A row ends a little before its panel.
    let left = files.map_or(0.0, |_| file_row(h, "shell.nss").rect().right());
    // The form's margin.
    form_left(h) - 16.0 - left
}

#[test]
fn the_text_has_room_beside_the_form() {
    let (_td, mut h) = start();
    open_in_tree(&mut h, "tools.nss");
    caret_at(&mut h, "'Notepad'");
    for width in [900.0, 1000.0, 1135.0, 1136.0, 1200.0, 1280.0] {
        h.set_size(vec2(width, 700.0));
        h.run();
        let editor = editor_width(&h);
        assert!(editor >= 535.0, "{width}: {editor}");
        let list = h.query_by_role_and_label(Role::ListBox, "Project files");
        assert_eq!(list.is_some(), width >= 1136.0, "{width}");
        let button = h.query_by_label("Files of the text").is_some();
        assert_eq!(button, width < 1136.0, "{width}");
        assert!(h.query_by_label("Form of the entry").is_none());
    }
}

#[test]
fn the_files_take_the_place_of_the_text_beside_the_form() {
    let (_td, mut h) = start();
    open_in_tree(&mut h, "tools.nss");
    caret_at(&mut h, "'Notepad'");
    h.set_size(vec2(1000.0, 700.0));
    h.run();
    h.get_by_label("Files of the text").click();
    h.run();
    assert_eq!(title(&h).as_deref(), Some("Notepad"));
    assert!(h.query_by_role(Role::MultilineTextInput).is_none());
    file_row(&h, "loose.nss").click();
    h.run();
    assert!(editor_focused(&h) || h.query_by_role(Role::MultilineTextInput).is_some());
    assert!(h.state().active().unwrap().ends_with("loose.nss"));
}

/// Crossing the width at which the files go behind their button moves nothing else.
#[test]
fn nothing_jumps_when_the_files_go_behind_their_button() {
    let long = "item(title='x' cmd='y')\n".repeat(200);
    let (_td, mut h) = project(&[("shell.nss", long.as_bytes()), ("tools.nss", b"")]);
    open_in_tree(&mut h, "shell.nss");
    h.set_size(vec2(1137.0, 700.0));
    h.run();
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.state_mut().set_cursor_byte(long.len() / 2);
    h.run();
    let seen = |h: &H| {
        let text = h.get_by_role(Role::MultilineTextInput).rect();
        let right = h.ctx.content_rect().right();
        (text.top(), right - form_left(h), problems_top(h))
    };
    let before = seen(&h);
    let at = h.state().caret_byte();
    for width in [1135.0, 1137.0] {
        h.set_size(vec2(width, 700.0));
        h.run();
        let now = seen(&h);
        assert!((now.0 - before.0).abs() < 1.0, "text: {before:?} {now:?}");
        assert!((now.1 - before.1).abs() < 1.0, "form: {before:?} {now:?}");
        assert!((now.2 - before.2).abs() < 1.0, "list: {before:?} {now:?}");
        assert!(editor_focused(&h));
        assert_eq!(h.state().caret_byte(), at);
    }
}

fn problems_top(h: &H) -> f32 {
    h.get_by_label_contains("Problems (").rect().top()
}

/// Going to something that is in sight at the start of its line shows the start.
#[test]
fn the_text_only_scrolls_sideways_when_it_has_to() {
    let far = format!("item(title='{}' cmd='far')\n", "x".repeat(300));
    let text = format!(
        "{far}item(title='near' cmd='b')\n    item(title='c' cmd='{}near')\n",
        "y".repeat(20)
    );
    let (_td, mut h) = project(&[("shell.nss", text.as_bytes())]);
    open_in_tree(&mut h, "shell.nss");
    h.set_size(vec2(900.0, 700.0));
    h.run();
    let left = |h: &H| h.get_by_role(Role::MultilineTextInput).rect().left();
    let start = left(&h);
    let go = |h: &mut H, needle: &str| {
        let at = text.find(needle).unwrap();
        h.state_mut().set_cursor_byte(at);
        h.run();
    };
    for needle in ["near'", "c' cmd", "near')\n"] {
        go(&mut h, needle);
        assert!((left(&h) - start).abs() < 0.5, "{needle}: {}", left(&h));
    }
    go(&mut h, "far'");
    assert!(left(&h) < start - 100.0, "it is brought into view");
    go(&mut h, "near'");
    assert!((left(&h) - start).abs() < 0.5, "{}", left(&h));
    // With the keys, too.
    go(&mut h, "far'");
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    for _ in 0..2 {
        h.key_press(Key::ArrowDown);
        h.run();
    }
    assert!((left(&h) - start).abs() < 0.5, "{}", left(&h));
}

/// The entry at the caret is looked up in the text the caret is in, not in the one before it.
#[test]
fn the_form_follows_a_quick_change_of_file() {
    let before = format!("// {}\nitem(title='Old' cmd='a')\n", "x".repeat(60));
    let after = format!("item(title='Later' cmd='{}')\n", "y".repeat(60));
    let (td, mut h) = project(&[
        ("shell.nss", b"import 'tools.nss'\n"),
        ("tools.nss", before.as_bytes()),
    ]);
    open_in_tree(&mut h, "tools.nss");
    caret_at(&mut h, "xxx");
    assert_eq!(title(&h), None);
    open_in_tree(&mut h, "shell.nss");
    hold_refresh(&mut h);
    let now = std::time::Instant::now();
    let kind = nss_editor::document::EditKind::Other;
    let ws = h.state_mut().workspace_mut().unwrap();
    let tools = ws.doc_mut(&td.path().join("tools.nss")).unwrap();
    tools.set_text(after, kind, now);
    ws.edited(now);
    h.step();
    h.get_by_label("Tabs").get_by_label("tools.nss ●").click();
    h.run_steps(3);
    let ws = h.state_mut().workspace_mut().unwrap();
    ws.set_refresh_delay(std::time::Duration::ZERO);
    settle(&mut h);
    assert_eq!(title(&h).as_deref(), Some("Later"));
}

#[test]
fn a_missing_import_is_named_by_its_place_in_the_project() {
    let (td, h) = start();
    let row = problems(&h).into_iter().find(|p| p.contains("gone.nss"));
    let row = row.expect("a problem");
    assert!(
        row.contains("import target 'imports/gone.nss' does not exist"),
        "{row}"
    );
    let mut h = h;
    let row = h.get_by_label(&row).rect().center();
    h.hover_at(row);
    h.run_steps(3);
    let whole = td.path().join("imports").join("gone.nss");
    let whole = whole.display().to_string();
    assert!(h.query_by_label_contains(&whole).is_some(), "{whole}");
}

const NOT_THERE: &str = "The entry isn't in this menu now.";

/// The text changed, as it does in another program.
fn change(h: &mut H, text: &str) {
    let file = h.state().active().unwrap().to_path_buf();
    let now = std::time::Instant::now();
    let kind = nss_editor::document::EditKind::Other;
    let ws = h.state_mut().workspace_mut().unwrap();
    ws.doc_mut(&file).unwrap().set_text(text.into(), kind, now);
    ws.edited(now);
    settle(h);
}

/// Only its place is kept while something is typed: it is of the menu as it is.
#[test]
fn a_picture_that_is_kept_in_place_shows_the_menu_as_it_is() {
    let text = "item(title='Pic' cmd='a')\nitem(title='Other' cmd='b')\n";
    let (_td, mut h) = project(&[("shell.nss", text.as_bytes())]);
    open_in_tree(&mut h, "shell.nss");
    caret_at(&mut h, "'Pic'");
    settle(&mut h);
    let picture = |h: &H| {
        let node = h.query_by_label("Picture of the menu")?;
        Some((node.rect(), node.accesskit_node().description().unwrap()))
    };
    let field_top = |h: &H| h.get_by_label("title value").rect().top();
    h.get_by_label("title value").focus();
    h.run();
    let ((place, says), top) = (picture(&h).unwrap(), field_top(&h));
    assert!(says.contains("Other"), "{says}");
    change(&mut h, &text.replace("Other", "New"));
    let (now, says) = picture(&h).unwrap();
    assert!(says.contains("New") && !says.contains("Other"), "{says}");
    assert_eq!((now, field_top(&h)), (place, top));
    // Out of the menu, and in it again.
    change(&mut h, &text.replace(" cmd='a'", " cmd='a' vis=false"));
    assert_eq!(picture(&h), None);
    assert!(place.contains_rect(h.get_by_label(NOT_THERE).rect()));
    assert_eq!(field_top(&h), top);
    change(&mut h, text);
    assert_eq!(picture(&h).unwrap().0, place);
    assert!(h.query_by_label(NOT_THERE).is_none());
    assert_eq!(field_top(&h), top);
}

/// The picture comes and goes with the entry, but not above a field that is being typed in.
#[test]
fn the_picture_does_not_move_the_field_that_is_typed_in() {
    let hidden = "item(title='Pic' vis=false cmd='a')\nitem(title='Other' cmd='b')\n";
    let shown = hidden.replace(" vis=false", "");
    let picture = |h: &H| h.query_by_label("Picture of the menu").is_some();
    let field_top = |h: &H| h.get_by_label("title value").rect().top();
    for (before, after) in [(hidden, shown.as_str()), (shown.as_str(), hidden)] {
        let (_td, mut h) = project(&[("shell.nss", before.as_bytes())]);
        open_in_tree(&mut h, "shell.nss");
        caret_at(&mut h, "'Pic'");
        settle(&mut h);
        let had = picture(&h);
        assert_eq!(had, before == shown);
        h.get_by_label("title value").focus();
        h.run();
        let top = field_top(&h);
        change(&mut h, after);
        // Where there was one its place stays, and says that there is none.
        let says = h.query_by_label(NOT_THERE).is_some();
        assert_eq!((says, field_top(&h)), (had, top));
        assert!(!picture(&h));
        h.get_by_role(Role::MultilineTextInput).focus();
        h.run();
        assert_eq!(picture(&h), !had);
    }
}
