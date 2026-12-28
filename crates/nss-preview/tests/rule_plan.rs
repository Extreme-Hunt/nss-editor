//! Hiding, renaming, moving and showing again Windows' own entries: each plan is applied, the menu
//! built again, and exactly what was asked must have happened.

use nss_eval::{FakeSystem, Rgba, Scenario, Target, builtin_scenarios};
use nss_model::edit::apply_edits;
use nss_model::project::Project;
use nss_preview::columns::RowKey;
use nss_preview::{
    Dragged, DropPlan, DropTarget, MenuNode, MenuTree, NodeKind, NodePath, PreviewEnv, Wish,
    build_menu_with_budget, describe, drop_edits, plan_drop, plan_rule, rule_files, rule_reach,
    shown_title,
};
use std::path::Path;

const GREY: Rgba = Rgba {
    r: 100,
    g: 100,
    b: 100,
    a: 255,
};

struct World {
    _td: Option<tempfile::TempDir>,
    project: Project,
    scenario: Scenario,
    system: FakeSystem,
}

/// What a plan made of the project.
struct Done {
    project: Project,
    tree: MenuTree,
    plan: DropPlan,
}

impl World {
    /// A project of these files, right-clicking a file.
    fn of(files: &[(&str, &str)]) -> World {
        let td = tempfile::tempdir().unwrap();
        for (name, text) in files {
            std::fs::write(td.path().join(name), text).unwrap();
        }
        let project = Project::open(td.path()).unwrap();
        World {
            _td: Some(td),
            ..World::with(project, "File")
        }
    }

    fn shell(text: &str) -> World {
        World::of(&[("shell.nss", text)])
    }

    fn user(scenario: &str) -> World {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user");
        World::with(Project::open(&dir).unwrap(), scenario)
    }

    fn with(project: Project, scenario: &str) -> World {
        let mut scenario = builtin_scenarios()
            .into_iter()
            .find(|s| s.name == scenario)
            .unwrap();
        scenario.keys.shift = scenario.target != Target::Taskbar;
        World {
            _td: None,
            project,
            scenario,
            system: FakeSystem::new().with_folder("bin", r"C:\Windows\System32"),
        }
    }

    fn env(&self) -> PreviewEnv<'_> {
        PreviewEnv {
            scenario: &self.scenario,
            system: &self.system,
            theme_dark: false,
            image_colors: [GREY; 3],
        }
    }

    fn tree(&self) -> MenuTree {
        build_menu_with_budget(&self.project, &self.env(), None)
    }

    /// The row of Windows' entry `title`, as Windows calls it, shown or not.
    fn key(&self, title: &str) -> RowKey {
        let tree = self.tree();
        let hit = |origin: &nss_preview::SysOrigin| plain(&origin.title) == title;
        let shown = nodes(&tree).into_iter().find_map(|(_, n)| {
            let is_it = n.origin.as_ref().is_some_and(hit);
            is_it.then(|| n.key().unwrap())
        });
        let hidden = || {
            let h = tree
                .hidden
                .iter()
                .find(|h| h.origin.as_ref().is_some_and(hit));
            let h = h.unwrap_or_else(|| panic!("no {title}"));
            RowKey::Windows {
                origin: h.origin.clone().unwrap(),
                sys_id: h.sys_id.clone(),
                nth: h.nth,
            }
        };
        shown.unwrap_or_else(hidden)
    }

    /// Does what is asked; `Err` is the refusal.
    fn try_key(&self, key: &RowKey, wish: &Wish) -> Result<Done, String> {
        let plan = plan_rule(&self.project, &self.tree(), &self.env(), key, wish);
        if let DropPlan::Refused(why) = plan {
            assert!(why.starts_with("Can't "), "{why}");
            return Err(why);
        }
        let edits = drop_edits(&self.project, &plan).unwrap();
        let mut project = self.project.clone();
        for (file, edits) in &edits.files {
            let text = apply_edits(&project.file(file).unwrap().text, edits).unwrap();
            project.set_text(file, text);
        }
        let tree = build_menu_with_budget(&project, &self.env(), None);
        Ok(Done {
            project,
            tree,
            plan,
        })
    }

    fn ask(&self, title: &str, wish: Wish) -> Result<Done, String> {
        self.try_key(&self.key(title), &wish)
    }

    fn done(&self, title: &str, wish: Wish) -> Done {
        self.ask(title, wish)
            .unwrap_or_else(|why| panic!("{title}: {why}"))
    }

    fn refusal(&self, title: &str, wish: Wish) -> String {
        match self.ask(title, wish) {
            Err(why) => why,
            Ok(done) => panic!("{title}: {}", done.shell()),
        }
    }
}

impl Done {
    fn text(&self, name: &str) -> String {
        let file = self.project.root.join(name);
        self.project.file(&file).unwrap().text.to_string()
    }

    fn shell(&self) -> String {
        self.text("shell.nss")
    }

    /// The title at Windows' entry `title`, and what is above it in its menu.
    fn at(&self, title: &str) -> Option<(String, Vec<String>)> {
        at(&self.tree, title)
    }
}

fn plain(title: &str) -> String {
    shown_title(title)
}

fn nodes(tree: &MenuTree) -> Vec<(NodePath, &MenuNode)> {
    fn walk<'t>(nodes: &'t [MenuNode], at: &[usize], out: &mut Vec<(NodePath, &'t MenuNode)>) {
        for (i, n) in nodes.iter().enumerate() {
            let path = [at, &[i]].concat();
            out.push((NodePath(path.clone()), n));
            walk(&n.children, &path, out);
        }
    }
    let mut out = Vec::new();
    walk(&tree.root, &[], &mut out);
    out
}

fn list<'t>(tree: &'t MenuTree, menu: &[usize]) -> &'t [MenuNode] {
    menu.iter()
        .fold(&tree.root[..], |list, i| &list[*i].children)
}

fn at(tree: &MenuTree, title: &str) -> Option<(String, Vec<String>)> {
    let all = nodes(tree);
    let (path, n) = all.iter().find(|(_, n)| {
        let origin = n.origin.as_ref();
        origin.is_some_and(|o| plain(&o.title) == title)
    })?;
    let (i, menu) = path.0.split_last().unwrap();
    let above = list(tree, menu)[..*i].iter().map(|n| plain(&n.title));
    Some((plain(&n.title), above.collect()))
}

/// The menu as lines, without the entry `skip` or with `title` for its title. Without separators
/// and what is left without entries.
fn lines(tree: &MenuTree, skip: &RowKey, title: Option<&str>) -> Vec<String> {
    fn walk(list: &[MenuNode], skip: (&RowKey, Option<&str>), depth: usize) -> Vec<String> {
        let mut out = Vec::new();
        for n in list.iter().filter(|n| n.kind != NodeKind::Separator) {
            let shown = match skip.1 {
                _ if n.key().as_ref() != Some(skip.0) => &n.title,
                Some(title) => title,
                None => continue,
            };
            let kids = walk(&n.children, skip, depth + 1);
            if n.kind == NodeKind::Menu && kids.is_empty() {
                continue;
            }
            out.push(format!("{}{shown} {:?}", "  ".repeat(depth), n.state));
            out.extend(kids);
        }
        out
    }
    walk(&tree.root, (skip, title), 0)
}

fn title(text: &str) -> Wish {
    Wish::Title(text.into())
}

#[test]
fn hiding_adds_a_rule() {
    let w = World::shell("item(title='a')\n");
    let done = w.done("Cut", Wish::Hide);
    assert_eq!(
        done.shell(),
        "item(title='a')\nmodify(where=this.id==id.cut vis=hidden)\n"
    );
    assert_eq!(done.at("Cut"), None);
    // As the file writes it.
    let w = World::shell("modify(find='print' vis=vis.remove)\n");
    let done = w.done("Cut", Wish::Hide);
    assert!(done.shell().contains("vis=vis.hidden"), "{}", done.shell());
}

/// `pos` and `sep` come from the last rule that finds an entry, and none finds one that an earlier
/// rule moved to a submenu.
#[test]
fn renaming_and_hiding_a_moved_entry_keeps_its_place() {
    let moved = [
        "modify(where=this.id==id.cut pos=1 sep=both)\n",
        "modify(find='cut' pos=1)\n",
        "modify(find='cut' menu='Mine')\nmenu(title='Mine') { item(title='a') }\n",
        "modify(find='cut|delete' pos=bottom)\n",
        "modify(find='cut' image=\\uE17C)\nmodify(find='cut' pos=2)\nmodify(find='cut' tip='t')\nmodify(find='cut' pos=3)\n",
    ];
    for text in moved {
        let w = World::shell(text);
        let (_, above) = at(&w.tree(), "Cut").unwrap();
        let key = w.key("Cut");
        let renamed = w.done("Cut", title("Snip"));
        let (new, still) = renamed.at("Cut").unwrap();
        assert_eq!((new.as_str(), &still), ("Snip", &above), "{text}");
        assert_eq!(
            lines(&renamed.tree, &key, Some("x")),
            lines(&w.tree(), &key, Some("x")),
            "{text}"
        );
        let hidden = w.done("Cut", Wish::Hide);
        assert_eq!(hidden.at("Cut"), None, "{text}");
        assert_eq!(
            lines(&hidden.tree, &key, None),
            lines(&w.tree(), &key, None),
            "{text}"
        );
    }
}

/// `indexof` looks for the title that shows; `find=` and `menu=` go by the one Windows gave.
#[test]
fn a_change_that_would_break_another_rule_is_refused() {
    let w = World::shell("// the menu\nmodify(find='cut' pos=indexof('Open with'))\n");
    let why = w.refusal("Open with", title("Open using"));
    assert_eq!(
        why,
        "Can't rename it: the rule at line 2 in shell.nss looks for 'Open with' to place 'Cut'"
    );
    let w = World::shell("item(title='a' pos=indexof('Copy'))\n");
    let why = w.refusal("Copy", title("Duplicate"));
    assert_eq!(
        why,
        "Can't rename it: the entry at line 1 in shell.nss looks for 'Copy' to place 'a'"
    );
    // Hiding it leaves the other without its place, too.
    let w = World::shell("item(title='a' pos=indexof('Print'))\n");
    let why = w.refusal("Print", Wish::Hide);
    assert_eq!(
        why,
        "Can't hide it: the entry at line 1 in shell.nss looks for 'Print' to place 'a'"
    );
    let w = World::shell("modify(find='\"cut\"' tip='t')\n");
    let done = w.done("Cut", title("Snip"));
    let applied = &done.tree.rules[0].applied;
    assert_eq!(applied, &["Cut"], "found by the title Windows gave it");
    let w = World::shell("modify(find='cut' menu='Open with')\n");
    w.done("Open with", title("Open using"));
}

/// A place that is counted from the top changes when a row above it goes.
#[test]
fn hiding_that_moves_another_entry_is_refused() {
    let w = World::shell("item(title='a' pos=3)\n");
    let why = w.refusal("Open", Wish::Hide);
    assert_eq!(
        why,
        "Can't hide it: 'a' would change its place, too (line 1 in shell.nss)"
    );
    // One below it doesn't matter.
    w.done("Properties", Wish::Hide);
}

#[test]
fn rename_edits_the_rule_that_renames_it() {
    let w =
        World::shell("modify(find='\"cut\"' title='Snip' pos=1)\nmodify(find='copy' pos=top)\n");
    let done = w.done("Cut", title("Slice"));
    assert_eq!(
        done.shell(),
        "modify(find='\"cut\"' title='Slice' pos=1)\nmodify(find='copy' pos=top)\n"
    );
    assert!(matches!(done.plan, DropPlan::EditRule { .. }));
    // It finds more, or can: a rule of its own.
    for rule in [
        "find='cut'",
        "find='\"cut\"|\"copy\"'",
        "find='\"cut\"' in='*'",
        "where=this.id==id.cut||key.shift()",
    ] {
        let w = World::shell(&format!("modify({rule} title='Snip')\n"));
        let done = w.done("Cut", title("Slice"));
        assert!(matches!(done.plan, DropPlan::NewModify { .. }), "{rule}");
        assert!(done.shell().contains("title='Snip'"), "{}", done.shell());
        assert_eq!(done.at("Cut").unwrap().0, "Slice");
    }
    // A computed title is not written over.
    let w = World::shell("modify(where=this.id==id.cut title=if(key.shift(), 'A', 'B'))\n");
    let done = w.done("Cut", title("Slice"));
    assert!(done.shell().contains("if(key.shift()"), "{}", done.shell());
    assert_eq!(done.at("Cut").unwrap().0, "Slice");
    // One rule that hides it differently.
    let w = World::shell("modify(where=this.id==id.cut vis=disable)\n");
    let done = w.done("Cut", Wish::Hide);
    assert_eq!(done.shell(), "modify(where=this.id==id.cut vis=hidden)\n");
}

/// The shared rule both names it and places it: no rule of its own can come after it.
#[test]
fn a_title_another_rule_gives_is_refused() {
    let w = World::shell("modify(find='cut' title='Snip' pos=1)\n");
    let why = w.refusal("Cut", title("Slice"));
    assert_eq!(
        why,
        "Can't rename it: the rule at line 1 in shell.nss gives it another title"
    );
}

#[test]
fn a_title_shows_exactly_as_typed() {
    let texts = [
        "it's",
        "say \"x\"",
        "`all` \"three\" 'kinds'",
        "A & B",
        "&& &",
        "me@home",
        "@sel.path @(1+1)",
        "50 % off %TEMP%",
        "a /* b */ c // d",
        r"C:\temp\new",
        "$var {x}",
        "Dots...",
    ];
    for text in texts {
        for file in [
            "",
            "modify(find='print' title=\"P\")\n",
            "modify(where=this.id==id.cut title='x')\n",
        ] {
            let done = World::shell(file).done("Cut", title(text));
            assert_eq!(done.at("Cut").unwrap().0, text, "{}", done.shell());
        }
    }
    let done = World::shell("").done("Cut", title("  Snip "));
    assert_eq!(done.at("Cut").unwrap().0, "Snip");
}

#[test]
fn titles_that_cannot_be() {
    let w = World::shell("");
    for (text, why) in [
        ("", "a title can't be empty"),
        ("  ", "a title can't be empty"),
        ("a\tb", "a title can't have a tab or a line break"),
        ("a\nb", "a title can't have a tab or a line break"),
        ("Cut", "that already is its title"),
    ] {
        assert_eq!(
            w.refusal("Cut", title(text)),
            format!("Can't rename it: {why}")
        );
    }
}

#[test]
fn an_entry_without_an_id_is_found_by_its_title() {
    let w = World::shell("");
    let entry = "Compressed zipped folder";
    let key = w.key(entry);
    assert!(matches!(&key, RowKey::Windows { sys_id: None, .. }));
    let done = w.done(entry, title("Zip"));
    assert_eq!(
        done.shell().trim(),
        "modify(in='send to' find='\"compressed zipped folder\"' title='Zip')"
    );
    assert_eq!(done.at(entry).unwrap().0, "Zip");
    assert_eq!(w.done(entry, Wish::Hide).at(entry), None);
}

#[test]
fn a_line_of_windows_cannot_be_changed() {
    let w = World::shell("");
    let tree = w.tree();
    let all = nodes(&tree);
    let line = all.iter().find(|(_, n)| n.kind == NodeKind::Separator);
    let key = line.unwrap().1.key().unwrap();
    for wish in [Wish::Hide, title("x")] {
        let why = w.try_key(&key, &wish).err().unwrap();
        assert!(why.ends_with("no rule can find a line"), "{why}");
    }
}

#[test]
fn showing_again_takes_the_change_away() {
    let cases = [
        (
            "item(title='a')\nmodify(where=this.id==id.cut vis=hidden)\n",
            "item(title='a')\n",
        ),
        (
            "remove(find='\"cut\"')\nitem(title='a')\n",
            "item(title='a')\n",
        ),
        (
            "modify(where=this.id==id.cut vis=vis.remove title='Snip')\n",
            "modify(where=this.id==id.cut title='Snip')\n",
        ),
        (
            "modify(where=this.id==id.cut vis=0 pos=1)\n",
            "modify(where=this.id==id.cut pos=1)\n",
        ),
    ];
    for (text, after) in cases {
        let w = World::shell(text);
        assert_eq!(at(&w.tree(), "Cut"), None);
        let done = w.done("Cut", Wish::Show);
        assert_eq!(done.shell(), after);
        assert!(done.at("Cut").is_some(), "{text}");
    }
    // It is said in the words of the form.
    let mut w = World::shell("modify(where=this.id==id.cut vis=normal title='x')\n");
    let hide = w.done("Cut", Wish::Hide);
    assert_eq!(
        describe(&w.project, &w.tree(), &hide.plan),
        "Set Visibility to hidden on the modify rule at line 1 in shell.nss"
    );
    w.project = hide.project;
    let show = w.done("Cut", Wish::Show);
    assert_eq!(
        describe(&w.project, &w.tree(), &show.plan),
        "Remove Visibility on the modify rule at line 1 in shell.nss"
    );
    // Hiding and showing again leaves the text as it was.
    let mut w = World::shell("item(title='a')\n");
    w.project = w.done("Cut", Wish::Hide).project;
    assert_eq!(w.done("Cut", Wish::Show).shell(), "item(title='a')\n");
}

#[test]
fn what_cannot_be_shown_again_says_why() {
    let cases = [
        (
            "modify(find='cut' vis=hidden)\n",
            "the rule at line 1 in shell.nss hides it, and can find other entries too",
        ),
        (
            "remove(find='\"cut\"|\"copy\"')\n",
            "the rule at line 1 in shell.nss hides it, and can find other entries too",
        ),
        (
            "modify(where=this.id==id.cut vis=if(key.shift(), 'hidden', 'normal'))\n",
            "the rule at line 1 in shell.nss works out its Visibility",
        ),
        (
            "modify(where=this.id==id.cut vis=hidden)\nremove(find='cut')\n",
            "another rule than the one at line 1 in shell.nss hides it, too",
        ),
    ];
    for (text, why) in cases {
        let w = World::shell(text);
        assert_eq!(
            w.refusal("Cut", Wish::Show),
            format!("Can't show it again: {why}")
        );
    }
    let w = World::shell("");
    assert!(w.refusal("Cut", Wish::Show).ends_with("no rule hides it"));
    // Not what is asked for something that doesn't show.
    let w = World::shell("remove(find='\"cut\"')\n");
    for wish in [Wish::Hide, title("x")] {
        assert!(w.refusal("Cut", wish).ends_with("it isn't in this menu"));
    }
}

#[test]
fn moving_is_what_dragging_does() {
    let w = World::user("File");
    let tree = w.tree();
    let all = nodes(&tree);
    let (from, n) = all.iter().find(|(_, n)| n.title == "Send to").unwrap();
    let (menu, _) = all.iter().find(|(_, n)| n.title == "Terminal").unwrap();
    let dragged = Dragged::System {
        title: n.title.clone(),
        sys_id: n.sys_id.clone(),
        modified_by: n.modified_by.clone(),
        path: from.clone(),
    };
    for index in [0, 1] {
        let target = DropTarget::Preview {
            parent: menu.clone(),
            index,
        };
        let dropped = plan_drop(&w.project, &tree, &w.env(), &dragged, &target);
        let wish = Wish::MoveTo {
            parent: menu.clone(),
            index,
        };
        let key = n.key().unwrap();
        let moved = plan_rule(&w.project, &tree, &w.env(), &key, &wish);
        assert_eq!(moved, dropped);
    }
    let (i, parent) = from.0.split_last().unwrap();
    let wish = Wish::MoveTo {
        parent: NodePath(parent.to_vec()),
        index: *i,
    };
    let why = w.refusal("Send to", wish);
    assert_eq!(why, "Can't move it: that is where it already is");
}

/// The rule goes where dragging puts it, which `rule_files` tells beforehand.
#[test]
fn the_files_are_told_beforehand() {
    let files = [
        (
            "shell.nss",
            "import 'rules.nss'\nmodify(find='\"copy\"' pos=1)\n",
        ),
        (
            "rules.nss",
            "modify(find='print' pos=2)\nmodify(find='edit' pos=1)\n",
        ),
    ];
    let w = World::of(&files);
    let told = |title: &str| -> Vec<String> {
        let files = rule_files(&w.project, &w.tree(), &w.env(), &w.key(title));
        let name = |f: &std::path::PathBuf| f.file_name().unwrap().to_string_lossy().into_owned();
        files.iter().map(name).collect()
    };
    assert_eq!(told("Cut"), ["rules.nss"]);
    let done = w.done("Cut", Wish::Hide);
    assert!(done.text("rules.nss").contains("id.cut"));
    // A new title has to come before the rule that places it, a new place after it.
    assert_eq!(told("Copy"), ["rules.nss", "shell.nss"]);
    assert!(
        w.done("Copy", title("x"))
            .text("rules.nss")
            .contains("id.copy")
    );
}

/// A submenu that is left without entries doesn't show, which is no change of its own.
#[test]
fn hiding_the_last_entry_takes_its_submenu_along() {
    let w = World::shell("modify(find='\"cut\"' menu='Mine')\nmenu(title='Mine') { }\n");
    let mine = |tree: &MenuTree| tree.root.iter().any(|n| n.title == "Mine");
    assert!(mine(&w.tree()));
    assert!(!mine(&w.done("Cut", Wish::Hide).tree));
}

#[test]
fn every_offered_change_of_the_users_menu_works() {
    let w = World::user("File");
    let tree = w.tree();
    let all = nodes(&tree);
    let windows = all.iter().filter(|(_, n)| n.origin.is_some());
    let (mut offered, mut refused) = (0, Vec::new());
    for (_, n) in windows.filter(|(_, n)| n.kind != NodeKind::Separator) {
        let key = n.key().unwrap();
        for wish in [Wish::Hide, title("X & 'Y'")] {
            let new = matches!(wish, Wish::Title(_)).then_some("*");
            match w.try_key(&key, &wish) {
                Err(why) => refused.push(format!("{}: {why}", n.title)),
                Ok(done) => {
                    offered += 1;
                    let said = describe(&w.project, &tree, &done.plan);
                    let (now, before) = (lines(&done.tree, &key, new), lines(&tree, &key, new));
                    assert_eq!(now, before, "{}: {said}", n.title);
                }
            }
        }
    }
    assert!(offered > 50 && refused.len() < 3, "{refused:#?}");
}

/// `in='*'` finds the title in every menu, whatever this situation has.
#[test]
fn a_rule_for_every_menu_is_not_edited_by_a_move() {
    let rule = "modify(find='\"cut\"' in='*' title='Snip')\n";
    let w = World::shell(rule);
    let to = Wish::MoveTo {
        parent: NodePath::default(),
        index: 0,
    };
    let done = w.done("Cut", to);
    assert!(
        matches!(done.plan, DropPlan::NewModify { .. }),
        "{}",
        done.shell()
    );
    assert!(done.shell().contains(rule.trim_end()), "{}", done.shell());
    assert_eq!(done.at("Cut").unwrap(), ("Snip".into(), vec![]));
}

/// What the config asks Windows is asked once, however many ways are tried.
#[test]
fn a_plan_asks_windows_each_question_once() {
    let w = World::shell(
        "item(title='a' vis=reg.exists('HKCU\\Software\\Example'))\n\
         item(title='b' vis=path.exists('C:\\example'))\n\
         modify(find='copy' pos=top)\n",
    );
    let (tree, key) = (w.tree(), w.key("Cut"));
    let asked = |plan: &dyn Fn()| {
        let before = w.system.calls().len();
        plan();
        w.system.calls().split_off(before)
    };
    let once = |calls: Vec<String>| {
        assert!(calls.iter().any(|c| c.contains("Example")), "{calls:?}");
        for call in &calls {
            let n = calls.iter().filter(|c| *c == call).count();
            assert_eq!(n, 1, "{call}: {calls:?}");
        }
    };
    let last = Wish::MoveTo {
        parent: NodePath::default(),
        index: usize::MAX,
    };
    for wish in [Wish::Hide, title("Snip"), last] {
        once(asked(&|| {
            plan_rule(&w.project, &tree, &w.env(), &key, &wish);
        }));
    }
    once(asked(&|| {
        rule_files(&w.project, &tree, &w.env(), &key);
    }));
}

// ---- where a rule applies ----

/// What the last rule of the entry `title` says of where it applies.
fn reach_of(w: &World, title: &str) -> Option<nss_preview::places::Reach> {
    let (tree, key) = (w.tree(), w.key(title));
    rule_reach(
        &w.project,
        &tree,
        &w.env(),
        &key,
        &tree.rules.last()?.source,
    )
}

fn on(w: &World, type_text: Option<&str>) -> Wish {
    Wish::On {
        rule: w.tree().rules.last().unwrap().source.clone(),
        on: type_text.map(str::to_string),
    }
}

/// A rule changes the entry wherever it is, which is said; and it can be told to keep to the place
/// that is looked at.
#[test]
fn a_rule_can_keep_to_one_place() {
    for (scenario, name, here, only) in [
        ("File", "Cut", "file", "only on files"),
        ("Folder", "Cut", "dir", "only on folders"),
        (
            "Desktop",
            "Refresh",
            "desktop|back.desktop",
            "only on the desktop",
        ),
        (
            "Folder background",
            "Refresh",
            "back.dir",
            "only on the background of folders",
        ),
    ] {
        const EVERYWHERE: &str = "everywhere but on the taskbar";
        let mut w = World::shell("item(title='a')\n");
        w.scenario = World::with(w.project.clone(), scenario).scenario;
        for wish in [Wish::Hide, title("Other")] {
            let mut w = World {
                _td: None,
                project: w.done(name, wish).project,
                scenario: w.scenario.clone(),
                system: FakeSystem::new(),
            };
            let before = w.project.clone();
            let all = reach_of(&w, name).unwrap();
            assert_eq!(all.now, EVERYWHERE, "{scenario}");
            assert_eq!(all.others, [(only.into(), Some(here.to_string()))]);
            let done = w.done(name, on(&w, Some(here)));
            assert!(
                done.shell().contains(&format!("type='{here}'")),
                "{}",
                done.shell()
            );
            w.project = done.project;
            let one = reach_of(&w, name).unwrap();
            assert_eq!(
                (&*one.now, one.others),
                (only, vec![(EVERYWHERE.into(), None)])
            );
            // Back again it is as it was.
            let shell = w.done(name, on(&w, None)).shell();
            let file = before.root.join("shell.nss");
            assert_eq!(shell, before.file(&file).unwrap().text.to_string());
        }
    }
}

/// What more than the `type` decides is not said to be everywhere.
#[test]
fn where_a_rule_applies_is_only_said_when_it_is_known() {
    let known = |text: &str| reach_of(&World::shell(text), "Cut").map(|r| r.now);
    let some = |text: &str| Some(text.to_string());
    assert_eq!(
        known("modify(type='file|dir' find='\"cut\"' title='x')\n"),
        some("only on files and folders")
    );
    assert_eq!(
        known("modify(type='*' find='\"cut\"' title='x')\n"),
        some("everywhere")
    );
    for text in [
        "modify(mode=single find='\"cut\"' title='x')\n",
        "menu(title='m' type='file'){ modify(find='\"cut\"' title='x') }\n",
        // It finds more than this one.
        "modify(find='cu' title='x')\n",
    ] {
        assert_eq!(known(text), None, "{text}");
    }
    // On the taskbar there is nothing to choose: a rule only applies there when it says so.
    let mut w = World::shell("item(title='a')\n");
    w.scenario = World::with(w.project.clone(), "Taskbar").scenario;
    w.scenario.windows_build = 19045;
    let tree = w.tree();
    let shown = tree
        .root
        .iter()
        .find(|n| n.origin.is_some() && n.kind == NodeKind::Item);
    let name = plain(&shown.unwrap().title);
    w.project = w.done(&name, Wish::Hide).project;
    let reach = reach_of(&w, &name).unwrap();
    assert_eq!((&*reach.now, reach.others), ("only on the taskbar", vec![]));
}

/// Shell ignores a `type` that is worked out, but someone wrote it: it is not written over.
#[test]
fn a_type_that_is_worked_out_is_left_alone() {
    let w = World::shell("modify(type=if(1,'file','dir') find='\"cut\"' title='x')\n");
    let reach = reach_of(&w, "Cut").unwrap();
    assert_eq!(reach.others, vec![], "{}", reach.now);
    for wanted in [Some("file"), None] {
        assert_eq!(
            w.refusal("Cut", on(&w, wanted)),
            "Can't change where the rule applies: its `type` is an expression, which Shell \
             ignores. Write plain text to choose places."
        );
    }
}

/// A range of the text as it was says nothing of the rule that is there now.
#[test]
fn a_rule_that_is_not_there_any_more_is_not_called_wrong() {
    let w = World::shell("modify(find='\"cut\"' title='x')\n");
    let Wish::On { mut rule, on } = on(&w, Some("file")) else {
        unreachable!()
    };
    rule.range = rowan::TextRange::new(
        rule.range.start(),
        rule.range.end() - rowan::TextSize::of('x'),
    );
    assert_eq!(
        w.refusal("Cut", Wish::On { rule, on }),
        "Can't change where the rule applies: the file changed; try again"
    );
}
