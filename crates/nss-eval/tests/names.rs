//! The table of built-in names against the evaluator and the language reference.

use std::collections::{BTreeSet, HashMap};

use nss_eval::{
    Context, EvalError, Evaluator, FakeSystem, Rgba, ScenarioCtx, Value, builtin_names,
    builtin_scenarios, call_builtin,
};

/// Every word in the evaluator's source and in the reference: any name it could know.
fn words() -> BTreeSet<String> {
    let texts = [
        include_str!("../src/builtins.rs"),
        include_str!("../src/ctx.rs"),
        include_str!("../../../docs/reference/nss-language.md"),
    ];
    texts
        .iter()
        .flat_map(|t| t.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')))
        .filter(|w| w.starts_with(|c: char| c.is_ascii_lowercase()))
        .map(str::to_string)
        .collect()
}

fn listed(parent: &str, name: &str) -> bool {
    builtin_names()
        .iter()
        .any(|b| b.parent == parent && b.name == name)
}

fn with_ctx(test: impl FnOnce(&ScenarioCtx)) {
    let system = FakeSystem::new();
    let scenarios = builtin_scenarios();
    let loc = HashMap::new();
    let black = Rgba {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    let ctx = ScenarioCtx {
        scenario: &scenarios[0],
        system: &system,
        this: None,
        loc: &loc,
        theme_dark: false,
        image_colors: [black; 3],
    };
    test(&ctx);
}

/// Whether the context knows `parts`, as a member or a function.
fn known(ctx: &ScenarioCtx, parts: &[String]) -> bool {
    let mut ev = Evaluator::new(ctx);
    let args = [Value::Number(1.0), Value::Number(1.0)];
    let knows = |r: Result<Value, EvalError>| match r {
        Err(EvalError::Undetermined(why)) => {
            !why.starts_with("unknown:") && !why.starts_with("system query:")
        }
        _ => true,
    };
    knows(ctx.member(&mut ev, parts)) || knows(ctx.call(&mut ev, parts, &args))
}

#[test]
fn every_pure_builtin_is_listed() {
    with_ctx(|ctx| {
        let mut missing = Vec::new();
        for word in words() {
            for parent in ["", "str", "path", "regex", "color", "image"] {
                let mut parts = vec![parent.to_string(), word.clone()];
                parts.retain(|p| !p.is_empty());
                let mut ev = Evaluator::new(ctx);
                if call_builtin(&mut ev, &parts, &[]).is_some() && !listed(parent, &word) {
                    missing.push(parts.join("."));
                }
            }
        }
        assert!(missing.is_empty(), "not in the table: {missing:?}");
    });
}

#[test]
fn every_member_of_the_scenario_is_listed() {
    with_ctx(|ctx| {
        let mut missing = Vec::new();
        for word in words() {
            for parent in [
                "sel", "sel.path", "sel.file", "window", "process", "sys", "sys.ver", "user",
                "app", "theme", "effect",
            ] {
                let mut parts: Vec<String> = parent.split('.').map(str::to_string).collect();
                parts.push(word.clone());
                if known(ctx, &parts) && !listed(parent, &word) {
                    missing.push(parts.join("."));
                }
            }
        }
        // `.len` works on any text.
        missing.retain(|m| !m.ends_with(".len") && !m.ends_with(".length"));
        assert!(missing.is_empty(), "not in the table: {missing:?}");
    });
}

/// Nothing is made up: the evaluator or the reference knows each name.
#[test]
fn every_listed_name_exists() {
    let reference = words();
    let mut made_up = Vec::new();
    for b in builtin_names() {
        let generated = matches!(b.parent, "id" | "icon" | "title" | "color");
        if !generated && !reference.contains(b.name) {
            made_up.push(format!("{}.{}", b.parent, b.name));
        }
        assert!(!b.detail.is_empty(), "{}", b.name);
        // A parent can be reached: it is a name itself.
        if !b.parent.is_empty() {
            let (up, name) = b.parent.rsplit_once('.').unwrap_or(("", b.parent));
            assert!(listed(up, name), "{} is not listed", b.parent);
        }
    }
    assert!(made_up.is_empty(), "{made_up:?}");
    let unique: BTreeSet<_> = builtin_names().iter().map(|b| (b.parent, b.name)).collect();
    assert_eq!(
        unique.len(),
        builtin_names().len(),
        "a name is listed twice"
    );
}
