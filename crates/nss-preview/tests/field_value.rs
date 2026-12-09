use nss_eval::{FakeSystem, Rgba, Scenario, System, Value, builtin_scenarios};
use nss_model::project::Project;
use nss_model::{AstNode, Entry, PropValue, Root};
use nss_preview::{
    FieldValue, MenuNode, MenuTree, PreviewEnv, SourceRef, build_menu_with_budget, field_value,
};
use std::cell::Cell;
use std::path::Path;

const GREY: Rgba = Rgba {
    r: 100,
    g: 100,
    b: 100,
    a: 255,
};

/// A system that counts every query it is asked.
struct Counting {
    inner: FakeSystem,
    calls: Cell<usize>,
}

impl Counting {
    fn new() -> Counting {
        Counting {
            inner: FakeSystem::new().with_folder("bin", r"C:\Windows\System32"),
            calls: Cell::new(0),
        }
    }
    fn bump(&self) {
        self.calls.set(self.calls.get() + 1);
    }
}

impl System for Counting {
    fn path_exists(&self, p: &str) -> bool {
        self.bump();
        self.inner.path_exists(p)
    }
    fn is_dir(&self, p: &str) -> bool {
        self.bump();
        self.inner.is_dir(p)
    }
    fn attributes(&self, p: &str) -> Option<u32> {
        self.bump();
        self.inner.attributes(p)
    }
    fn package_path(&self, name: &str) -> Option<String> {
        self.bump();
        self.inner.package_path(name)
    }
    fn reg_get(&self, key: &str, value: &str) -> Option<Value> {
        self.bump();
        self.inner.reg_get(key, value)
    }
    fn font_exists(&self, family: &str) -> bool {
        self.bump();
        self.inner.font_exists(family)
    }
    fn env(&self, name: &str) -> Option<String> {
        self.bump();
        self.inner.env(name)
    }
    fn known_folder(&self, name: &str) -> Option<String> {
        self.bump();
        self.inner.known_folder(name)
    }
    fn which(&self, name: &str) -> Option<String> {
        self.bump();
        self.inner.which(name)
    }
}

fn scenario(name: &str) -> Scenario {
    builtin_scenarios()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap()
}

fn env<'a>(sc: &'a Scenario, system: &'a dyn System) -> PreviewEnv<'a> {
    PreviewEnv {
        scenario: sc,
        system,
        theme_dark: false,
        image_colors: [GREY; 3],
    }
}

fn user_project() -> Project {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user");
    Project::open(&dir).unwrap()
}

fn tmp_project(shell: &str) -> (tempfile::TempDir, Project) {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), shell).unwrap();
    let project = Project::open(td.path()).unwrap();
    (td, project)
}

fn find<'t>(nodes: &'t [MenuNode], title: &str) -> Option<&'t MenuNode> {
    nodes.iter().find_map(|n| {
        if n.source.is_some() && n.title == title {
            Some(n)
        } else {
            find(&n.children, title)
        }
    })
}

/// The value node of property `name` of the entry at `source`, parsed from the project's text.
fn prop_expr(project: &Project, source: &SourceRef, name: &str) -> nss_syntax::SyntaxNode {
    fn walk(n: &nss_syntax::SyntaxNode, start: rowan::TextSize) -> Option<Entry> {
        for c in n.children() {
            if let Some(e) = Entry::cast(c.clone())
                && c.text_range().start() == start
            {
                return Some(e);
            }
            if let Some(e) = walk(&c, start) {
                return Some(e);
            }
        }
        None
    }
    let file = project.file(&source.file).unwrap();
    let root = Root::parse(&file.text).0;
    let entry = walk(root.syntax(), source.range.start()).unwrap();
    match entry.prop(name).unwrap().value() {
        PropValue::Expr(n) => n,
        _ => panic!("no expression"),
    }
}

#[test]
fn recorded_where_is_reused() {
    let project = user_project();
    let sc = scenario("File");
    let system = Counting::new();
    let env = env(&sc, &system);
    let tree = build_menu_with_budget(&project, &env, None);
    let menu = find(&tree.root, "File manage").expect("menu shown");
    let source = menu.source.clone().unwrap();
    assert!(source.file.ends_with("file-manage.nss"), "{source:?}");
    let expr = prop_expr(&project, &source, "where");
    let before = system.calls.get();
    let got = field_value(&tree, &env, &source, "where", &expr);
    assert_eq!(got, FieldValue::Yes);
    assert_eq!(system.calls.get(), before, "no new evaluation");
}

#[test]
fn cmd_is_evaluated() {
    let project = user_project();
    let sc = scenario("File");
    let system = Counting::new();
    let env = env(&sc, &system);
    let tree = build_menu_with_budget(&project, &env, None);
    let node = find(&tree.root, "Powershell Core").expect("terminal item shown");
    let source = node.source.clone().unwrap();
    let expr = prop_expr(&project, &source, "cmd");
    assert_eq!(
        field_value(&tree, &env, &source, "cmd", &expr),
        FieldValue::Text("pwsh.exe".into())
    );
    let expr = prop_expr(&project, &source, "args");
    match field_value(&tree, &env, &source, "args", &expr) {
        FieldValue::Text(t) => assert!(t.starts_with("-noexit"), "{t}"),
        other => panic!("{other:?}"),
    }
    // `admin=has_admin` reads `$has_admin`, declared inside the enclosing menu.
    let expr = prop_expr(&project, &source, "admin");
    let got = field_value(&tree, &env, &source, "admin", &expr);
    assert!(matches!(got, FieldValue::Yes | FieldValue::No), "{got:?}");
}

fn single(shell: &str) -> (tempfile::TempDir, Project, MenuTree, Scenario) {
    let (td, project) = tmp_project(shell);
    let sc = scenario("File");
    let tree = {
        let system = FakeSystem::new();
        build_menu_with_budget(&project, &env(&sc, &system), None)
    };
    (td, project, tree, sc)
}

#[test]
fn side_effect_field() {
    let (_td, project, tree, sc) = single("item(title='x' cmd=command.copy(sel.path))\n");
    let system = FakeSystem::new();
    let env = env(&sc, &system);
    let source = find(&tree.root, "x").unwrap().source.clone().unwrap();
    let expr = prop_expr(&project, &source, "cmd");
    assert_eq!(
        field_value(&tree, &env, &source, "cmd", &expr),
        FieldValue::SideEffect
    );
}

#[test]
fn unknown_fn() {
    let (_td, project, tree, sc) = single("item(title='x' cmd=nope.fn())\n");
    let system = FakeSystem::new();
    let env = env(&sc, &system);
    let source = find(&tree.root, "x").unwrap().source.clone().unwrap();
    let expr = prop_expr(&project, &source, "cmd");
    match field_value(&tree, &env, &source, "cmd", &expr) {
        FieldValue::CantEvaluate(r) => assert!(r.contains("unknown"), "{r}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn recorded_value_is_returned_without_evaluating() {
    // `where` asks the System and is false, so the entry is hidden with `✗` recorded.
    let (_td, project) = tmp_project(
        "item(title='gone' where=package.exists('nope'))\nitem(title='other' where=true)\n",
    );
    let sc = scenario("File");
    let system = Counting::new();
    let env = env(&sc, &system);
    let tree = build_menu_with_budget(&project, &env, None);
    let built = system.calls.get();
    assert!(built > 0, "building asks the system");
    let source = tree
        .hidden
        .iter()
        .find(|h| h.title == "gone")
        .unwrap()
        .source
        .clone();
    let own = prop_expr(&project, &source, "where");
    assert_eq!(
        field_value(&tree, &env, &source, "where", &own),
        FieldValue::No
    );
    // A different expression that would evaluate to Yes: the recorded answer wins.
    let other = find(&tree.root, "other").unwrap().source.clone().unwrap();
    let yes = prop_expr(&project, &other, "where");
    assert_eq!(
        field_value(&tree, &env, &source, "where", &yes),
        FieldValue::No
    );
    assert_eq!(system.calls.get(), built, "no new system queries");
}

#[test]
fn scoped_variables_resolve_as_the_pipeline_does() {
    let (_td, project, tree, sc) = single(
        "menu(title='M') {\n\
         \t$a = 'outer'\n\
         \t$b = 'one'\n\
         \tmenu(title='Inner') {\n\
         \t\t$b = 'two'\n\
         \t\titem(title=a+b)\n\
         \t\titem(title=b+a)\n\
         \t}\n\
         \titem(title=b)\n\
         }\n",
    );
    let system = FakeSystem::new();
    let env = env(&sc, &system);
    for want in ["outertwo", "twoouter", "one"] {
        let node = find(&tree.root, want).unwrap_or_else(|| panic!("{want} not built"));
        let source = node.source.clone().unwrap();
        let expr = prop_expr(&project, &source, "title");
        assert_eq!(
            field_value(&tree, &env, &source, "title", &expr),
            FieldValue::Text(want.into())
        );
    }
}
