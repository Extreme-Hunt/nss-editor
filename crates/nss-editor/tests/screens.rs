//! Pictures of the real window, drawn without showing it, to look at after a change:
//! `cargo test -p nss-editor --test screens -- --ignored` writes them to `target/screens/`.

mod common;

use common::raster::shot;
use common::*;
use eframe::egui::vec2;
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
