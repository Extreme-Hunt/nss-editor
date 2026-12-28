use nss_eval::{FakeSystem, Rgba, builtin_scenarios};
use nss_model::project::Project;
use nss_model::{Entry, Root};
use nss_preview::{
    Dragged, DropPlan, DropTarget, MenuNode, MenuTree, NodePath, Placement, PreviewEnv, RuleAt,
    RuleChange, RuleItem, SourceRef, build_menu_with_budget, describe,
};
use rowan::TextSize;
use std::path::{Path, PathBuf};

const GREY: Rgba = Rgba {
    r: 100,
    g: 100,
    b: 100,
    a: 255,
};

/// `None` is no wall-clock budget, so results never depend on how fast the machine is.
fn build(project: &Project) -> MenuTree {
    with_env(|env| build_menu_with_budget(project, env, None))
}

fn plan_drop(
    project: &Project,
    tree: &MenuTree,
    dragged: &Dragged,
    target: &DropTarget,
) -> DropPlan {
    with_env(|env| nss_preview::plan_drop(project, tree, env, dragged, target))
}

fn with_env<R>(f: impl FnOnce(&PreviewEnv) -> R) -> R {
    let mut sc = builtin_scenarios()
        .into_iter()
        .find(|s| s.name == "File")
        .unwrap();
    // Shift shows "Open PowerShell window here", which modify.nss moves into Terminal.
    sc.keys.shift = true;
    let system = FakeSystem::new().with_folder("bin", r"C:\Windows\System32");
    let env = PreviewEnv {
        scenario: &sc,
        system: &system,
        theme_dark: false,
        image_colors: [GREY; 3],
    };
    f(&env)
}

fn user() -> (Project, MenuTree) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user");
    let project = Project::open(&dir).unwrap();
    let tree = build(&project);
    (project, tree)
}

/// The path of the first node titled `title`, depth first.
fn path_of(tree: &MenuTree, title: &str) -> NodePath {
    fn walk(nodes: &[MenuNode], title: &str, at: &mut Vec<usize>) -> bool {
        for (i, n) in nodes.iter().enumerate() {
            at.push(i);
            if n.title == title || walk(&n.children, title, at) {
                return true;
            }
            at.pop();
        }
        false
    }
    let mut at = Vec::new();
    assert!(walk(&tree.root, title, &mut at), "no node {title:?}");
    NodePath(at)
}

fn node<'t>(tree: &'t MenuTree, path: &NodePath) -> &'t MenuNode {
    let mut n = &tree.root[path.0[0]];
    for &i in &path.0[1..] {
        n = &n.children[i];
    }
    n
}

fn source(tree: &MenuTree, title: &str) -> SourceRef {
    node(tree, &path_of(tree, title))
        .source
        .clone()
        .unwrap_or_else(|| panic!("{title:?} has no source"))
}

fn system(tree: &MenuTree, title: &str) -> Dragged {
    let path = path_of(tree, title);
    let n = node(tree, &path);
    assert!(n.source.is_none(), "{title:?} is not a system item");
    Dragged::System {
        title: n.title.clone(),
        sys_id: n.sys_id.clone(),
        modified_by: n.modified_by.clone(),
        path,
    }
}

fn file(project: &Project, rel: &str) -> PathBuf {
    let path = rel.split('/').fold(project.root.clone(), |p, c| p.join(c));
    project.file(&path).unwrap().path.clone()
}

fn preview(tree: &MenuTree, parent: &str, index: usize) -> DropTarget {
    DropTarget::Preview {
        parent: if parent.is_empty() {
            NodePath::default()
        } else {
            path_of(tree, parent)
        },
        index,
    }
}

fn set(s: &str) -> Placement {
    Placement::Set(s.to_string())
}

fn place(menu: Placement, pos: Placement) -> RuleChange {
    RuleChange::Place { menu, pos }
}

fn refused(plan: &DropPlan) -> bool {
    matches!(plan, DropPlan::Refused(why) if why.starts_with("Can't drop here: "))
}

#[test]
fn outline_move_in_file() {
    let (project, tree) = user();
    let git_bash = source(&tree, "Git Bash");
    let terminal = file(&project, "imports/terminal.nss");
    let plan = plan_drop(
        &project,
        &tree,
        &Dragged::Entry(git_bash.clone()),
        &DropTarget::Source {
            file: terminal.clone(),
            menu_start: Some(TextSize::from(0)),
            index: 2,
        },
    );
    assert_eq!(
        plan,
        DropPlan::Move {
            from: git_bash,
            file: terminal,
            menu_start: Some(TextSize::from(0)),
            index: 2,
            menu: Placement::Keep,
            pos: Placement::Keep,
            note: None,
        }
    );
}

#[test]
fn outline_move_with_menu_prop_notes() {
    let td = tempfile::tempdir().unwrap();
    let text = "item(title='a' menu='x')\nitem(title='b')\n";
    std::fs::write(td.path().join("shell.nss"), text).unwrap();
    let project = Project::open(td.path()).unwrap();
    let tree = build(&project);
    let shell = file(&project, "shell.nss");
    let first = Root::parse(text).0.entries().next().unwrap();
    let a = SourceRef {
        file: shell.clone(),
        range: first.syntax().text_range(),
    };
    let plan = plan_drop(
        &project,
        &tree,
        &Dragged::Entry(a.clone()),
        &DropTarget::Source {
            file: shell.clone(),
            menu_start: None,
            index: 2,
        },
    );
    let DropPlan::Move { from, note, .. } = &plan else {
        panic!("{plan:?}")
    };
    assert_eq!(from, &a);
    assert!(
        note.as_deref()
            .is_some_and(|n| n.contains("from Parent menu and Place")),
        "{note:?}"
    );

    // `pos=` counts too: "Open with VS Code" into the Terminal menu (another file).
    let (project, tree) = user();
    let plan = plan_drop(
        &project,
        &tree,
        &Dragged::Entry(source(&tree, "Open with VS Code")),
        &DropTarget::Source {
            file: file(&project, "imports/terminal.nss"),
            menu_start: Some(TextSize::from(0)),
            index: 0,
        },
    );
    assert!(
        matches!(&plan, DropPlan::Move { note: Some(_), .. }),
        "{plan:?}"
    );
}

#[test]
fn preview_reorder_user_items_moves_source() {
    let (project, tree) = user();
    // Git Bash to the top of Terminal: next to Command Prompt, same container.
    let plan = plan_drop(
        &project,
        &tree,
        &Dragged::Entry(source(&tree, "Git Bash")),
        &preview(&tree, "Terminal", 0),
    );
    // Terminal's body: two variables, then the items; Command Prompt is entry 2.
    assert_eq!(
        plan,
        DropPlan::Move {
            from: source(&tree, "Git Bash"),
            file: file(&project, "imports/terminal.nss"),
            menu_start: Some(TextSize::from(0)),
            index: 2,
            menu: Placement::Keep,
            pos: Placement::Keep,
            note: None,
        }
    );

    // Terminal to just before "Go To": a move into goto.nss's root.
    let go_to = path_of(&tree, "Go To").0[0];
    let plan = plan_drop(
        &project,
        &tree,
        &Dragged::Entry(source(&tree, "Terminal")),
        &DropTarget::Preview {
            parent: NodePath::default(),
            index: go_to,
        },
    );
    assert_eq!(
        plan,
        DropPlan::Move {
            from: source(&tree, "Terminal"),
            file: file(&project, "imports/goto.nss"),
            menu_start: None,
            index: 0,
            menu: Placement::Keep,
            pos: Placement::Keep,
            note: None,
        }
    );

    // Past the last child, a source neighbour is moved after.
    let attrs = node(&tree, &path_of(&tree, "Attributes"));
    let plan = plan_drop(
        &project,
        &tree,
        &Dragged::Entry(source(&tree, "Take ownership")),
        &preview(&tree, "Attributes", attrs.children.len()),
    );
    assert_eq!(
        plan,
        DropPlan::Move {
            from: source(&tree, "Take ownership"),
            file: file(&project, "imports/file-manage.nss"),
            menu_start: Some(source(&tree, "Attributes").range.start()),
            index: 5,
            menu: Placement::Keep,
            pos: Placement::Keep,
            note: None,
        }
    );
}

#[test]
fn preview_placement_edits() {
    let (project, tree) = user();
    let planned = |title: &str, parent: &str, index: usize| {
        let dragged = Dragged::Entry(source(&tree, title));
        plan_drop(&project, &tree, &dragged, &preview(&tree, parent, index))
    };
    // Written at the root of its file: menu= takes the whole path.
    let placed = |menu: &str, pos: &str, of: &str| DropPlan::SetPlacement {
        entry: source(&tree, of),
        menu: set(menu),
        pos: set(pos),
    };
    assert_eq!(
        planned("Go To", "Open with", 0),
        placed("Open with", "top", "Go To")
    );
    assert_eq!(
        planned("Open with VS Code", "Send to", 0),
        placed("More options/Send to", "top", "Open with VS Code")
    );
    // Not a menu that a rule moves Windows items to: they would lose it.
    assert!(refused(&planned("File manage", "Open with", 0)));
    // Written in a menu's body: Shell only reads menu= there once that menu was opened, so the
    // entry itself moves, to its file's root after the Terminal menu, and pos= says where.
    assert_eq!(
        planned("Git Bash", "", 1),
        DropPlan::Move {
            from: source(&tree, "Git Bash"),
            file: file(&project, "imports/terminal.nss"),
            menu_start: None,
            index: 1,
            menu: Placement::Keep,
            pos: set("1"),
            note: None,
        }
    );
    // Within its own menu it needs no menu=.
    let after_system = node(&tree, &path_of(&tree, "Terminal")).children.len();
    let plan = planned("Command Prompt", "Terminal", after_system);
    assert!(
        matches!(
            &plan,
            DropPlan::SetPlacement {
                menu: Placement::Keep,
                ..
            }
        ),
        "{plan:?}"
    );
}

#[test]
fn system_item_new_modify_goes_to_modify_nss() {
    let (project, tree) = user();
    let plan = plan_drop(
        &project,
        &tree,
        &system(&tree, "Open"),
        &preview(&tree, "", 3),
    );
    let DropPlan::NewModify {
        at,
        filter,
        change: RuleChange::Place { menu, pos },
    } = &plan
    else {
        panic!("{plan:?}")
    };
    assert_eq!(at, &RuleAt::End(file(&project, "imports/modify.nss")));
    assert_eq!(filter.item, RuleItem::Id("open".into()));
    assert_eq!((filter.taskbar, &filter.within), (false, &None));
    assert_eq!((menu, pos), (&Placement::Keep, &set("2")));

    // "Send to" is moved by a rule shared with seven other items: editing it would move them
    // all, and a later rule can't reach it any more.
    let plan = plan_drop(
        &project,
        &tree,
        &system(&tree, "Send to"),
        &preview(&tree, "Terminal", 0),
    );
    assert!(
        matches!(&plan, DropPlan::NewModify { at: RuleAt::Before(r), .. }
            if r.file.ends_with("imports/modify.nss")),
        "{plan:?}"
    );

    // No modify rules anywhere: shell.nss.
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), "item(title='a')\n").unwrap();
    let project = Project::open(td.path()).unwrap();
    let tree = build(&project);
    let plan = plan_drop(
        &project,
        &tree,
        &system(&tree, "Open"),
        &preview(&tree, "", 3),
    );
    let DropPlan::NewModify { at, .. } = &plan else {
        panic!("{plan:?}")
    };
    assert_eq!(at.file(), file(&project, "shell.nss"));
}

#[test]
fn system_item_with_rule_edits_rule() {
    let (project, tree) = user();
    let dragged = system(&tree, "Copy as path");
    let Dragged::System { modified_by, .. } = &dragged else {
        unreachable!()
    };
    let rule = modified_by.last().unwrap().clone();
    assert!(rule.file.ends_with("imports/modify.nss"));
    let plan = plan_drop(&project, &tree, &dragged, &preview(&tree, "Terminal", 1));
    assert_eq!(
        plan,
        DropPlan::EditRule {
            rule: rule.clone(),
            change: place(set("Terminal"), set("1")),
        }
    );
    let plan = plan_drop(&project, &tree, &dragged, &preview(&tree, "", 0));
    assert_eq!(
        plan,
        DropPlan::EditRule {
            rule,
            change: place(Placement::Remove, set("top")),
        }
    );
}

/// It finds the title in every menu, so it is not this item's own.
#[test]
fn system_item_with_a_rule_for_every_menu_gets_its_own() {
    let td = tempfile::tempdir().unwrap();
    let text = "modify(find='\"cut\"' in='*' title='Snip')\n";
    std::fs::write(td.path().join("shell.nss"), text).unwrap();
    let project = Project::open(td.path()).unwrap();
    let tree = build(&project);
    let dragged = system(&tree, "Snip");
    let plan = plan_drop(&project, &tree, &dragged, &preview(&tree, "", 0));
    assert!(matches!(plan, DropPlan::NewModify { .. }), "{plan:?}");
}

#[test]
fn refusals() {
    let (project, tree) = user();
    let file_manage = source(&tree, "File manage");
    let copy_path = source(&tree, "Copy path");

    // A menu into itself or its descendants, from the preview and the outline.
    for parent in ["File manage", "Copy path"] {
        let plan = plan_drop(
            &project,
            &tree,
            &Dragged::Entry(file_manage.clone()),
            &preview(&tree, parent, 0),
        );
        assert!(refused(&plan), "{parent}: {plan:?}");
    }
    let plan = plan_drop(
        &project,
        &tree,
        &Dragged::Entry(file_manage.clone()),
        &DropTarget::Source {
            file: file_manage.file.clone(),
            menu_start: Some(copy_path.range.start()),
            index: 0,
        },
    );
    assert!(refused(&plan), "{plan:?}");
    let plan = plan_drop(
        &project,
        &tree,
        &system(&tree, "Send to"),
        &preview(&tree, "Send to", 0),
    );
    assert!(refused(&plan), "{plan:?}");

    // An @image declaration into a menu body.
    let images = file(&project, "imports/images.nss");
    let text = &project.file(&images).unwrap().text;
    let decl = Root::parse(text)
        .0
        .entries()
        .find(|e| matches!(e, Entry::ImageDecl(_)))
        .unwrap();
    let image = SourceRef {
        file: images,
        range: decl.syntax().text_range(),
    };
    let plan = plan_drop(
        &project,
        &tree,
        &Dragged::Entry(image.clone()),
        &DropTarget::Source {
            file: file(&project, "imports/terminal.nss"),
            menu_start: Some(TextSize::from(0)),
            index: 0,
        },
    );
    assert!(refused(&plan), "{plan:?}");
    let plan = plan_drop(
        &project,
        &tree,
        &Dragged::Entry(image),
        &preview(&tree, "Terminal", 0),
    );
    assert!(refused(&plan), "{plan:?}");

    // Its own slot: Git Bash is entry 6 of Terminal's body and child 3 in the preview.
    let git_bash = Dragged::Entry(source(&tree, "Git Bash"));
    for index in [6, 7] {
        let plan = plan_drop(
            &project,
            &tree,
            &git_bash,
            &DropTarget::Source {
                file: file(&project, "imports/terminal.nss"),
                menu_start: Some(TextSize::from(0)),
                index,
            },
        );
        assert!(refused(&plan), "{index}: {plan:?}");
    }
    for index in [3, 4] {
        let plan = plan_drop(
            &project,
            &tree,
            &git_bash,
            &preview(&tree, "Terminal", index),
        );
        assert!(refused(&plan), "{index}: {plan:?}");
    }
    for index in [5, 6] {
        let plan = plan_drop(
            &project,
            &tree,
            &system(&tree, "Send to"),
            &preview(&tree, "More options", index),
        );
        assert!(refused(&plan), "{index}: {plan:?}");
    }

    // A system item without a title.
    let blank = Dragged::System {
        title: " & ".into(),
        sys_id: None,
        modified_by: Vec::new(),
        path: NodePath(vec![0]),
    };
    assert!(refused(&plan_drop(
        &project,
        &tree,
        &blank,
        &preview(&tree, "", 0)
    )));

    // Into an item, and a system item into the outline.
    assert!(refused(&plan_drop(
        &project,
        &tree,
        &git_bash,
        &preview(&tree, "Command Prompt", 0)
    )));
    assert!(refused(&plan_drop(
        &project,
        &tree,
        &system(&tree, "Send to"),
        &DropTarget::Source {
            file: file(&project, "shell.nss"),
            menu_start: None,
            index: 0,
        }
    )));
}

#[test]
fn describe_names_the_rule() {
    let (project, tree) = user();
    let plans = [
        (
            plan_drop(
                &project,
                &tree,
                &Dragged::Entry(source(&tree, "Git Bash")),
                &preview(&tree, "Terminal", 0),
            ),
            vec!["Git Bash", "Command Prompt", "imports/terminal.nss"],
        ),
        (
            plan_drop(
                &project,
                &tree,
                &Dragged::Entry(source(&tree, "Open with VS Code")),
                &DropTarget::Source {
                    file: file(&project, "imports/terminal.nss"),
                    menu_start: Some(TextSize::from(0)),
                    index: 0,
                },
            ),
            vec![
                "Open with VS Code",
                "imports/terminal.nss",
                "from Parent menu and Place",
            ],
        ),
        (
            plan_drop(
                &project,
                &tree,
                &Dragged::Entry(source(&tree, "Go To")),
                &preview(&tree, "Open with", 1),
            ),
            vec![
                "Set Parent menu to 'Open with' and Place to 1",
                "Go To",
                "imports/goto.nss",
            ],
        ),
        (
            plan_drop(
                &project,
                &tree,
                &system(&tree, "Copy as path"),
                &preview(&tree, "", 0),
            ),
            vec![
                "Remove Parent menu and set Place to top",
                "modify",
                "imports/modify.nss",
            ],
        ),
        (
            plan_drop(
                &project,
                &tree,
                &system(&tree, "Send to"),
                &preview(&tree, "Terminal", 0),
            ),
            vec![
                "modify(where=this.id==id.send_to",
                "menu=\"Terminal\"",
                "before the rule at line 18",
                "imports/modify.nss",
            ],
        ),
        (
            plan_drop(
                &project,
                &tree,
                &Dragged::Entry(source(&tree, "File manage")),
                &preview(&tree, "File manage", 0),
            ),
            vec!["Can't drop here: "],
        ),
    ];
    let mut kinds: Vec<_> = plans
        .iter()
        .map(|(p, _)| {
            format!("{p:?}")
                .split([' ', '('])
                .next()
                .unwrap()
                .to_string()
        })
        .collect();
    kinds.dedup();
    assert_eq!(
        kinds,
        ["Move", "SetPlacement", "EditRule", "NewModify", "Refused"]
    );
    for (plan, needles) in &plans {
        let text = describe(&project, &tree, plan);
        assert!(!text.is_empty());
        assert!(!text.contains('\\'), "paths are shown with '/': {text}");
        for n in needles {
            assert!(text.contains(n), "{n:?} not in {text:?}");
        }
    }
}

/// Menu A holds menu B, which `menu=` shows inside Target instead.
const NESTED: &str = "menu(title='A'){\n\tmenu(title='B' menu='Target'){\n\t\titem(title='x')\n\t}\n\titem(title='y')\n}\nmenu(title='Target'){\n\titem(title='z')\n}\n";

#[test]
fn nested_menu_with_menu_prop() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), NESTED).unwrap();
    let project = Project::open(td.path()).unwrap();
    let tree = build(&project);
    let b = path_of(&tree, "B");
    assert_eq!(node(&tree, &NodePath(b.0[..1].to_vec())).title, "Target");

    // A into B (its own descendant, shown elsewhere), at every slot.
    let a = Dragged::Entry(source(&tree, "A"));
    for index in 0..=1 {
        let plan = plan_drop(
            &project,
            &tree,
            &a,
            &DropTarget::Preview {
                parent: b.clone(),
                index,
            },
        );
        assert!(refused(&plan), "{index}: {plan:?}");
    }

    // B to the root: it moves out of A's body, after A, and loses the menu= that kept it away.
    let b_src = source(&tree, "B");
    let plan = plan_drop(
        &project,
        &tree,
        &Dragged::Entry(b_src.clone()),
        &preview(&tree, "", 0),
    );
    assert_eq!(
        plan,
        DropPlan::Move {
            from: b_src,
            file: file(&project, "shell.nss"),
            menu_start: None,
            index: 1,
            menu: Placement::Remove,
            pos: set("top"),
            note: None,
        }
    );
}
