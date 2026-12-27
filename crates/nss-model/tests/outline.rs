use nss_model::Root;
use nss_model::outline::*;
use nss_model::project::Project;
use std::path::{Path, PathBuf};

fn outline(text: &str) -> Vec<OutlineNode> {
    file_outline(Path::new("a.nss"), &Root::parse(text).0)
}

fn label_of(text: &str) -> String {
    outline(text).remove(0).label
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), dst).unwrap();
        }
    }
}

#[test]
fn labels() {
    assert_eq!(label_of("item(title='&Copy')"), "&Copy");
    assert_eq!(
        label_of("item(title=title.more_options)"),
        "title.more_options"
    );
    assert_eq!(label_of("item(image=\\uE10F)"), "\\uE10F");
    assert_eq!(label_of("item(title='T' image=\\uE10F)"), "T");
    assert_eq!(label_of("separator"), "separator");
    assert_eq!(
        label_of("modify(find='send to' menu=title.more_options)"),
        "modify: send to"
    );
    assert_eq!(label_of("remove(where=sel.count>1)"), "remove: sel.count>1");
    assert_eq!(
        label_of("remove(where=sel.count  >\n 1)"),
        "remove: sel.count > 1"
    );
    assert_eq!(label_of("$x = 1"), "$x");
    assert_eq!(label_of("@a, b = 'x'"), "@a, b");
    assert_eq!(label_of("theme{ name='x' }"), "theme");
    assert_eq!(label_of("settings.tip.enabled = 1"), "settings.tip.enabled");
    assert_eq!(label_of("import 'imports/x.nss'"), "import imports/x.nss");
    let long = "x".repeat(80);
    let l = label_of(&format!("item(title='{long}')"));
    assert_eq!(l.chars().count(), 60);
    assert!(l.ends_with('…'));
}

#[test]
fn kinds() {
    let o = outline(
        "item(title='a')\nmenu(title='m'){}\nseparator\nmodify(find='f')\nremove(where=1)\ntheme{}\nx = 1\n$v = 1\n@i = 'p'\nimport 'a'\n",
    );
    let kinds: Vec<_> = o.iter().map(|n| n.kind).collect();
    use OutlineKind::*;
    assert_eq!(
        kinds,
        [
            Item, Menu, Separator, Modify, Remove, Section, Assign, Variable, Image, Import
        ]
    );
}

#[test]
fn menu_children_and_ranges() {
    let text = "// c\nmenu(title='M'){\n  // inner\n  item(title='A')\n  separator\n  menu(title='N'){ item(title='B') }\n}\n";
    let o = outline(text);
    assert_eq!(o.len(), 1);
    let m = &o[0];
    assert_eq!(m.kind, OutlineKind::Menu);
    assert_eq!(
        &text[m.range],
        "menu(title='M'){\n  // inner\n  item(title='A')\n  separator\n  menu(title='N'){ item(title='B') }\n}"
    );
    let labels: Vec<_> = m.children.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels, ["A", "separator", "N"]);
    assert_eq!(&text[m.children[0].range], "item(title='A')");
    assert_eq!(m.children[2].children[0].label, "B");
}

#[test]
fn section_children() {
    let o = outline("theme{ a=1 b{ c=2 } }");
    let labels: Vec<_> = o[0].children.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels, ["a", "b"]);
    assert_eq!(o[0].children[1].children[0].label, "c");
}

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
}

#[test]
fn project_splices_imports_in_place_and_in_menus() {
    let td = tempfile::tempdir().unwrap();
    write(
        td.path(),
        "part.nss",
        "item(title='P1')\nitem(title='P2')\n",
    );
    write(td.path(), "top.nss", "menu(title='T'){}\n");
    write(
        td.path(),
        "cyc.nss",
        "import 'shell.nss'\nitem(title='C')\n",
    );
    write(
        td.path(),
        "shell.nss",
        "item(title='first')\nimport 'top.nss'\nmenu(title='M'){\n item(title='in')\n import 'part.nss'\n item(title='after')\n}\nimport 'cyc.nss'\nimport 'missing.nss'\n$v = 1\n",
    );
    let p = Project::open(td.path()).unwrap();
    let o = project_outline(&p);
    let top: Vec<_> = o.menus.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(top, ["first", "T", "M", "C"]);
    let m = &o.menus[2];
    let kids: Vec<_> = m.children.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(kids, ["in", "P1", "P2", "after"]);
    assert!(m.children[1].file.ends_with("part.nss"));
    assert_eq!(o.variables.len(), 1);
}

/// What is inside a menu is in its place among the others, with the names of the menus around it.
#[test]
fn rules_and_declarations_in_a_menu_are_listed_in_reading_order() {
    let td = tempfile::tempdir().unwrap();
    write(td.path(), "part.nss", "modify(find='b')\n@pic = \\uE115\n");
    write(
        td.path(),
        "shell.nss",
        "modify(find='a')\nmenu(title='M'){\n $v = 1\n menu(title='N'){ import 'part.nss' }\n remove(find='c')\n}\nmodify(find='d')\n$w = 2\n",
    );
    let o = project_outline(&Project::open(td.path()).unwrap());
    let seen = |nodes: &[OutlineNode]| -> Vec<(String, String)> {
        let text = |n: &OutlineNode| (n.label.clone(), n.within.join("/"));
        nodes.iter().map(text).collect()
    };
    let all = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    };
    let rules = [
        ("modify: a", ""),
        ("modify: b", "M/N"),
        ("remove: c", "M"),
        ("modify: d", ""),
    ];
    assert_eq!(seen(&o.rules), all(&rules));
    assert_eq!(seen(&o.variables), all(&[("$v", "M"), ("$w", "")]));
    assert_eq!(seen(&o.images), all(&[("@pic", "M/N")]));
}

#[test]
fn project_outline_on_user_fixture() {
    let td = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"),
        td.path(),
    );
    let p = Project::open(td.path()).unwrap();
    let o = project_outline(&p);
    let dev = o
        .menus
        .iter()
        .find(|n| n.label == "&Develop")
        .expect("&Develop menu");
    assert!(dev.file.ends_with("develop.nss"));
    let kids: Vec<_> = dev.children.iter().map(|c| c.label.as_str()).collect();
    assert!(
        kids.contains(&"editors") && kids.contains(&"git"),
        "{kids:?}"
    );
    assert!(!o.rules.is_empty());
    assert!(o.rules.iter().all(|r| r.file.ends_with("modify.nss")));
    let theme: Vec<PathBuf> = o.theme.iter().map(|n| n.file.clone()).collect();
    assert!(theme.iter().any(|f| f.ends_with("theme.nss")));
    assert!(
        theme
            .iter()
            .any(|f| f.ends_with("catppuccin-macchiato-blue.nss"))
    );
    assert!(
        !theme
            .iter()
            .any(|f| f.ends_with("catppuccin-mocha-blue.nss"))
    );
    assert!(!o.settings.is_empty());
}

#[test]
fn project_omits_unfollowed_imports_errors_and_foreign_sections() {
    let td = tempfile::tempdir().unwrap();
    write(
        td.path(),
        "shell.nss",
        "menu(title='M'){\n import 'nope.nss'\n import lang 'l.nss'\n item(title='k')\n}\nlang{ a=\"b\" }\n)\nsettings{ x=1 }\ntheme{ y=2 }\n",
    );
    let p = Project::open(td.path()).unwrap();
    let o = project_outline(&p);
    let kids: Vec<_> = o.menus[0]
        .children
        .iter()
        .map(|n| n.label.as_str())
        .collect();
    assert_eq!(kids, ["k"]);
    assert_eq!(o.settings.len(), 1);
    assert_eq!(o.settings[0].label, "settings");
    assert_eq!(o.theme.len(), 1);
    let text = std::fs::read_to_string(td.path().join("shell.nss")).unwrap();
    let f = file_outline(Path::new("shell.nss"), &Root::parse(&text).0);
    assert!(f.iter().any(|n| n.label == "lang"));
    assert!(f.iter().any(|n| n.kind == OutlineKind::Error));
    assert_eq!(f[0].children.len(), 3);
}

#[test]
fn title_labels_collapse_and_fall_back() {
    assert_eq!(label_of("item(title='a   b\n c')"), "a b c");
    assert_eq!(label_of("item(title='' image=\\uE10F)"), "\\uE10F");
    assert_eq!(label_of("item(title='')"), "item");
    assert_eq!(label_of("menu(title='  ')"), "menu");
}

#[test]
fn entry_label_matches_outline_label() {
    let text =
        "menu(title='&Develop'){ item(title='git') separator }\nmodify(find='x' pos=0)\n$v = 1\n";
    let root = Root::parse(text).0;
    let nodes = outline(text);
    let entries: Vec<_> = root.entries().collect();
    assert_eq!(entries.len(), nodes.len());
    for (e, n) in entries.iter().zip(&nodes) {
        assert_eq!(entry_label(e), n.label);
    }
    // Nested: the item inside the menu.
    let at = text.find("item").unwrap();
    let item = nss_model::locate::entry_at(&root, (at as u32).into()).unwrap();
    assert_eq!(entry_label(&item), "git");
}
