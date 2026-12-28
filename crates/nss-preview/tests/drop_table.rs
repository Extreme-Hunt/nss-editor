//! Every drop the preview offers is applied to the user's real config, the menu is built again,
//! and the entry must be in the promised slot with everything else where it was.

use nss_eval::{FakeSystem, Rgba, Scenario, Target, builtin_scenarios};
use nss_model::edit::apply_edits;
use nss_model::project::Project;
use nss_preview::{
    Dragged, DropPlan, DropTarget, MenuNode, MenuTree, NodeKind, NodePath, PreviewEnv,
    build_menu_with_budget, describe, drop_edits, plan_drop,
};
use std::path::Path;

/// A row of the menu as the user reads it.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    text: String,
    kids: Vec<Row>,
}

const GREY: Rgba = Rgba {
    r: 100,
    g: 100,
    b: 100,
    a: 255,
};
const LINE: &str = "----";
const DRAGGED: &str = "<dragged> ";
const GONE: &str = "<gone>";

/// The tree with `expanded` menus still in place, so tree paths fit.
fn rows(nodes: &[MenuNode]) -> Vec<Row> {
    let text = |n: &MenuNode| match n.kind {
        NodeKind::Separator if n.generated => GONE.to_string(),
        NodeKind::Separator => LINE.to_string(),
        _ => format!(
            "{}{} {:?} {}{}",
            if n.expanded { "<expanded>" } else { "" },
            if n.source.is_some() { "own" } else { "windows" },
            n.state,
            n.title,
            if n.kind == NodeKind::Menu { " >" } else { "" },
        ),
    };
    let row = |n: &MenuNode| Row {
        text: text(n),
        kids: rows(&n.children),
    };
    nodes.iter().map(row).collect()
}

/// What is drawn: `expanded` menus spliced in, no emptied menus, no doubled or outer separators.
fn drawn(rows: &[Row]) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    for r in rows {
        let kids = drawn(&r.kids);
        if r.text == GONE || (r.text.ends_with(" >") && kids.is_empty()) {
            continue;
        }
        if r.text.starts_with("<expanded>") {
            out.extend(kids);
        } else {
            let text = r.text.clone();
            out.push(Row { text, kids });
        }
    }
    out.dedup_by(|a, b| a.text == LINE && b.text == LINE);
    if out.first().is_some_and(|r| r.text == LINE) {
        out.remove(0);
    }
    if out.last().is_some_and(|r| r.text == LINE) {
        out.pop();
    }
    out
}

fn list<'r>(rows: &'r mut Vec<Row>, path: &[usize]) -> &'r mut Vec<Row> {
    path.iter().fold(rows, |l, i| &mut l[*i].kids)
}

/// The menu a drop promises, from the tree on screen.
fn promised(tree: &MenuTree, from: &NodePath, parent: &NodePath, index: usize) -> Vec<Row> {
    let mut all = rows(&tree.root);
    let (last, menu) = from.0.split_last().unwrap();
    let old = &mut list(&mut all, menu)[*last];
    let mut moved = old.clone();
    old.text = GONE.into();
    moved.text.insert_str(0, DRAGGED);
    list(&mut all, &parent.0).insert(index, moved);
    drawn(&all)
}

struct World {
    project: Project,
    scenario: Scenario,
    system: FakeSystem,
}

impl World {
    fn new(dir: &Path, scenario: &str) -> World {
        let mut scenario = builtin_scenarios()
            .into_iter()
            .find(|s| s.name == scenario)
            .unwrap_or_else(|| panic!("no scenario {scenario}"));
        scenario.keys.shift = scenario.target != Target::Taskbar;
        World {
            project: Project::open(dir).unwrap(),
            scenario,
            system: FakeSystem::new().with_folder("bin", r"C:\Windows\System32"),
        }
    }

    fn user(scenario: &str) -> World {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user");
        World::new(&dir, scenario)
    }

    fn env(&self) -> PreviewEnv<'_> {
        PreviewEnv {
            scenario: &self.scenario,
            system: &self.system,
            theme_dark: false,
            image_colors: [GREY; 3],
        }
    }

    fn build(&self, project: &Project) -> MenuTree {
        build_menu_with_budget(project, &self.env(), None)
    }

    /// Plans the drop and, when it is offered, checks what it does. `Err` is the refusal.
    fn drop(
        &self,
        tree: &MenuTree,
        from: &NodePath,
        parent: &NodePath,
        index: usize,
    ) -> Result<DropPlan, String> {
        let n = node(tree, from);
        let dragged = match &n.source {
            Some(s) => Dragged::Entry(s.clone()),
            None => Dragged::System {
                title: n.title.clone(),
                sys_id: n.sys_id.clone(),
                modified_by: n.modified_by.clone(),
                path: from.clone(),
            },
        };
        let target = DropTarget::Preview {
            parent: parent.clone(),
            index,
        };
        let plan = plan_drop(&self.project, tree, &self.env(), &dragged, &target);
        if let DropPlan::Refused(why) = plan {
            assert!(why.starts_with("Can't drop here: "), "{why}");
            return Err(why);
        }
        let what = format!(
            "{:?} to {parent:?} slot {index} in {}: {}",
            n.title,
            self.scenario.name,
            describe(&self.project, tree, &plan)
        );
        let edits = drop_edits(&self.project, &plan).unwrap();
        let mut project = self.project.clone();
        for (file, edits) in &edits.files {
            let text = apply_edits(&project.file(file).unwrap().text, edits).unwrap();
            project.set_text(file, text);
        }
        let after = self.build(&project);
        let mut got = rows(&after.root);
        let start = edits.entry.1;
        let hits = mark(&after.root, &mut got, &|a: &MenuNode| match &a.source {
            Some(s) => n.source.is_some() && s.range.start() == start && s.file == edits.entry.0,
            None => a.origin.is_some() && a.origin == n.origin,
        });
        assert_eq!(hits, 1, "{what}");
        let want = promised(tree, from, parent, index);
        assert_eq!(drawn(&got), want, "{what}");
        Ok(plan)
    }
}

fn mark(nodes: &[MenuNode], rows: &mut [Row], hit: &dyn Fn(&MenuNode) -> bool) -> usize {
    let mut hits = 0;
    for (n, r) in nodes.iter().zip(rows) {
        if hit(n) {
            r.text.insert_str(0, DRAGGED);
            hits += 1;
        }
        hits += mark(&n.children, &mut r.kids, hit);
    }
    hits
}

fn node<'t>(tree: &'t MenuTree, path: &NodePath) -> &'t MenuNode {
    let (first, rest) = path.0.split_first().unwrap();
    rest.iter().fold(&tree.root[*first], |n, i| &n.children[*i])
}

/// `More options/Send to`; empty is the root menu.
fn find(tree: &MenuTree, path: &str) -> NodePath {
    let mut at = Vec::new();
    let mut nodes = &tree.root;
    for name in path.split('>').filter(|p| !p.is_empty()) {
        let i = nodes
            .iter()
            .position(|n| n.title.replace('&', "") == name)
            .unwrap_or_else(|| {
                let titles: Vec<_> = nodes.iter().map(|n| &n.title).collect();
                panic!("no {name:?} of {path:?} in {titles:?}")
            });
        at.push(i);
        nodes = &nodes[i].children;
    }
    NodePath(at)
}

fn count(tree: &MenuTree, menu: &NodePath) -> usize {
    if menu.0.is_empty() {
        tree.root.len()
    } else {
        node(tree, menu).children.len()
    }
}

fn all_paths(nodes: &[MenuNode], at: &[usize], out: &mut Vec<NodePath>) {
    for (i, n) in nodes.iter().enumerate() {
        let path = [at, &[i]].concat();
        all_paths(&n.children, &path, out);
        out.push(NodePath(path));
    }
}

/// Every `stride`th pair of a dragged entry and a slot: how many were offered, and the refusals.
fn sweep(world: &World, stride: usize) -> (usize, Vec<String>) {
    let tree = world.build(&world.project);
    let mut paths = Vec::new();
    all_paths(&tree.root, &[], &mut paths);
    let mut slots = Vec::new();
    for menu in std::iter::once(&NodePath::default()).chain(&paths) {
        if menu.0.is_empty() || node(&tree, menu).kind == NodeKind::Menu {
            slots.extend((0..=count(&tree, menu)).map(|i| (menu.clone(), i)));
        }
    }
    let drags = paths
        .iter()
        .filter(|p| node(&tree, p).kind != NodeKind::Separator);
    let (mut offered, mut refused) = (0, Vec::new());
    for (from, (menu, i)) in drags
        .flat_map(|d| slots.iter().map(move |s| (d, s)))
        .step_by(stride)
    {
        match world.drop(&tree, from, menu, *i) {
            Ok(_) => offered += 1,
            Err(why) => refused.push(format!(
                "{} -> {menu:?} {i}: {why}",
                node(&tree, from).title
            )),
        }
    }
    (offered, refused)
}

/// `top`, `end`, or the title of the entry to drop before.
fn slot(tree: &MenuTree, menu: &NodePath, at: &str) -> usize {
    match at {
        "top" => 0,
        "end" => count(tree, menu),
        before => *find_in(tree, menu, before).0.last().unwrap(),
    }
}

fn find_in(tree: &MenuTree, menu: &NodePath, title: &str) -> NodePath {
    let nodes = if menu.0.is_empty() {
        &tree.root
    } else {
        &node(tree, menu).children
    };
    let i = nodes
        .iter()
        .position(|n| n.title.replace('&', "") == title)
        .unwrap_or_else(|| panic!("no {title:?} in {menu:?}"));
    NodePath([menu.0.as_slice(), &[i]].concat())
}

/// Drops `from` in `menu` at `at`; the sentence of the plan, or the refusal.
fn told(w: &World, from: &str, menu: &str, at: &str) -> Result<String, String> {
    let tree = w.build(&w.project);
    let menu = find(&tree, menu);
    let index = slot(&tree, &menu, at);
    let plan = w.drop(&tree, &find(&tree, from), &menu, index)?;
    Ok(describe(&w.project, &tree, &plan))
}

/// Scenario, entry, menu, slot, and what the tooltip says.
type Case<'a> = (&'a str, &'a str, &'a str, &'a str, &'a [&'a str]);

#[test]
fn drops_land_where_they_say() {
    let cases: &[Case] = &[
        // Windows' items: at the root by id, in a submenu by path and title.
        (
            "File",
            "Cut",
            "",
            "top",
            &["where=this.id==id.cut pos=\"top\""],
        ),
        ("File", "Rename", "", "Cut", &["this.id==id.rename", "pos="]),
        (
            "File",
            "Properties",
            "Develop>git",
            "push",
            &["menu=\"Develop/git\""],
        ),
        (
            "File",
            "Delete",
            "Pin/Unpin",
            "end",
            &["menu=\"Pin/Unpin\""],
        ),
        (
            "File",
            "Open with>Wordpad",
            "Open with",
            "top",
            &["in='open with'", "find='\"wordpad\"'"],
        ),
        (
            "File",
            "Open with>Wordpad",
            "",
            "top",
            &["in='open with'", "menu=\"/\""],
        ),
        (
            "File",
            "Open with>Wordpad",
            "Terminal",
            "Git Bash",
            &["menu=\"Terminal\""],
        ),
        ("File", "Cut", "Open with", "end", &["menu=\"Open with\""]),
        // One rule moves it with others: a new one has to come first.
        (
            "File",
            "Cut",
            "More options",
            "Rotate left",
            &["id.cut menu=\"More options\" pos="],
        ),
        (
            "File",
            "More options>Send to",
            "Terminal",
            "top",
            &["before the rule at line 18"],
        ),
        // A rule of its own is edited.
        (
            "File",
            "File manage>Copy as path",
            "",
            "top",
            &["modify rule at line 12", "Remove Parent menu"],
        ),
        (
            "File",
            "File manage>Copy as path",
            "File manage",
            "top",
            &["Set Place to top on the modify rule"],
        ),
        (
            "Folder background",
            "View>List",
            "View",
            "end",
            &["in='view'", "pos=\"bottom\""],
        ),
        (
            "Folder background",
            "View>List",
            "Sort by",
            "Type",
            &["in='view'", "menu=\"Sort by\""],
        ),
        ("Folder background", "Refresh", "", "View", &["id.refresh"]),
        (
            "Desktop",
            "Refresh",
            "Go To>Folder",
            "Users",
            &["menu=\"Go To/Folder\""],
        ),
        // Entries of the files: moved where the neighbour is, else placed.
        (
            "File",
            "Terminal>Git Bash",
            "Terminal",
            "top",
            &["Move 'Git Bash' before 'Command Prompt'"],
        ),
        (
            "File",
            "Terminal>Git Bash",
            "Develop>git",
            "push",
            &["Move 'Git Bash' from imports/terminal.nss"],
        ),
        (
            "File",
            "Terminal>Git Bash",
            "",
            "Edit",
            &["after 'Terminal' in imports/terminal.nss, then set Place to "],
        ),
        (
            "File",
            "Terminal>Git Bash",
            "",
            "top",
            &["then set Place to top"],
        ),
        (
            "File",
            "Terminal>Git Bash",
            "Open with",
            "top",
            &["then set Parent menu to 'Open with' and Place to top"],
        ),
        ("File", "Develop>git", "", "Cut", &["Move 'git'"]),
        (
            "File",
            "Develop>git",
            "Go To",
            "end",
            &["Move 'git' from imports/develop.nss"],
        ),
        ("File", "Go To", "Develop", "end", &["Move 'Go To'"]),
        (
            "File",
            "Open with VS Code",
            "Develop>git",
            "push",
            &["Parent menu to 'Develop/git'", "Place to "],
        ),
        (
            "File",
            "Open with VS Code",
            "Pin/Unpin",
            "top",
            &["Parent menu to 'Pin//Unpin' and Place to top"],
        ),
        ("File", "Open with VS Code", "", "Cut", &["Set Place to "]),
        (
            "Folder background",
            "Open with VS Code",
            "View",
            "List",
            &["Parent menu to 'View' and Place to 3"],
        ),
        (
            "Folder",
            "Go To>Settings>network",
            "Go To",
            "top",
            &["Move 'network'"],
        ),
        (
            "Taskbar",
            "Go To>Folder",
            "Go To",
            "end",
            &["Move 'Folder'"],
        ),
    ];
    let mut wrong = Vec::new();
    for (scenario, from, menu, at, says) in cases {
        let what = format!("{scenario}: {from} to {menu:?} {at}");
        match told(&World::user(scenario), from, menu, at) {
            Ok(text) if says.iter().all(|s| text.contains(s)) => {}
            other => wrong.push(format!("{what}: {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_taskbar_rule_names_its_type() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(
        td.path().join("shell.nss"),
        "item(type='taskbar' title='mine')\n",
    )
    .unwrap();
    let mut w = World::new(td.path(), "Taskbar");
    // Windows 11 has no items of its own there.
    w.scenario.windows_build = 19045;
    let tree = w.build(&w.project);
    let last = tree
        .root
        .iter()
        .rfind(|n| n.source.is_none() && n.kind == NodeKind::Item);
    let title = last.unwrap().title.replace('&', "");
    let text = told(&w, &title, "", "top").unwrap();
    assert!(
        text.contains("modify(type='taskbar' where=this.id=="),
        "{text}"
    );
}

#[test]
fn drops_that_cannot_work_say_why() {
    let cases: &[Case] = &[
        // Out of the menu a shared rule puts it in.
        (
            "File",
            "More options>Print",
            "",
            "top",
            &["the modify rule at line 18 in imports/modify.nss"],
        ),
        // ... nor to another place in it.
        (
            "File",
            "More options>Send to",
            "More options",
            "top",
            &["the modify rule at line 18"],
        ),
        // `sep=bottom` of Develop.
        ("Folder background", "View", "", "Go To", &[]),
        ("File", "Cut", "", "Copy", &["already is"]),
        ("File", "Terminal", "Terminal", "top", &["inside itself"]),
        ("File", "Open with", "Open with", "top", &["inside itself"]),
        // "Print" is the first the shared rule inserts at 1; Shell can't get between.
        (
            "File",
            "Terminal>Git Bash",
            "More options",
            "Rotate right",
            &["no Parent menu or Place"],
        ),
    ];
    for (scenario, from, menu, at, says) in cases {
        let got = told(&World::user(scenario), from, menu, at);
        let why = match &got {
            Err(why) => why,
            // Only the refusals are listed; an empty list takes either.
            Ok(text) => {
                assert!(says.is_empty(), "{from} to {menu:?} {at}: {text}");
                continue;
            }
        };
        assert!(says.iter().all(|s| why.contains(s)), "{from}: {why}");
    }
}

#[test]
fn any_offered_drop_in_the_users_menus_works() {
    for (scenario, stride) in [
        ("File", 397),
        ("Folder", 389),
        ("Folder background", 401),
        ("Desktop", 383),
        ("Taskbar", 61),
    ] {
        let (offered, refused) = sweep(&World::user(scenario), stride);
        assert!(
            offered > refused.len(),
            "{scenario}: {offered} offered, refused:\n{}",
            refused.join("\n")
        );
    }
}

#[test]
fn drops_with_several_files_selected() {
    let mut w = World::user("File");
    w.scenario.paths = vec![r"C:\a\x.txt".into(), r"C:\a\y.md".into()];
    let (offered, refused) = sweep(&w, 397);
    assert!(offered > refused.len(), "{offered} {refused:?}");
    assert!(told(&w, "Cut", "", "top").is_ok());
}

#[test]
fn drops_in_columns_and_expanded_menus() {
    let td = tempfile::tempdir().unwrap();
    let text = "menu(title='M'){\n\titem(title='a')\n\titem(title='b' sep=both)\n\titem(title='c' column)\n\
                \titem(title='d')\n\tmenu(title='E' expanded){\n\t\titem(title='e')\n\t\titem(title='f')\n\t}\n\
                \titem(title='g' pos=bottom)\n\tseparator\n\titem(title='h')\n}\nitem(title='top' menu='M')\n";
    std::fs::write(td.path().join("shell.nss"), text).unwrap();
    let w = World::new(td.path(), "File");
    let tree = w.build(&w.project);
    assert!(node(&tree, &find(&tree, "M>c")).col);
    let (offered, refused) = sweep(&w, 7);
    assert!(offered * 2 > refused.len(), "{offered} {refused:#?}");
    // Into the second column, and out of the expanded menu.
    for (from, menu, at) in [("M>a", "M", "d"), ("Cut", "M", "d"), ("M>E>e", "M", "end")] {
        told(&w, from, menu, at).unwrap_or_else(|why| panic!("{from} {at}: {why}"));
    }
}

#[test]
fn rules_only_name_what_they_can() {
    let td = tempfile::tempdir().unwrap();
    let world = |text: &str| {
        std::fs::write(td.path().join("shell.nss"), text).unwrap();
        World::new(td.path(), "File")
    };
    // `find='cut'` only hit Cut here, but it can hit others elsewhere: not edited.
    let w = world("modify(find='cut' pos=bottom)\n");
    let text = told(&w, "Cut", "", "top").unwrap();
    assert!(
        text.starts_with("Set Place to top with a new rule in shell.nss: ")
            && text.contains("modify(where=this.id==id.cut"),
        "{text}"
    );
    for rule in [
        "find='\"cut\"'",
        "where=this.id==id.cut",
        "where=this.id( id.cut )",
    ] {
        let w = world(&format!("modify({rule} pos=bottom)\n"));
        let text = told(&w, "Cut", "", "top").unwrap();
        assert!(text.contains("on the modify rule at line 1"), "{text}");
    }
    // Rules switched off: nothing a rule says would happen.
    let w = world("settings.modify.enabled=false\n");
    assert!(told(&w, "Cut", "", "top").is_err());
}

#[test]
fn a_broken_value_refuses_the_drop_with_its_reason() {
    let td = tempfile::tempdir().unwrap();
    let text = "item(title='x' pos=[1)\nitem(title='y')\n";
    std::fs::write(td.path().join("shell.nss"), text).unwrap();
    let w = World::new(td.path(), "File");
    let why = told(&w, "x", "Open with", "top").unwrap_err();
    assert!(why.contains("Place: "), "{why}");
}
