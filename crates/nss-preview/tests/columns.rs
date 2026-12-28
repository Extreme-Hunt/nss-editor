//! What each column lists: the simulated menu, with what is hidden from it at its place.

use nss_eval::{DriveKind, FakeSystem, Rgba, Scenario, Target, builtin_scenarios};
use nss_model::edit::{TextEdit, apply_edits, map_range};
use nss_model::project::Project;
use nss_model::{Entry, walk_entries};
use nss_preview::columns::{Columns, Row, RowKey};
use nss_preview::{
    MenuNode, MenuTree, NodeKind, NodePath, PreviewEnv, SourceRef, build_menu_with_budget,
};
use rowan::TextRange;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

struct Menu {
    _td: Option<tempfile::TempDir>,
    project: Project,
    tree: MenuTree,
}

fn build(project: &Project, sc: &Scenario) -> MenuTree {
    let system = FakeSystem::new().with_folder("bin", r"C:\Windows\System32");
    let grey = Rgba {
        r: 100,
        g: 100,
        b: 100,
        a: 255,
    };
    let env = PreviewEnv {
        scenario: sc,
        system: &system,
        theme_dark: false,
        image_colors: [grey; 3],
    };
    build_menu_with_budget(project, &env, None)
}

fn scenario(name: &str) -> Scenario {
    let mut all = builtin_scenarios().into_iter();
    all.find(|s| s.name == name).unwrap()
}

fn a_drive() -> Scenario {
    Scenario {
        target: Target::Drive(DriveKind::Fixed),
        paths: vec![r"D:\".into()],
        ..scenario("File")
    }
}

/// The menu for a right-clicked drive, whose Windows entries are `Open — Format... Eject —
/// Properties`; the config's go after the first line.
fn drive(shell: &str) -> Menu {
    menu_in(&a_drive(), shell, &[])
}

/// The Windows 11 taskbar, which has no entries of Windows' own.
fn taskbar(shell: &str) -> Menu {
    menu("Taskbar", shell, &[])
}

fn menu(situation: &str, shell: &str, files: &[(&str, &str)]) -> Menu {
    menu_in(&scenario(situation), shell, files)
}

fn menu_in(sc: &Scenario, shell: &str, files: &[(&str, &str)]) -> Menu {
    let td = tempfile::tempdir().unwrap();
    for (name, text) in files.iter().chain(&[("shell.nss", shell)]) {
        std::fs::write(td.path().join(name), text).unwrap();
    }
    let project = Project::open(td.path()).unwrap();
    let tree = build(&project, sc);
    Menu {
        _td: Some(td),
        project,
        tree,
    }
}

fn rows(project: &Project, tree: &MenuTree, path: &[RowKey]) -> Option<Vec<Row>> {
    Columns::of(project, tree).rows(path)
}

fn path_to(project: &Project, tree: &MenuTree, source: &SourceRef) -> Option<Vec<RowKey>> {
    Columns::of(project, tree).path_to(source)
}

impl Menu {
    fn rows(&self, path: &[RowKey]) -> Vec<Row> {
        rows(&self.project, &self.tree, path).expect("the menu is there")
    }

    /// The path of the menu these titles lead to.
    fn path(&self, titles: &[&str]) -> Vec<RowKey> {
        let mut path = Vec::new();
        for title in titles {
            let row = named(&self.rows(&path), title);
            path.push(row.key.unwrap());
        }
        path
    }

    /// The column of the menu these titles lead to, as [`shown`] writes it.
    fn column(&self, titles: &[&str]) -> Vec<String> {
        shown(&self.rows(&self.path(titles)))
    }

    fn row(&self, titles: &[&str]) -> Row {
        let (last, menus) = titles.split_last().unwrap();
        named(&self.rows(&self.path(menus)), last)
    }

    /// The place of the entry that starts with `text`.
    fn source(&self, text: &str) -> SourceRef {
        let mut found = None;
        walk_entries(&self.project, &mut |file, entry, _| {
            let node = entry.syntax();
            if found.is_none() && node.text().to_string().starts_with(text) {
                found = Some(SourceRef {
                    file: file.to_path_buf(),
                    range: node.text_range(),
                });
            }
        });
        found.unwrap_or_else(|| panic!("no entry {text:?}"))
    }
}

fn named(rows: &[Row], title: &str) -> Row {
    let row = rows.iter().find(|r| r.title == title);
    row.unwrap_or_else(|| panic!("no {title:?} in {:?}", shown(rows)))
        .clone()
}

/// A line per row: `—` for a separator, `X >` for a submenu, `(X)` for a hidden one.
fn shown(rows: &[Row]) -> Vec<String> {
    let line = |r: &Row| {
        let text = match r.kind {
            NodeKind::Item => r.title.clone(),
            NodeKind::Menu => format!("{} >", r.title),
            NodeKind::Separator => "—".into(),
        };
        assert_eq!(r.node.is_some(), r.hidden.is_none(), "{r:?}");
        match r.hidden {
            Some(_) => format!("({text})"),
            None => text,
        }
    };
    rows.iter().map(line).collect()
}

fn node<'t>(tree: &'t MenuTree, path: &NodePath) -> &'t MenuNode {
    let (first, rest) = path.0.split_first().unwrap();
    rest.iter().fold(&tree.root[*first], |n, &i| &n.children[i])
}

#[test]
fn rows_follow_the_menu_order_with_windows_entries() {
    let m = drive(
        "item(title='&Last' pos=bottom)\nitem(title='First' pos=top sep=after)\nitem(title='Auto')",
    );
    let rows = m.rows(&[]);
    assert_eq!(
        shown(&rows),
        [
            "First",
            "—",
            "Open",
            "—",
            "Auto",
            "Format...",
            "Eject",
            "—",
            "Properties",
            "Last"
        ]
    );
    for (i, r) in rows.iter().enumerate() {
        assert_eq!(r.node, Some(NodePath(vec![i])));
    }
    // Only the line Shell draws for `sep=` has no key.
    let keyless: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].key.is_none()).collect();
    assert_eq!(keyless, [1]);
    assert!(matches!(rows[2].key, Some(RowKey::Windows { .. })));
    assert!(matches!(rows[4].key, Some(RowKey::Own { .. })));
}

#[test]
fn a_hidden_entry_keeps_its_place() {
    let m = taskbar(
        "item(title='z' type='file')\nitem(title='a' type='*' pos=bottom)\n\
         item(title='x' type='file')\nitem(title='y' type='*' where=false)\nitem(title='b' type='*')",
    );
    assert_eq!(m.column(&[]), ["(z)", "b", "a", "(x)", "(y)"]);
    let why = m.row(&["y"]).hidden.unwrap();
    assert_eq!(why, "Only when: false is false");

    // First also means before Windows' entries.
    let m = drive("item(title='x' type='file')");
    assert_eq!(m.column(&[])[..2], ["(x)", "Open"]);
}

#[test]
fn a_hidden_menu_opens_with_all_its_entries() {
    let m = taskbar(
        "menu(title='M' type='file')\n{\n\titem(title='a')\n\tseparator\n\tmenu(title='N')\n\t{\n\
         \t\titem(title='b')\n\t}\n\tmodify(find='x' title='y')\n\t$v = 1\n}",
    );
    assert_eq!(m.column(&[]), ["(M >)"]);
    assert_eq!(m.column(&["M"]), ["(a)", "(—)", "(N >)"]);
    assert_eq!(m.column(&["M", "N"]), ["(b)"]);
    // The menu that was left out is the reason, not the one it is directly in.
    let why = m.row(&["M", "N", "b"]).hidden.unwrap();
    assert_eq!(why, "the submenu 'M' only shows on files");

    // One without a shown entry is left out too, and so is a whole switched-off config.
    let m = taskbar("menu(title='E' type='*') { separator item(title='a' where=false) }");
    assert_eq!(m.column(&["E"]), ["(—)", "(a)"]);
    assert_eq!(m.row(&["E"]).hidden.unwrap(), "empty menu");
    let m = taskbar("settings.new.enabled=false\nmenu(title='M' type='*') { item(title='a') }");
    assert_eq!(m.column(&["M"]), ["(a)"]);

    // Windows' own as well.
    for (rule, does) in [
        ("remove(find='sort by')", "removes"),
        ("modify(find='sort by' vis=hidden)", "hides"),
    ] {
        let m = menu("Folder background", rule, &[]);
        let inside = m.rows(&m.path(&["Sort by"]));
        assert!(inside.len() > 2, "{:?}", shown(&inside));
        for r in inside {
            let why = format!("the submenu 'Sort by' isn't shown: a rule {does} it (shell.nss:1)");
            assert_eq!(r.hidden, Some(why));
        }
    }
}

#[test]
fn an_entry_moved_by_menu_is_listed_where_it_lands() {
    let m = taskbar(
        "item(title='a' type='*' menu='M/N')\nitem(title='off' type='*' menu='M/N' where=false)\n\
         menu(title='M' type='*') { menu(title='N') { item(title='b') } }\n\
         item(title='lost' type='*' menu='Nowhere')",
    );
    assert_eq!(m.column(&[]), ["M >", "(lost)"]);
    // At their place in the text among N's, which are b and then what was sent there.
    assert_eq!(m.column(&["M", "N"]), ["b", "a", "(off)"]);
    let why = m.row(&["lost"]).hidden.unwrap();
    assert_eq!(
        why,
        "its Parent menu names 'Nowhere', which isn't in this menu"
    );

    // For Windows' entries the rule is named, as when one hides them.
    let m = drive("modify(find='eject' menu='Nowhere')");
    let why = m.row(&["Eject"]).hidden.unwrap();
    assert_eq!(
        why,
        "moved by a rule (shell.nss:1) to 'nowhere', which isn't in this menu"
    );

    // A rule moves Windows' entries, into and out of a submenu.
    let m = drive(
        "menu(title='M') { item(title='a') }\nmodify(find='format' menu='M')\n\
         modify(find='eject' menu='M' pos=top)",
    );
    assert_eq!(m.column(&[]), ["Open", "—", "M >", "—", "Properties"]);
    assert_eq!(m.column(&["M"]), ["Eject", "a", "Format..."]);
    let out = "modify(find='bluetooth device' in='send to' menu='/' pos=top)";
    let m = menu("File", out, &[]);
    assert!(m.column(&[]).contains(&"Bluetooth device".into()));
    assert!(!m.column(&["Send to"]).contains(&"Bluetooth device".into()));
}

#[test]
fn a_hidden_menu_can_be_sent_elsewhere() {
    let m = taskbar(
        "menu(title='M' type='*') { item(title='a') }\n\
         menu(title='N' type='file' menu='M') { item(title='b') }",
    );
    assert_eq!(m.column(&[]), ["M >"]);
    assert_eq!(m.column(&["M", "N"]), ["(b)"]);
    let path = path_to(&m.project, &m.tree, &m.source("item(title='b'")).unwrap();
    assert_eq!(path[..2], m.path(&["M", "N"]));
}

#[test]
fn working_out_where_a_hidden_entry_goes_changes_no_variable() {
    let titles = |menu: &str| {
        let m = taskbar(&format!(
            "$v = 'before'\nitem(title='x' type='file' menu={menu})\n\
             item(title=v type='*')\nitem(title=random(1, 1000000) type='*')"
        ));
        m.column(&[])
    };
    let plain = titles("'M'");
    assert_eq!(plain[..2], ["(x)", "before"]);
    for menu in [
        "($v = 'after')",
        "random(1, 9)",
        "foreach(v, ['p', 'q'], 'M')",
    ] {
        assert_eq!(titles(menu), plain, "{menu}");
    }
    // It is still worked out, with the variables of its place.
    let m = taskbar(
        "$v = 'M'\nitem(title='x' type='file' menu=v)\n\
         menu(title='M' type='*') { $v = 'N' item(title='a') }\nmenu(title='N' type='*') { item(title='b') }",
    );
    assert_eq!(m.column(&["M"]), ["(x)", "a"]);
}

#[test]
fn an_expanded_menu_is_listed_as_a_submenu() {
    let m = taskbar(
        "item(title='x' type='*')\n\
         menu(title='E' type='*' expanded=true) { item(title='a') item(title='top' pos=top sep=after) }\n\
         item(title='second' type='*' pos=3)",
    );
    // Shell shows top — x a, with `second` at row 3, inside the expanded menu.
    let rows = m.rows(&[]);
    assert_eq!(shown(&rows), ["x", "E >", "second"]);
    assert_eq!(m.column(&["E"]), ["top", "a"]);
    for r in rows.iter().chain(&m.rows(&m.path(&["E"]))) {
        assert_eq!(node(&m.tree, r.node.as_ref().unwrap()).title, r.title);
    }
}

#[test]
fn a_drawn_line_is_only_in_the_column_of_its_entry() {
    // The menu is: x — mid a y.
    let m = taskbar(
        "item(title='x' type='*')\n\
         menu(title='E' type='*' expanded=true) { item(title='a') item(title='mid' pos=1 sep=before) }\n\
         item(title='y' type='*')",
    );
    assert_eq!(m.column(&[]), ["x", "E >", "y"]);
    // One line for both `sep=`s stays for the entry that is here.
    let m = taskbar(
        "item(title='x' type='*' sep=after)\n\
         menu(title='E' type='*' expanded=true) { item(title='a') item(title='mid' pos=1 sep=before) }\n\
         item(title='y' type='*')",
    );
    assert_eq!(m.column(&[]), ["x", "—", "E >", "y"]);
    let m = taskbar(
        "menu(title='E' type='*' expanded=true) { item(title='a') item(title='mid' pos=0 sep=after) }\n\
         item(title='x' type='*' pos=1 sep=before)\nitem(title='w' type='*' pos=0)",
    );
    assert_eq!(m.column(&[]), ["w", "—", "x", "E >"]);
}

#[test]
fn a_windows_entry_hidden_by_a_rule_stays_listed() {
    let m = drive("modify(find='eject' vis=hidden)\nmodify(find='format' pos=bottom)");
    // Eject stays where Windows has it, though the entry before it moved down.
    let column = ["Open", "—", "(Eject)", "Properties", "Format..."];
    assert_eq!(m.column(&[]), column);
    let m = drive("remove(find='open')");
    assert_eq!(m.column(&[])[..2], ["(Open)", "Format..."]);
    let open = m.row(&["Open"]);
    assert_eq!(
        open.hidden.as_deref(),
        Some("removed by a rule (shell.nss:1)")
    );
    let Some(RowKey::Windows { origin, .. }) = &open.key else {
        panic!("{open:?}")
    };
    let hidden = m.tree.hidden.iter().find(|h| h.title == "Open").unwrap();
    assert_eq!(hidden.origin.as_ref(), Some(origin));
    // A renamed one keeps its key, and its Windows title once it is hidden.
    let m = drive("modify(find='eject' title='Out')");
    assert_eq!(m.row(&["Out"]).title, "Out");
    let m = drive("modify(find='eject' title='Out')\nmodify(find='eject' vis=remove)");
    assert_eq!(m.row(&["Eject"]).key, drive("").row(&["Eject"]).key);
}

#[test]
fn a_setting_hides_windows_entries_too() {
    let m = drive(
        "settings.modify.remove.duplicate=1\nitem(title='Eject')\nmodify(find='format' title='x')",
    );
    let why = Some("removed by settings.modify.remove.duplicate");
    let rows = m.rows(&[]);
    let (own, windows): (Vec<&Row>, Vec<&Row>) = rows
        .iter()
        .filter(|r| r.title == "Eject")
        .partition(|r| matches!(r.key, Some(RowKey::Own { .. })));
    assert_eq!(own[0].hidden, None);
    assert_eq!(windows[0].hidden.as_deref(), why);
}

#[test]
fn a_dropped_separator_stays_listed() {
    let m = taskbar(
        "separator(type='*')\nitem(title='a' type='*')\nseparator(type='*')\nseparator(type='*')\n\
         item(title='b' type='*')\nseparator(type='*')",
    );
    let rows = m.rows(&[]);
    assert_eq!(shown(&rows), ["(—)", "a", "—", "(—)", "b", "(—)"]);
    let why = |i: usize| rows[i].hidden.as_deref().unwrap();
    assert_eq!(why(0), "nothing shows above this line");
    assert_eq!(why(3), "there already is a line above it");
    assert_eq!(why(5), "nothing shows below this line");
    assert!(rows.iter().all(|r| r.key.is_some()));
}

#[test]
fn a_file_imported_twice_has_two_keys() {
    let shell = "menu(title='M' type='file') { import 'x.nss' }\nmenu(title='N' type='*') { import 'x.nss' }";
    let m = menu("Taskbar", shell, &[("x.nss", "item(title='a')")]);
    let (hidden, shown) = (m.row(&["M", "a"]), m.row(&["N", "a"]));
    let nth = |r: &Row| match &r.key {
        Some(RowKey::Own { nth, .. }) => *nth,
        _ => panic!("{r:?}"),
    };
    assert_eq!((nth(&hidden), nth(&shown)), (0, 1));
    assert!(hidden.hidden.is_some() && shown.hidden.is_none());
    // Its place in the text means the one that shows.
    let source = m.source("item(");
    let path = path_to(&m.project, &m.tree, &source).unwrap();
    assert_eq!(path.last(), shown.key.as_ref());
}

#[test]
fn same_titles_have_different_keys() {
    let m = drive("item(title='a')\nitem(title='a')\nitem(title='Open')\nseparator\nseparator");
    let rows = m.rows(&[]);
    let keys: HashSet<&RowKey> = rows.iter().filter_map(|r| r.key.as_ref()).collect();
    assert_eq!(keys.len(), rows.len(), "{rows:?}");
}

#[test]
fn keys_survive_an_edit_above_them() {
    let shell = "item(title='a' type='*')\nmenu(title='M' type='*') { item(title='b') }";
    let mut m = taskbar(shell);
    let path = m.path(&["M"]);
    let edits = [TextEdit {
        range: TextRange::empty(0.into()),
        insert: "item(title='new' type='*')\n".into(),
    }];
    let file = m.source("item(").file;
    assert!(
        m.project
            .set_text(&file, apply_edits(shell, &edits).unwrap())
    );
    m.tree = build(&m.project, &scenario("Taskbar"));
    let moved: Vec<RowKey> = path
        .iter()
        .map(|key| match key {
            RowKey::Own { source, nth } => RowKey::Own {
                source: SourceRef {
                    file: source.file.clone(),
                    range: map_range(source.range, &edits).unwrap(),
                },
                nth: *nth,
            },
            windows => windows.clone(),
        })
        .collect();
    assert_eq!(shown(&m.rows(&moved)), ["b"]);
    assert_eq!(rows(&m.project, &m.tree, &path), None, "the old place");
}

#[test]
fn a_path_leads_through_menus_that_are_there() {
    let m = taskbar(
        "item(title='a' type='*')\nmenu(title='M' type='*') { menu(title='N') { item(title='b') } }",
    );
    let n = m.path(&["M", "N"]);
    assert_eq!(
        rows(&m.project, &m.tree, &n[1..]),
        None,
        "N isn't at the top"
    );
    let a = m.row(&["a"]).key.unwrap();
    assert_eq!(rows(&m.project, &m.tree, &[a]), None, "not a menu");
}

#[test]
fn path_to_goes_through_hidden_menus() {
    let m = taskbar(
        "menu(title='M' type='file') { menu(title='N') { item(title='b') } }\nmodify(find='x' title='y')",
    );
    let path = path_to(&m.project, &m.tree, &m.source("item(")).unwrap();
    let mut want = m.path(&["M", "N"]);
    want.push(m.row(&["M", "N", "b"]).key.unwrap());
    assert_eq!(path, want);
    let rule = m.source("modify(");
    assert_eq!(path_to(&m.project, &m.tree, &rule), None, "not a row");
}

#[test]
fn only_what_decides_at_a_right_click_is_a_condition() {
    let conditional = |props: &str| {
        let m = taskbar(&format!("item(title='a' {props})"));
        m.rows(&[])[0].conditional
    };
    for props in [
        "where=true",
        "where=sel.count>1",
        "find='.txt'",
        // Not for one thing that is selected.
        "mode=mode.none",
        "mode='multi_unique'",
        "mode=mode.multi_single",
        "mode='none|multi_single'",
        "mode=if(1, 'single')",
        "vis=if(1, 'hidden')",
        "vis=key.shift()",
    ] {
        assert!(conditional(props), "{props}");
    }
    for props in [
        "",
        "type='*'",
        "type='file'",
        "vis=hidden",
        "vis=vis.disable",
        "vis='label'",
        "vis=0",
        "vis=false",
        "mode=single",
        "mode='single'",
        "mode='multiple'",
        "mode=mode.multiple",
        "mode='single|none'",
        "where=",
    ] {
        assert!(!conditional(props), "{props}");
    }
    // A submenu's condition is its own, and a mode it doesn't share is none.
    let m = taskbar(
        "menu(title='M' type='*' mode='multiple' where=true) { item(title='a') \
         item(title='b' mode='multiple') item(title='c' mode='single') }",
    );
    let inside = m.rows(&m.path(&["M"]));
    let marks: Vec<bool> = inside.iter().map(|r| r.conditional).collect();
    assert_eq!(marks, [false, false, false]);
    assert!(m.rows(&[])[0].conditional);
    assert!(drive("").rows(&[]).iter().all(|r| !r.conditional));
}

#[test]
fn a_row_is_named_by_title_command_or_kind() {
    let titles = |shell: &str| -> Vec<String> {
        let rows = taskbar(shell).rows(&[]);
        rows.into_iter().map(|r| r.title).collect()
    };
    assert_eq!(
        titles(
            "item(title='&Tom && Jerry' type='*')\nitem(title=\"&Key\\tCtrl+K\" type='file')\n\
             item(title=1+1 type='*')\nitem(title=1+1 type='file')\n\
             item(image=\\uE1F4 cmd='a.exe && b' type='*')\nitem(cmd-line=sel.path where=false type='*')\n\
             item(title=if(0, 'y') image=\\uE1F4 cmd='d.exe' type='*')\n\
             menu(title=if(0, 'y') image=\\uE1F4 type='*') { item(title='i') }\n\
             item(type='file') { cmd='c.exe' }\nitem(type='file')\nmenu(type='file') {}\nseparator(type='file')"
        ),
        [
            "Tom & Jerry",
            "Key",
            "2",
            "1+1",
            "a.exe && b",
            "sel.path",
            "d.exe",
            "menu",
            "c.exe",
            "item",
            "menu",
            "separator"
        ]
    );
}

fn user_project() -> Project {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user");
    Project::open(&dir).unwrap()
}

/// Every row there is, by key, from every column, with the path to it.
fn all_rows(m: &Menu, path: &[RowKey], out: &mut HashMap<RowKey, (Vec<RowKey>, Row)>) {
    for r in m.rows(path) {
        let Some(key) = r.key.clone() else { continue };
        let to = [path, std::slice::from_ref(&key)].concat();
        if r.kind == NodeKind::Menu {
            all_rows(m, &to, out);
        }
        let twice = out.insert(key, (to, r));
        assert!(twice.is_none(), "listed twice: {twice:?}");
    }
}

#[test]
fn every_entry_of_the_user_fixture_is_in_a_column() {
    fn count(nodes: &[MenuNode]) -> usize {
        let own = |n: &MenuNode| usize::from(!n.generated) + count(&n.children);
        nodes.iter().map(own).sum()
    }
    for sc in builtin_scenarios() {
        let project = user_project();
        let tree = build(&project, &sc);
        let m = Menu {
            _td: None,
            project,
            tree,
        };
        let mut all = HashMap::new();
        all_rows(&m, &[], &mut all);
        let mut written = 0;
        walk_entries(&m.project, &mut |file, entry, _| {
            if !matches!(entry, Entry::Item(_) | Entry::Menu(_) | Entry::Separator(_)) {
                return;
            }
            written += 1;
            let source = SourceRef {
                file: file.to_path_buf(),
                range: entry.syntax().text_range(),
            };
            let key = RowKey::Own {
                source: source.clone(),
                nth: 0,
            };
            let Some((path, _)) = all.get(&key) else {
                panic!("{}: {key:?}", sc.name)
            };
            // In one situation, as it takes a while in a debug build.
            if sc.name == "Taskbar" {
                let found = path_to(&m.project, &m.tree, &source);
                assert_eq!(found.as_ref(), Some(path));
            }
        });
        assert!(written > 50, "{written}");
        // And everything the menu shows, once, with what is hidden from it.
        let shown = all.values().filter(|(_, r)| r.node.is_some()).count();
        assert_eq!(shown, count(&m.tree.root), "{}", sc.name);
        for h in m.tree.hidden.iter().filter(|h| h.system) {
            let listed = |(_, r): &&(Vec<RowKey>, Row)| match &r.key {
                Some(RowKey::Windows { origin, .. }) => h.origin.as_ref() == Some(origin),
                _ => false,
            };
            let row = all.values().find(listed);
            assert_eq!(row.unwrap().1.hidden.as_ref(), Some(&h.reason));
        }
    }
}

/// `cargo test --release -p nss-preview --test columns -- --ignored --nocapture time`
#[test]
#[ignore = "a measurement"]
fn time_of_a_column() {
    let project = user_project();
    let tree = build(&project, &scenario("File"));
    const RUNS: u32 = 200;
    let start = Instant::now();
    for _ in 0..RUNS {
        assert!(rows(&project, &tree, &[]).is_some());
    }
    println!("columns: {:?}", start.elapsed() / RUNS);
    let columns = Columns::of(&project, &tree);
    let start = Instant::now();
    for _ in 0..RUNS {
        assert!(columns.rows(&[]).is_some());
    }
    println!("rows: {:?}", start.elapsed() / RUNS);
    let start = Instant::now();
    for _ in 0..RUNS {
        build(&project, &scenario("File"));
    }
    println!("build: {:?}", start.elapsed() / RUNS);
}

#[test]
fn every_row_can_be_found_by_its_key() {
    let m = drive("menu(title='m') { menu(title='n' where=false) { item(title='x') } }");
    let columns = Columns::of(&m.project, &m.tree);
    let mut seen = 0;
    let mut open = vec![Vec::new()];
    while let Some(path) = open.pop() {
        for row in m.rows(&path) {
            let Some(key) = row.key else { continue };
            let mut own = path.clone();
            own.push(key.clone());
            assert_eq!(columns.path_of(&key).as_ref(), Some(&own), "{}", row.title);
            // What is clicked in the preview is the same row.
            let node = row.node.map(|n| node(&m.tree, &n).key());
            assert!(node.is_none_or(|k| k == Some(key)), "{}", row.title);
            if row.kind == NodeKind::Menu {
                open.push(own);
            }
            seen += 1;
        }
    }
    assert!(seen > 8, "Windows' entries and three of the user's: {seen}");
}

/// The submenus around the entry that starts with `text`, by title: where it is written, and where
/// it lands when that is elsewhere. `None` when it is no row.
type Around = (Vec<String>, Option<Vec<String>>);

fn around(m: &Menu, text: &str) -> Option<Around> {
    let columns = Columns::of(&m.project, &m.tree);
    let path = columns.path_to(&m.source(text))?;
    let nesting = columns.menus_around(path.last().unwrap()).unwrap();
    let titles = |menus: &[(SourceRef, Entry)]| {
        let title = |(source, entry): &(SourceRef, Entry)| {
            assert_eq!(source.range, entry.syntax().text_range());
            let title = entry.prop("title").unwrap().value_text().unwrap();
            title.trim_matches('\'').to_string()
        };
        menus.iter().map(title).collect::<Vec<_>>()
    };
    // One in both lists is the same entry, so that it counts once.
    for (source, entry) in nesting.lands_in.iter().flatten() {
        let same = nesting.written_in.iter().find(|(s, _)| s == source);
        assert!(same.is_none_or(|(_, e)| e == entry));
    }
    let lands_in = nesting.lands_in.as_deref().map(titles);
    Some((titles(&nesting.written_in), lands_in))
}

#[test]
fn the_submenus_around_an_entry() {
    let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    // Through an import inside a submenu, and of a hidden entry.
    let m = menu(
        "File",
        "item(title='top')\nmenu(title='a') {\n import 'b.nss'\n}\n",
        &[("b.nss", "menu(title='b') { item(title='x' where=false) }")],
    );
    assert_eq!(around(&m, "item(title='top'"), Some((names(&[]), None)));
    let inside = (names(&["a", "b"]), None);
    assert_eq!(around(&m, "item(title='x'"), Some(inside));
    assert_eq!(around(&m, "import"), None);

    // Moved itself; in a submenu that is moved; to one of Windows' own, which has no entry.
    let m = menu(
        "File",
        "menu(title='a') { item(title='x' menu='b') }\n\
         menu(title='b') { item(title='y') }\n\
         menu(title='c' menu='a') { item(title='z') }\n",
        &[],
    );
    let moved = |from: &[&str], to: &[&str]| Some((names(from), Some(names(to))));
    assert_eq!(around(&m, "item(title='x'"), moved(&["a"], &["b"]));
    assert_eq!(around(&m, "item(title='y'"), Some((names(&["b"]), None)));
    assert_eq!(around(&m, "item(title='z'"), moved(&["c"], &["a", "c"]));
    assert_eq!(around(&m, "menu(title='c'"), moved(&[], &["a"]));
}
