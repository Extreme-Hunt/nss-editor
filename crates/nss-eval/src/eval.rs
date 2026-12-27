//! The expression evaluator: a recursive walk over the CST with step, time and depth caps.

use crate::interp::interpolate;
use crate::value::{Rgba, Value};
use nss_model::{LiteralValue, literal_value};
use nss_syntax::{SyntaxKind, SyntaxNode, SyntaxToken, parse_expression};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const MAX_STEPS: u32 = 100_000;
pub const TIME_LIMIT: Duration = Duration::from_millis(50);
pub const MAX_DEPTH: u32 = 128;
pub(crate) const MAX_STRING_BYTES: usize = 1 << 20;
/// Bytes of values one evaluation may build, clone or search through (see `cost`). It bounds the
/// work of a single built-in as well as the memory held while it runs.
const MAX_BYTES: u64 = 32 << 20;
/// Bytes of values that may live in variables, which outlast the evaluation that set them.
const MAX_VAR_BYTES: u64 = 4 << 20;
/// Bytes of the value an evaluation may give its caller.
const MAX_RESULT_BYTES: u64 = 2 << 20;
/// How deep arrays (and icon arguments) may nest: `cost`, `to_text` and dropping recurse.
const MAX_NESTING: usize = 64;
/// The longest text `eval()` parses: parsing cannot be interrupted.
const MAX_EVAL_TEXT: usize = 64 << 10;
/// The deadline is also checked after this many charged bytes.
const DEADLINE_BYTES: u64 = 64 << 10;
/// The deadline is checked every this many steps.
const DEADLINE_STRIDE: u32 = 64;
/// Starts the text `indexof` gives: `indexof:<offset>:<title>`. Only `pos` can use it.
pub(crate) const INDEXOF_TAG: &str = "indexof:";
const LIMIT_REASON: &str = "evaluation limit";
const BUDGET_REASON: &str = "preview time budget";

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub value: Value,
    pub undetermined: Option<String>,
    pub side_effect: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvalError {
    Undetermined(String),
    Limit,
}

fn undetermined<T>(reason: impl Into<String>) -> Result<T, EvalError> {
    Err(EvalError::Undetermined(reason.into()))
}

/// Resolves the names the language core does not know (namespaces and their functions).
/// `name` holds lowercased segments, e.g. `["sel", "file", "ext"]`.
pub trait Context {
    fn call(&self, ev: &mut Evaluator, name: &[String], args: &[Value])
    -> Result<Value, EvalError>;
    /// A dotted name without arguments.
    fn member(&self, ev: &mut Evaluator, name: &[String]) -> Result<Value, EvalError>;
}

/// A clone goes on by itself: what it evaluates changes nothing in the original.
#[derive(Clone)]
pub struct Evaluator<'c> {
    ctx: &'c dyn Context,
    vars: HashMap<String, Var>,
    /// The bytes all of `vars` hold.
    var_bytes: u64,
    /// The time source; tests replace it.
    clock: &'c dyn Fn() -> Instant,
    steps: u32,
    depth: u32,
    deadline: Instant,
    /// A deadline shared by every evaluation (see [`Evaluator::set_overall_deadline`]).
    overall: Option<Instant>,
    side_effect: bool,
    /// Bytes still available to this evaluation, and those charged since the last deadline check.
    budget: u64,
    unchecked: u64,
    /// True while an outermost `eval` is running; re-entrant calls keep its caps.
    running: bool,
    /// Assignment counter.
    generation: u64,
    /// State of the deterministic `random` generator (see `builtins::random`).
    rng: u64,
}

#[derive(Clone)]
struct Var {
    value: Value,
    bytes: u64,
    /// The assignment counter at its latest assignment.
    generation: u64,
}

const CONSTANT_WORDS: &[&str] = &[
    "auto",
    "none",
    "default",
    "inherit",
    "parent",
    "top",
    "bottom",
    "before",
    "after",
    "both",
    "hidden",
    "remove",
    "disable",
    "disabled",
    "enable",
    "enabled",
    "normal",
    "show",
    "visible",
    "minimized",
    "maximized",
    "static",
    "label",
];

/// Shell's namespaces and other names a variable cannot be read by without `$`: `$path = 1` is
/// `$path`, as a bare `path` is the namespace.
const NAMESPACES: &[&str] = &[
    "app",
    "appx",
    "clipboard",
    "cmd",
    "color",
    "command",
    "effect",
    "font",
    "icon",
    "id",
    "image",
    "img",
    "ini",
    "input",
    "io",
    "key",
    "keys",
    "loc",
    "mode",
    "msg",
    "package",
    "path",
    "pos",
    "process",
    "reg",
    "regex",
    "sel",
    "sep",
    "str",
    "svg",
    "sys",
    "system",
    "theme",
    "this",
    "tip",
    "title",
    "type",
    "user",
    "uwp",
    "view",
    "vis",
    "window",
    "wnd",
];

fn constant(word: &str) -> Option<Value> {
    match word {
        "true" | "yes" | "ok" => Some(Value::Bool(true)),
        "false" | "no" => Some(Value::Bool(false)),
        "null" | "nil" => Some(Value::Null),
        w if CONSTANT_WORDS.contains(&w) => Some(Value::Str(w.to_string())),
        _ => None,
    }
}

/// The namespaces whose members are the same whatever is right-clicked.
const FIXED_NAMESPACES: &[&str] = &["id", "loc", "pos", "sep", "title", "vis"];

/// Whether `expr` comes to the same value at every right-click, as far as its text tells. `var`:
/// whether a variable does.
pub fn is_fixed(expr: &SyntaxNode, var: &dyn Fn(&str) -> bool) -> bool {
    match expr.kind() {
        SyntaxKind::LITERAL => literal_value(expr).is_some(),
        SyntaxKind::PAREN_EXPR
        | SyntaxKind::PREFIX_EXPR
        | SyntaxKind::BIN_EXPR
        | SyntaxKind::TERNARY_EXPR
        | SyntaxKind::ARRAY_EXPR => expr.children().all(|n| is_fixed(&n, var)),
        SyntaxKind::NAME_REF => {
            let (sigil, parts) = name_parts(expr);
            match &parts[..] {
                [name] if sigil == Some(SyntaxKind::DOLLAR) => var(name),
                [name] => constant(name).is_some() || (!NAMESPACES.contains(&&**name) && var(name)),
                [first, name] if first == "var" => var(name),
                [first, ..] => sigil.is_none() && FIXED_NAMESPACES.contains(&&**first),
                [] => false,
            }
        }
        _ => false,
    }
}

/// The variables that expressions in `node` set.
pub fn assigned_vars(node: &SyntaxNode) -> impl Iterator<Item = String> {
    node.descendants().filter_map(|n| match n.kind() {
        SyntaxKind::ASSIGN_EXPR => assign_target(&n.first_child()?),
        SyntaxKind::CALL_EXPR => {
            let mut parts = n.children();
            (lazy_name(&parts.next()?)? == "foreach").then_some(())?;
            name_parts(&parts.next()?.first_child()?).1.pop()
        }
        _ => None,
    })
}

fn is_trivia(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::WHITESPACE | SyntaxKind::LINE_COMMENT | SyntaxKind::BLOCK_COMMENT
    )
}

/// The direct non-trivia tokens of a node.
fn tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| !is_trivia(t.kind()))
}

fn children(node: &SyntaxNode) -> Vec<SyntaxNode> {
    node.children().collect()
}

/// `(sigil, lowercased segments)` of a `NAME_REF`.
fn name_parts(node: &SyntaxNode) -> (Option<SyntaxKind>, Vec<String>) {
    let mut sigil = None;
    let mut parts = Vec::new();
    for t in tokens(node) {
        match t.kind() {
            SyntaxKind::DOLLAR | SyntaxKind::AT => sigil = Some(t.kind()),
            SyntaxKind::IDENT => parts.push(t.text().to_lowercase()),
            _ => {}
        }
    }
    (sigil, parts)
}

fn lazy_name(node: &SyntaxNode) -> Option<String> {
    (node.kind() == SyntaxKind::NAME_REF)
        .then(|| name_parts(node))
        .filter(|(sigil, parts)| *sigil != Some(SyntaxKind::DOLLAR) && parts.len() == 1)
        .map(|(_, mut parts)| parts.remove(0))
}

/// The variable an assignment target names: `x`, `$x` or `var.x`.
fn assign_target(node: &SyntaxNode) -> Option<String> {
    if node.kind() != SyntaxKind::NAME_REF {
        return None;
    }
    let (_, mut parts) = name_parts(node);
    if parts.len() > 1 && parts[0] == "var" {
        parts.remove(0);
    }
    (parts.len() == 1).then(|| parts.remove(0))
}

/// What cloning or building a value costs against the budget, in bytes: every value node (those
/// inside arrays too) and the text of strings.
pub(crate) fn cost(v: &Value) -> u64 {
    let inner = match v {
        Value::Array(items) => items.iter().map(cost).sum(),
        Value::Icon(i) => i.name.len() as u64 + i.args.iter().map(cost).sum::<u64>(),
        Value::Str(s) | Value::Id(s) => s.len() as u64,
        _ => 0,
    };
    size_of::<Value>() as u64 + inner
}

fn nesting(v: &Value) -> usize {
    let items = match v {
        Value::Array(items) => items,
        Value::Icon(i) => &i.args,
        _ => return 0,
    };
    1 + items.iter().map(nesting).max().unwrap_or(0)
}

/// `v`, unless it nests deeper than [`MAX_NESTING`].
fn shallow(v: Value) -> Result<Value, EvalError> {
    if nesting(&v) > MAX_NESTING {
        return Err(EvalError::Limit);
    }
    Ok(v)
}

fn to_int(n: f64) -> i64 {
    n as i64
}

impl<'c> Evaluator<'c> {
    pub fn new(ctx: &'c dyn Context) -> Self {
        Evaluator {
            ctx,
            vars: HashMap::new(),
            var_bytes: 0,
            clock: &Instant::now,
            steps: 0,
            depth: 0,
            deadline: Instant::now() + TIME_LIMIT,
            overall: None,
            side_effect: false,
            budget: MAX_BYTES,
            unchecked: 0,
            running: false,
            generation: 0,
            rng: 0,
        }
    }

    pub(crate) fn context(&self) -> &'c dyn Context {
        self.ctx
    }

    pub(crate) fn rng_mut(&mut self) -> &mut u64 {
        &mut self.rng
    }

    /// Replaces the time source of the caps, so a test does not depend on the machine's speed.
    pub fn set_clock(&mut self, clock: &'c dyn Fn() -> Instant) {
        self.clock = clock;
    }

    /// Sets a variable. A value over the caps (nesting, or the bytes all variables may hold) is
    /// not kept: the variable is then unknown.
    pub fn set_var(&mut self, name: &str, v: Value) {
        if self.store_var(name.to_lowercase(), v).is_err() {
            self.unset_var(name);
        }
    }

    /// Forgets a variable, so a scoped `$var` can be dropped when its menu ends.
    pub fn unset_var(&mut self, name: &str) {
        if let Some(old) = self.vars.remove(&name.to_lowercase()) {
            self.var_bytes -= old.bytes;
        }
    }

    fn store_var(&mut self, name: String, v: Value) -> Result<(), EvalError> {
        let value = shallow(v)?;
        let bytes = name.len() as u64 + cost(&value);
        let old = self.vars.get(&name).map_or(0, |v| v.bytes);
        let total = self.var_bytes - old + bytes;
        if total > MAX_VAR_BYTES {
            return Err(EvalError::Limit);
        }
        self.var_bytes = total;
        self.generation += 1;
        let generation = self.generation;
        self.vars.insert(
            name,
            Var {
                value,
                bytes,
                generation,
            },
        );
        Ok(())
    }

    pub(crate) fn charge(&mut self, bytes: u64) -> Result<(), EvalError> {
        self.budget = self.budget.checked_sub(bytes).ok_or(EvalError::Limit)?;
        self.unchecked += bytes;
        if self.unchecked >= DEADLINE_BYTES {
            self.unchecked = 0;
            self.check_deadline()?;
        }
        Ok(())
    }

    pub(crate) fn check_deadline(&self) -> Result<(), EvalError> {
        if (self.clock)() >= self.deadline {
            return Err(EvalError::Limit);
        }
        Ok(())
    }

    /// Bounds the total time of every evaluation from now on: each one also stops at `at`, and
    /// once `at` has passed every evaluation is undetermined ("preview time budget") without
    /// running. `None` leaves only the per-evaluation caps.
    pub fn set_overall_deadline(&mut self, at: Option<Instant>) {
        self.overall = at;
    }

    fn budget_spent(&self) -> bool {
        self.overall.is_some_and(|at| (self.clock)() >= at)
    }

    pub fn var(&self, name: &str) -> Option<&Value> {
        self.vars.get(&name.to_lowercase()).map(|v| &v.value)
    }

    pub fn mark_side_effect(&mut self) {
        self.side_effect = true;
    }

    /// Evaluates an expression (or a `ROOT` wrapping one). The outermost call resets the caps
    /// and the side-effect flag; a call made from inside a `Context` shares them.
    pub fn eval(&mut self, node: &SyntaxNode) -> Outcome {
        let outermost = !self.running;
        if outermost {
            if self.budget_spent() {
                return Outcome {
                    value: Value::Null,
                    undetermined: Some(BUDGET_REASON.to_string()),
                    side_effect: false,
                };
            }
            self.running = true;
            self.steps = 0;
            self.depth = 0;
            let own = (self.clock)() + TIME_LIMIT;
            self.deadline = self.overall.map_or(own, |at| at.min(own));
            self.side_effect = false;
            self.budget = MAX_BYTES;
            self.unchecked = 0;
        }
        let target = if node.kind() == SyntaxKind::ROOT {
            node.first_child()
        } else {
            Some(node.clone())
        };
        let result = match target {
            Some(n) => self.value(&n),
            None => Ok(Value::Null),
        };
        let (value, undetermined) = match result {
            Ok(v) if cost(&v) > MAX_RESULT_BYTES => (Value::Null, Some(LIMIT_REASON.to_string())),
            Ok(v) => (v, None),
            Err(EvalError::Undetermined(r)) => (Value::Null, Some(r)),
            Err(EvalError::Limit) if self.budget_spent() => {
                (Value::Null, Some(BUDGET_REASON.to_string()))
            }
            Err(EvalError::Limit) => (Value::Null, Some(LIMIT_REASON.to_string())),
        };
        if outermost {
            self.running = false;
        }
        Outcome {
            value,
            undetermined,
            side_effect: self.side_effect,
        }
    }

    pub fn eval_text(&mut self, text: &str) -> Outcome {
        let (root, errors) = parse_expression(text);
        if errors.is_empty() {
            self.eval(&root)
        } else {
            Outcome {
                value: Value::Null,
                undetermined: Some("syntax".to_string()),
                side_effect: self.side_effect && self.running,
            }
        }
    }

    fn tick(&mut self) -> Result<(), EvalError> {
        self.steps += 1;
        if self.steps > MAX_STEPS
            || (self.steps.is_multiple_of(DEADLINE_STRIDE) && (self.clock)() >= self.deadline)
        {
            return Err(EvalError::Limit);
        }
        Ok(())
    }

    pub(crate) fn value(&mut self, node: &SyntaxNode) -> Result<Value, EvalError> {
        self.tick()?;
        if self.depth >= MAX_DEPTH {
            return Err(EvalError::Limit);
        }
        self.depth += 1;
        let result = self.node_value(node);
        self.depth -= 1;
        result
    }

    fn node_value(&mut self, node: &SyntaxNode) -> Result<Value, EvalError> {
        match node.kind() {
            SyntaxKind::LITERAL => self.literal(node),
            SyntaxKind::NAME_REF => self.name_ref(node),
            SyntaxKind::CALL_EXPR => self.call_expr(node),
            SyntaxKind::MEMBER_EXPR => self.member_expr(node),
            SyntaxKind::INDEX_EXPR => self.index_expr(node),
            SyntaxKind::PAREN_EXPR | SyntaxKind::INTERP_EXPR => match node.first_child() {
                Some(inner) => self.value(&inner),
                None => Ok(Value::Null),
            },
            SyntaxKind::ARRAY_EXPR => {
                let items = children(node)
                    .iter()
                    .map(|c| self.value(c))
                    .collect::<Result<Vec<_>, _>>()?;
                shallow(Value::Array(items))
            }
            SyntaxKind::PREFIX_EXPR => self.prefix_expr(node),
            SyntaxKind::BIN_EXPR => self.bin_expr(node),
            SyntaxKind::TERNARY_EXPR => self.ternary_expr(node),
            SyntaxKind::ASSIGN_EXPR => self.assign_expr(node),
            SyntaxKind::BLOCK_EXPR => self.statements(&children(node)),
            _ => undetermined("syntax"),
        }
    }

    // ---- literals and names -------------------------------------------------------------

    fn literal(&mut self, node: &SyntaxNode) -> Result<Value, EvalError> {
        self.charge(u32::from(node.text_range().len()).into())?;
        // A plain `'…'` or backtick string with a `%NAME%` in it still expands the variable.
        if let Some(t) = tokens(node).next()
            && matches!(t.kind(), SyntaxKind::SQ_STRING | SyntaxKind::BT_STRING)
            && t.text().contains('%')
        {
            return interpolate(self, t.text());
        }
        match literal_value(node) {
            Some(LiteralValue::Number(n)) => Ok(Value::Number(n)),
            Some(LiteralValue::Str(s)) => Ok(Value::Str(s)),
            Some(LiteralValue::Color(c)) => Ok(Rgba::parse(&c).map_or(Value::Str(c), Value::Color)),
            Some(LiteralValue::Glyph(g)) => Ok(Value::Glyph(g)),
            None => match tokens(node).next() {
                Some(t) if matches!(t.kind(), SyntaxKind::SQ_STRING | SyntaxKind::BT_STRING) => {
                    interpolate(self, t.text())
                }
                _ => undetermined("syntax"),
            },
        }
    }

    fn read_var(&mut self, name: &str) -> Result<Value, EvalError> {
        let Some(v) = self.vars.get(name) else {
            return undetermined(format!("unknown: {name}"));
        };
        let (bytes, v) = (v.bytes, v.value.clone());
        self.charge(bytes)?;
        Ok(v)
    }

    fn name_ref(&mut self, node: &SyntaxNode) -> Result<Value, EvalError> {
        let (sigil, parts) = name_parts(node);
        let Some(first) = parts.first() else {
            return undetermined("syntax");
        };
        if sigil == Some(SyntaxKind::DOLLAR) {
            return self.var_chain(&parts, 0, None);
        }
        if parts.len() == 1 {
            if let Some(c) = constant(first) {
                return Ok(c);
            }
            let ctx = self.ctx;
            return match ctx.member(self, &parts) {
                Err(EvalError::Undetermined(_))
                    if self.vars.contains_key(first) && !NAMESPACES.contains(&first.as_str()) =>
                {
                    self.read_var(first)
                }
                other => other,
            };
        }
        if first == "var" {
            return self.var_chain(&parts, 1, None);
        }
        let ctx = self.ctx;
        match ctx.member(self, &parts) {
            Err(EvalError::Undetermined(_)) if self.vars.contains_key(first) => {
                self.var_chain(&parts, 0, None)
            }
            other => other,
        }
    }

    /// Reads the variable `parts[at]`, then applies the remaining segments as members; the last
    /// one receives `args` when given.
    fn var_chain(
        &mut self,
        parts: &[String],
        at: usize,
        args: Option<&[Value]>,
    ) -> Result<Value, EvalError> {
        let Some(name) = parts.get(at) else {
            return undetermined("syntax");
        };
        let mut v = self.read_var(name)?;
        let rest = &parts[at + 1..];
        for (i, m) in rest.iter().enumerate() {
            let a = if i + 1 == rest.len() { args } else { None };
            v = apply_member(&v, m, a)?;
        }
        Ok(v)
    }

    // ---- calls ----------------------------------------------------------------------------

    fn call_expr(&mut self, node: &SyntaxNode) -> Result<Value, EvalError> {
        let kids = children(node);
        let (Some(callee), Some(arg_list)) = (kids.first(), kids.get(1)) else {
            return undetermined("syntax");
        };
        let arg_nodes = children(arg_list);
        match callee.kind() {
            SyntaxKind::NAME_REF => {
                let (sigil, parts) = name_parts(callee);
                if sigil != Some(SyntaxKind::DOLLAR) && parts.len() == 1 {
                    match parts[0].as_str() {
                        "if" => return self.if_call(&arg_nodes),
                        "for" => return self.for_call(&arg_nodes),
                        "foreach" => return self.foreach_call(&arg_nodes),
                        "len" | "length" => return self.len_call(&arg_nodes),
                        "var" => return self.var_call(&arg_nodes),
                        "eval" => return self.eval_call(&arg_nodes),
                        _ => {}
                    }
                }
                let args = self.eval_args(&arg_nodes)?;
                if sigil == Some(SyntaxKind::DOLLAR) {
                    return self.var_chain(&parts, 0, Some(&args));
                }
                if parts.len() > 1 && parts[0] == "var" {
                    return self.var_chain(&parts, 1, Some(&args));
                }
                // Built-ins are linear in their arguments unless they charge more themselves.
                self.charge(args.iter().map(cost).sum())?;
                let ctx = self.ctx;
                match ctx.call(self, &parts, &args) {
                    Ok(v) => shallow(v),
                    Err(EvalError::Undetermined(_))
                        if parts.len() > 1 && self.vars.contains_key(&parts[0]) =>
                    {
                        self.var_chain(&parts, 0, Some(&args))
                    }
                    other => other,
                }
            }
            SyntaxKind::MEMBER_EXPR => {
                let (Some(receiver), Some(name)) = (callee.first_child(), member_name(callee))
                else {
                    return undetermined("syntax");
                };
                let recv = self.value(&receiver)?;
                let args = self.eval_args(&arg_nodes)?;
                apply_member(&recv, &name, Some(&args))
            }
            _ => undetermined("unsupported call"),
        }
    }

    fn eval_args(&mut self, nodes: &[SyntaxNode]) -> Result<Vec<Value>, EvalError> {
        nodes.iter().map(|n| self.value(n)).collect()
    }

    fn if_call(&mut self, args: &[SyntaxNode]) -> Result<Value, EvalError> {
        let Some(cond) = args.first() else {
            return undetermined("syntax");
        };
        let branch = if self.value(cond)?.truthy() {
            args.get(1)
        } else {
            args.get(2)
        };
        match branch {
            Some(n) => self.value(n),
            None => Ok(Value::Null),
        }
    }

    fn for_call(&mut self, args: &[SyntaxNode]) -> Result<Value, EvalError> {
        let [init, cond, body, ..] = args else {
            return undetermined("syntax");
        };
        self.value(init)?;
        // The loop variable is the one `init` assigns. When the body leaves it untouched it
        // advances by one per iteration, so `for(i=0, i<5, s+=i)` terminates.
        let counter = Some(init)
            .filter(|n| n.kind() == SyntaxKind::ASSIGN_EXPR)
            .and_then(|n| n.first_child())
            .and_then(|lhs| assign_target(&lhs));
        let mut last = Value::Null;
        while self.value(cond)?.truthy() {
            let before = counter
                .as_ref()
                .and_then(|c| self.vars.get(c))
                .map(|v| v.generation);
            last = self.value(body)?;
            if let Some(v) = counter.as_ref().and_then(|c| self.vars.get_mut(c))
                && Some(v.generation) == before
                && let Value::Number(n) = &mut v.value
            {
                *n += 1.0;
            }
        }
        Ok(last)
    }

    fn foreach_call(&mut self, args: &[SyntaxNode]) -> Result<Value, EvalError> {
        let [var, list, body, ..] = args else {
            return undetermined("syntax");
        };
        let Some((_, mut parts)) = Some(name_parts(var)).filter(|(_, p)| !p.is_empty()) else {
            return undetermined("syntax");
        };
        let name = parts.remove(parts.len() - 1);
        let items = match self.value(list)? {
            Value::Array(items) => items,
            Value::Null => Vec::new(),
            other => vec![other],
        };
        let mut last = Value::Null;
        for item in items {
            self.store_var(name.clone(), item)?;
            last = self.value(body)?;
        }
        Ok(last)
    }

    fn len_call(&mut self, args: &[SyntaxNode]) -> Result<Value, EvalError> {
        let Some(arg) = args.first() else {
            return undetermined("syntax");
        };
        let v = self.value(arg)?;
        member_length(&v).map(Value::Number)
    }

    fn var_call(&mut self, args: &[SyntaxNode]) -> Result<Value, EvalError> {
        let Some(arg) = args.first() else {
            return undetermined("syntax");
        };
        let name = self.value(arg)?.to_text().to_lowercase();
        self.read_var(&name)
    }

    fn eval_call(&mut self, args: &[SyntaxNode]) -> Result<Value, EvalError> {
        let Some(arg) = args.first() else {
            return undetermined("syntax");
        };
        let text = self.value(arg)?.to_text();
        if text.len() > MAX_EVAL_TEXT {
            return Err(EvalError::Limit);
        }
        self.charge(text.len() as u64)?;
        let (root, errors) = parse_expression(&text);
        self.check_deadline()?;
        if !errors.is_empty() {
            return undetermined("syntax");
        }
        match root.first_child() {
            Some(n) => self.value(&n),
            None => Ok(Value::Null),
        }
    }

    // ---- members and indexing -------------------------------------------------------------

    fn member_expr(&mut self, node: &SyntaxNode) -> Result<Value, EvalError> {
        let (Some(receiver), Some(name)) = (node.first_child(), member_name(node)) else {
            return undetermined("syntax");
        };
        let v = self.value(&receiver)?;
        apply_member(&v, &name, None)
    }

    fn index_expr(&mut self, node: &SyntaxNode) -> Result<Value, EvalError> {
        let kids = children(node);
        let (Some(base), Some(index)) = (kids.first(), kids.get(1)) else {
            return undetermined("syntax");
        };
        let base = self.value(base)?;
        let Some(i) = self.value(index)?.as_number() else {
            return undetermined("index is not a number");
        };
        let at = usize::try_from(to_int(i)).ok();
        match base {
            Value::Array(items) => {
                let item = at
                    .and_then(|i| items.get(i))
                    .cloned()
                    .unwrap_or(Value::Null);
                self.charge(cost(&item))?;
                Ok(item)
            }
            Value::Str(s) => Ok(match at.map(|i| utf16_sub(&s, i, 1)) {
                Some(c) if !c.is_empty() => Value::Str(c),
                _ => Value::Null,
            }),
            _ => undetermined("cannot index"),
        }
    }

    // ---- operators ------------------------------------------------------------------------

    fn prefix_expr(&mut self, node: &SyntaxNode) -> Result<Value, EvalError> {
        let (Some(op), Some(operand)) = (tokens(node).next(), node.first_child()) else {
            return undetermined("syntax");
        };
        let v = self.value(&operand)?;
        let number = |v: &Value| {
            v.as_number()
                .ok_or(EvalError::Undetermined("not a number".into()))
        };
        match (op.kind(), op.text().to_lowercase().as_str()) {
            (SyntaxKind::BANG, _) | (SyntaxKind::IDENT, "not") => Ok(Value::Bool(!v.truthy())),
            (SyntaxKind::MINUS, _) => Ok(Value::Number(-number(&v)?)),
            (SyntaxKind::PLUS, _) => Ok(Value::Number(number(&v)?)),
            (SyntaxKind::TILDE, _) => Ok(Value::Number(!to_int(number(&v)?) as f64)),
            _ => undetermined("syntax"),
        }
    }

    fn bin_expr(&mut self, node: &SyntaxNode) -> Result<Value, EvalError> {
        let kids = children(node);
        let (Some(lhs), Some(rhs), Some(op)) = (kids.first(), kids.get(1), tokens(node).next())
        else {
            return undetermined("syntax");
        };
        let l = self.value(lhs)?;
        let text = op.text().to_lowercase();
        match (op.kind(), text.as_str()) {
            (SyntaxKind::AMP2, _) | (SyntaxKind::IDENT, "and") => {
                Ok(Value::Bool(l.truthy() && self.value(rhs)?.truthy()))
            }
            (SyntaxKind::PIPE2, _) | (SyntaxKind::IDENT, "or") => {
                Ok(Value::Bool(l.truthy() || self.value(rhs)?.truthy()))
            }
            _ => {
                let r = self.value(rhs)?;
                let v = binary(op.kind(), &l, &r)?;
                self.charge(cost(&v))?;
                Ok(v)
            }
        }
    }

    fn ternary_expr(&mut self, node: &SyntaxNode) -> Result<Value, EvalError> {
        let kids = children(node);
        let [cond, then, otherwise] = kids.as_slice() else {
            return undetermined("syntax");
        };
        let branch = if self.value(cond)?.truthy() {
            then
        } else {
            otherwise
        };
        self.value(branch)
    }

    fn assign_expr(&mut self, node: &SyntaxNode) -> Result<Value, EvalError> {
        let kids = children(node);
        let (Some(lhs), Some(rhs), Some(op)) = (kids.first(), kids.get(1), tokens(node).next())
        else {
            return undetermined("syntax");
        };
        let Some(name) = assign_target(lhs) else {
            return undetermined("assignment target");
        };
        let name = &name;
        let r = self.value(rhs)?;
        let new = match op.kind() {
            SyntaxKind::EQ => r,
            SyntaxKind::PLUS_EQ => binary(SyntaxKind::PLUS, &self.read_var(name)?, &r)?,
            SyntaxKind::MINUS_EQ => binary(SyntaxKind::MINUS, &self.read_var(name)?, &r)?,
            _ => return undetermined("syntax"),
        };
        self.charge(cost(&new))?;
        self.store_var(name.clone(), new.clone())?;
        Ok(new)
    }

    // ---- statements -----------------------------------------------------------------------

    /// Evaluates statements in order, returning the last value. A `CALL_EXPR` named `if` followed
    /// by sibling `BLOCK_EXPR` and optional `ELSE_CLAUSE` nodes is an if-statement.
    fn statements(&mut self, nodes: &[SyntaxNode]) -> Result<Value, EvalError> {
        let mut last = Value::Null;
        let mut i = 0;
        while i < nodes.len() {
            let node = &nodes[i];
            i += 1;
            let is_if = node.kind() == SyntaxKind::CALL_EXPR
                && node.first_child().as_ref().and_then(lazy_name).as_deref() == Some("if")
                && nodes
                    .get(i)
                    .is_some_and(|n| n.kind() == SyntaxKind::BLOCK_EXPR);
            if !is_if {
                last = self.value(node)?;
                continue;
            }
            self.tick()?;
            let args = node
                .children()
                .nth(1)
                .map(|a| children(&a))
                .unwrap_or_default();
            let Some(cond) = args.first() else {
                return undetermined("syntax");
            };
            let taken = self.value(cond)?.truthy();
            let then_block = &nodes[i];
            i += 1;
            let else_clause = nodes.get(i).filter(|n| n.kind() == SyntaxKind::ELSE_CLAUSE);
            if else_clause.is_some() {
                i += 1;
            }
            last = if taken {
                self.value(then_block)?
            } else if let Some(clause) = else_clause {
                self.statements(&children(clause))?
            } else {
                Value::Null
            };
        }
        Ok(last)
    }
}

fn member_name(node: &SyntaxNode) -> Option<String> {
    tokens(node)
        .filter(|t| t.kind() == SyntaxKind::IDENT)
        .last()
        .map(|t| t.text().to_lowercase())
}

/// Shell's strings are UTF-16: every length and index counts its units.
pub(crate) fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `len` units of `s` from `start`; half of a surrogate pair becomes U+FFFD.
pub(crate) fn utf16_sub(s: &str, start: usize, len: usize) -> String {
    char::decode_utf16(s.encode_utf16().skip(start).take(len))
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

fn member_length(v: &Value) -> Result<f64, EvalError> {
    match v {
        Value::Str(s) => Ok(utf16_len(s) as f64),
        Value::Array(a) => Ok(a.len() as f64),
        Value::Null => Ok(0.0),
        _ => undetermined("length of non-string"),
    }
}

/// Members the language itself defines: colour methods and string/array length.
pub(crate) fn apply_member(
    v: &Value,
    name: &str,
    args: Option<&[Value]>,
) -> Result<Value, EvalError> {
    let percent = || {
        args.and_then(|a| a.first())
            .and_then(Value::as_number)
            .map(|n| n.clamp(0.0, 100.0))
            .ok_or(EvalError::Undetermined(format!(
                "{name} needs a percentage"
            )))
    };
    match (v, name) {
        (Value::Color(c), "light") => {
            let p = percent()?;
            let mix = |x: u8| (f64::from(x) + (255.0 - f64::from(x)) * p / 100.0).round() as u8;
            Ok(Value::Color(Rgba {
                r: mix(c.r),
                g: mix(c.g),
                b: mix(c.b),
                a: c.a,
            }))
        }
        (Value::Color(c), "dark") => {
            let p = percent()?;
            let mix = |x: u8| (f64::from(x) * (100.0 - p) / 100.0).round() as u8;
            Ok(Value::Color(Rgba {
                r: mix(c.r),
                g: mix(c.g),
                b: mix(c.b),
                a: c.a,
            }))
        }
        (Value::Color(c), "invert") => Ok(Value::Color(Rgba {
            r: 255 - c.r,
            g: 255 - c.g,
            b: 255 - c.b,
            a: c.a,
        })),
        (Value::Color(c), "opacity") => {
            let a = (255.0 * percent()? / 100.0).round() as u8;
            Ok(Value::Color(Rgba { a, ..*c }))
        }
        (Value::Str(_), "length" | "len") => member_length(v).map(Value::Number),
        _ => undetermined(format!("unknown member: {name}")),
    }
}

pub(crate) fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Null, _) | (_, Value::Null) => false,
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| values_equal(p, q))
        }
        (Value::Str(x) | Value::Id(x), Value::Str(y) | Value::Id(y)) => {
            x.to_lowercase() == y.to_lowercase()
        }
        _ => match (a.as_number(), b.as_number()) {
            (Some(x), Some(y)) => x == y,
            _ => a.to_text().to_lowercase() == b.to_text().to_lowercase(),
        },
    }
}

/// The non-short-circuit binary operators.
fn binary(op: SyntaxKind, l: &Value, r: &Value) -> Result<Value, EvalError> {
    use SyntaxKind as K;
    let is_place = |v: &Value| matches!(v, Value::Str(s) if s.starts_with(INDEXOF_TAG));
    match op {
        K::PLUS | K::MINUS if is_place(l) || is_place(r) => {
            undetermined("indexof() is a place, not a number")
        }
        K::PLUS if matches!(l, Value::Str(_)) || matches!(r, Value::Str(_)) => {
            let (a, b) = (l.to_text(), r.to_text());
            if a.len() + b.len() > MAX_STRING_BYTES {
                return Err(EvalError::Limit);
            }
            Ok(Value::Str(a + &b))
        }
        K::EQ2 => Ok(Value::Bool(values_equal(l, r))),
        K::NEQ => Ok(Value::Bool(!values_equal(l, r))),
        _ => {
            let (Some(a), Some(b)) = (l.as_number(), r.as_number()) else {
                return undetermined("not a number");
            };
            numeric(op, a, b)
        }
    }
}

/// `<<`, `>>`, `shl()` and `shr()`, on the whole parts of the operands.
pub(crate) fn shift(a: f64, b: f64, left: bool) -> Result<Value, EvalError> {
    let x = to_int(a);
    let shifted = u32::try_from(to_int(b)).ok().and_then(|by| {
        if left {
            x.checked_shl(by)
        } else {
            x.checked_shr(by)
        }
    });
    shifted
        .map(|v| Value::Number(v as f64))
        .ok_or(EvalError::Undetermined("shift out of range".into()))
}

fn numeric(op: SyntaxKind, a: f64, b: f64) -> Result<Value, EvalError> {
    use SyntaxKind as K;
    let (x, y) = (to_int(a), to_int(b));
    match op {
        K::PLUS => Ok(Value::Number(a + b)),
        K::MINUS => Ok(Value::Number(a - b)),
        K::STAR => Ok(Value::Number(a * b)),
        K::SLASH | K::PERCENT if b == 0.0 => undetermined("division by zero"),
        K::SLASH => Ok(Value::Number(a / b)),
        K::PERCENT => Ok(Value::Number(a % b)),
        K::LT => Ok(Value::Bool(a < b)),
        K::LE => Ok(Value::Bool(a <= b)),
        K::GT => Ok(Value::Bool(a > b)),
        K::GE => Ok(Value::Bool(a >= b)),
        K::AMP => Ok(Value::Number((x & y) as f64)),
        K::PIPE => Ok(Value::Number((x | y) as f64)),
        K::CARET => Ok(Value::Number((x ^ y) as f64)),
        K::SHL => shift(a, b, true),
        K::SHR => shift(a, b, false),
        _ => undetermined("syntax"),
    }
}
