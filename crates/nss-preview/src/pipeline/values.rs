//! What the forms and lists show: evaluating one declaration or field outside a build.

use nss_eval::{Evaluator, ThisItem, Value};
use nss_model::project::Project;
use nss_model::{Entry, VarDecl, walk_entries};
use nss_syntax::{SyntaxKind, SyntaxNode};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use super::decls::collect_loc;
use super::{Flat, GlobalDecl, PreviewCtx, PreviewEnv};

/// The project's top-level variable declarations in file order, and its `loc` texts.
pub(crate) fn project_globals(project: &Project) -> (Vec<GlobalDecl>, HashMap<String, String>) {
    let mut flat: Flat = Vec::new();
    walk_entries(project, &mut |file, entry, depth| {
        if depth == 0 {
            flat.push((file.to_path_buf(), entry.clone(), depth));
        }
    });
    let decls = flat
        .iter()
        .filter_map(|(_, entry, _)| match entry {
            Entry::VarDecl(v) => Some((v.name(), v.value())),
            _ => None,
        })
        .collect();
    (decls, collect_loc(project, &flat))
}

/// Evaluates the top-level variables in file order under `env`; what is left at `deadline` is
/// undetermined.
pub(crate) fn eval_global_vars(
    decls: &[GlobalDecl],
    loc: &HashMap<String, String>,
    env: &PreviewEnv,
    deadline: Option<Instant>,
) -> Vec<(String, Value)> {
    let ctx = PreviewCtx {
        env,
        loc,
        this: RefCell::new(None),
    };
    let mut ev = Evaluator::new(&ctx);
    ev.set_overall_deadline(deadline);
    let mut out = Vec::with_capacity(decls.len());
    for (name, expr) in decls {
        let value = decl_value(&mut ev, expr.as_ref());
        ev.set_var(name, value.clone());
        out.push((name.to_lowercase(), value));
    }
    out
}

/// Evaluates one `@name` declaration with the evaluated global variables. `None` when it cannot
/// be decided (undetermined, over a cap) or gives no value.
pub(crate) fn eval_image_decl(
    node: &SyntaxNode,
    vars: &[(String, Value)],
    loc: &HashMap<String, String>,
    env: &PreviewEnv,
) -> Option<Value> {
    let ctx = PreviewCtx {
        env,
        loc,
        this: RefCell::new(None),
    };
    let mut ev = Evaluator::new(&ctx);
    for (name, value) in vars {
        ev.set_var(name, value.clone());
    }
    let out = ev.eval(node);
    (out.undetermined.is_none() && out.value != Value::Null).then_some(out.value)
}

/// The value a `$name = expr` declaration gives (`$name =` is null).
pub(super) fn var_value(ev: &mut Evaluator, v: &VarDecl) -> Value {
    decl_value(ev, v.value().as_ref())
}

/// The value of a declaration's expression (`$name =` has none and is null).
pub(super) fn decl_value(ev: &mut Evaluator, expr: Option<&SyntaxNode>) -> Value {
    expr.map_or(Value::Null, |n| ev.eval(n).value)
}

/// The `$vars` the pipeline has declared when it reaches the entry that holds `expr`: for each
/// enclosing menu, outermost first, the declarations written before the entry. Top-level
/// variables are the globals and are not included.
pub(super) fn scoped_vars(expr: &SyntaxNode) -> Vec<VarDecl> {
    let mut groups: Vec<Vec<VarDecl>> = Vec::new();
    for a in expr.ancestors() {
        if Entry::cast(a.clone()).is_none() {
            continue;
        }
        let Some(parent) = a.parent() else { continue };
        if !parent.ancestors().any(|p| p.kind() == SyntaxKind::MENU) {
            continue;
        }
        groups.push(
            parent
                .children()
                .take_while(|c| *c != a)
                .filter_map(|c| match Entry::cast(c) {
                    Some(Entry::VarDecl(v)) => Some(v),
                    _ => None,
                })
                .collect(),
        );
    }
    groups.into_iter().rev().flatten().collect()
}

/// Evaluates `expr` as the pipeline would for its entry: `globals` and the menu-scoped variables
/// declared before the entry, with `this` as given. Under the per-expression caps only.
pub(crate) fn eval_field(
    expr: &SyntaxNode,
    globals: &[(String, Value)],
    loc: &HashMap<String, String>,
    env: &PreviewEnv,
    this: Option<ThisItem>,
) -> nss_eval::Outcome {
    let ctx = PreviewCtx {
        env,
        loc,
        this: RefCell::new(this),
    };
    let mut ev = Evaluator::new(&ctx);
    for (name, value) in globals {
        ev.set_var(name, value.clone());
    }
    for v in scoped_vars(expr) {
        let value = var_value(&mut ev, &v);
        ev.set_var(&v.name(), value);
    }
    ev.eval(expr)
}
