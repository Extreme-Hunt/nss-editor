//! Pictures of the real window, drawn without showing it, to look at after a change:
//! `cargo test -p nss-editor --test screens -- --ignored` writes them to `target/screens/`.

mod common;

use common::raster::shot;
use common::*;
use eframe::egui::{Key, Modifiers, vec2};
use egui_kittest::kittest::Queryable;
use nss_editor::config::Look;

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
    ("unused.nss", b"item(title='Not imported' cmd='a.exe')\n"),
];

/// The project in the given look at 1280x800, the size the window opens in. Its folder is in
/// `target`, not in the user's temp folder: the window shows the path, which has a name in it.
fn open(look: Look) -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let root = td.path().join("My menu");
    for (rel, text) in FILES {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let mut h = harness(&root);
    h.set_size(vec2(1280.0, 800.0));
    h.state_mut().set_look(look);
    h.run();
    (td, h)
}

const LOOKS: [(Look, &str); 2] = [(Look::Light, "light"), (Look::Dark, "dark")];

#[test]
#[ignore = "writes pictures to look at"]
fn main_window() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open(look);
        shot(&mut h, &format!("main-{name}"));
        h.get_by_label("Preview").get_by_label("Copy path").click();
        h.run();
        shot(&mut h, &format!("main-selected-{name}"));
        open_in_tree(&mut h, "tools.nss");
        shot(&mut h, &format!("main-text-{name}"));
        h.get_by_label("View").click();
        h.run();
        shot(&mut h, &format!("main-view-menu-{name}"));
    }
}

/// The rest of the bar above the preview, which gets the least height of all.
#[test]
#[ignore = "writes pictures to look at"]
fn edit_scenario() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open(look);
        h.get_by_label("Edit scenario").click();
        h.run();
        shot(&mut h, &format!("scenario-{name}"));
    }
}

#[test]
#[ignore = "writes pictures to look at"]
fn narrow_window() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open(look);
        // What 200 % zoom leaves of 1280x800.
        h.set_size(vec2(640.0, 400.0));
        h.run();
        h.get_by_label("Preview").get_by_label("New").click();
        h.run();
        shot(&mut h, &format!("narrow-{name}"));
    }
}

#[test]
#[ignore = "writes pictures to look at"]
fn a_dialog() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open(look);
        open_in_tree(&mut h, "tools.nss");
        type_in_editor(&mut h, "x");
        request_close(&mut h);
        h.run();
        shot(&mut h, &format!("dialog-{name}"));
    }
}

/// Boxes to tick, and a row's menu with the ring around the entry that has the keyboard focus.
#[test]
#[ignore = "writes pictures to look at"]
fn menus() {
    for (look, name) in LOOKS {
        let (_td, mut h) = open(look);
        h.get_by_label("View").click();
        h.run();
        h.get_by_label("Look").click();
        h.run();
        shot(&mut h, &format!("menu-{name}"));
        let (_td, mut h) = open(look);
        h.get_by_label("Outline").get_by_label("Copy path").focus();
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
        let row = |h: &H, label: &str| h.get_by_label("Preview").get_by_label(label).rect();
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
