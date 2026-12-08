use nss_eval::{Context, EvalError, Evaluator, Outcome, Rgba, Value};
use nss_syntax::{SyntaxKind, parse_expression};
use std::time::{Duration, Instant};

struct NoCtx;

impl Context for NoCtx {
    fn call(&self, _: &mut Evaluator, name: &[String], _: &[Value]) -> Result<Value, EvalError> {
        Err(EvalError::Undetermined(format!(
            "unknown: {}",
            name.join(".")
        )))
    }
    fn member(&self, _: &mut Evaluator, name: &[String]) -> Result<Value, EvalError> {
        Err(EvalError::Undetermined(format!(
            "unknown: {}",
            name.join(".")
        )))
    }
}

fn run(text: &str) -> Outcome {
    let ctx = NoCtx;
    Evaluator::new(&ctx).eval_text(text)
}

fn val(text: &str) -> Value {
    let o = run(text);
    assert_eq!(o.undetermined, None, "{text}");
    o.value
}

#[test]
fn precedence_quirks() {
    assert_eq!(val("2*7%4"), Value::Number(6.0));
    assert_eq!(val("10-2-3"), Value::Number(5.0));
    assert_eq!(val("10+5-3"), Value::Number(12.0));
    assert_eq!(val("1==1!=0"), Value::Bool(true));

    let (root, errors) = parse_expression("10+5-3");
    assert!(errors.is_empty());
    let plus = root.first_child().unwrap();
    assert_eq!(plus.kind(), SyntaxKind::BIN_EXPR);
    let right = plus.children().nth(1).unwrap();
    assert_eq!(right.kind(), SyntaxKind::BIN_EXPR);
}

#[test]
fn assignment_versus_equality() {
    let ctx = NoCtx;
    let mut ev = Evaluator::new(&ctx);
    assert_eq!(ev.eval_text("(x = 3) + x").value, Value::Number(6.0));
    assert_eq!(ev.var("X"), Some(&Value::Number(3.0)));
    assert_eq!(ev.eval_text("x == 3").value, Value::Bool(true));
    assert_eq!(
        ev.eval_text("if(x==3, 'a', 'b')").value,
        Value::Str("a".into())
    );
}

#[test]
fn strings_and_colors() {
    assert_eq!(val("'a' == 'A'"), Value::Bool(true));
    assert_eq!(val("\"1\" + 2"), Value::Str("12".into()));
    assert_eq!(
        val("#f00.opacity(50)"),
        Value::Color(Rgba {
            r: 255,
            g: 0,
            b: 0,
            a: 128
        })
    );
    assert_eq!(
        val("#fff.dark(100)"),
        Value::Color(Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 255
        })
    );
}

#[test]
fn arrays() {
    assert_eq!(val("[1,[2,3]][1][0]"), Value::Number(2.0));
    assert_eq!(val("len([1,2])"), Value::Number(2.0));
    assert_eq!(val("[1,2][5]"), Value::Null);
}

#[test]
fn short_circuit_and_unknowns() {
    assert_eq!(val("false && unknown.fn()"), Value::Bool(false));
    let o = run("unknown.fn()");
    assert!(o.undetermined.unwrap().contains("unknown.fn"));
}

#[test]
fn for_loop_accumulates() {
    let ctx = NoCtx;
    let mut ev = Evaluator::new(&ctx);
    ev.set_var("s", Value::Number(0.0));
    let o = ev.eval_text("for(i=0, i<5, s+=i)");
    assert_eq!(o.undetermined, None);
    assert_eq!(ev.var("s"), Some(&Value::Number(10.0)));
}

#[test]
fn block_if_else_statement() {
    assert_eq!(
        val("{ if(1==2){ 'a' } else { 'b' } }"),
        Value::Str("b".into())
    );
    assert_eq!(
        val("{ x = 2
 if(x==2){ 'a' } else { 'b' } }"),
        Value::Str("a".into())
    );
}

#[test]
fn runaway_expressions_are_capped() {
    for text in ["for(i=0, 1, i+=1)", "for(s='a', 1, s+=s)"] {
        let start = Instant::now();
        let o = run(text);
        assert!(start.elapsed() < Duration::from_millis(500), "{text}");
        assert_eq!(
            o.undetermined.as_deref(),
            Some("evaluation limit"),
            "{text}"
        );
    }
}

#[test]
fn deep_nesting_never_panics() {
    // The parser caps its own depth at 128 and wraps the rest in an ERROR node, so a 200-deep
    // nest reaches the evaluator as a syntax problem rather than a deep tree.
    let nest = format!("{}1{}", "(".repeat(200), ")".repeat(200));
    let start = Instant::now();
    assert!(run(&nest).undetermined.is_some());
    assert!(start.elapsed() < Duration::from_millis(500));
}

#[test]
fn recursion_depth_is_capped() {
    let ctx = NoCtx;
    let mut ev = Evaluator::new(&ctx);
    ev.set_var("s", Value::Str("eval(s)".into()));
    let start = Instant::now();
    let o = ev.eval_text("eval(s)");
    assert!(start.elapsed() < Duration::from_millis(500));
    assert_eq!(o.undetermined.as_deref(), Some("evaluation limit"));
}

#[test]
fn syntax_errors_are_undetermined() {
    assert_eq!(run("1+").undetermined.as_deref(), Some("syntax"));
}

// ---- review fixes ----------------------------------------------------------------------

use std::cell::Cell;

/// Knows `thing` (an Id), `foo` (a string), `ping()` (a side effect) and `probe()` (re-enters the
/// evaluator).
struct TestCtx {
    probes: Cell<u32>,
}

impl TestCtx {
    fn new() -> Self {
        TestCtx {
            probes: Cell::new(0),
        }
    }
}

impl Context for TestCtx {
    fn call(&self, ev: &mut Evaluator, name: &[String], _: &[Value]) -> Result<Value, EvalError> {
        match name.join(".").as_str() {
            "ping" => {
                ev.mark_side_effect();
                Ok(Value::Null)
            }
            "probe" => {
                self.probes.set(self.probes.get() + 1);
                if self.probes.get() > 200_000 {
                    return Err(EvalError::Undetermined("hung".into()));
                }
                ev.mark_side_effect();
                let _ = ev.eval_text("1");
                Ok(Value::Null)
            }
            other => Err(EvalError::Undetermined(format!("unknown: {other}"))),
        }
    }
    fn member(&self, _: &mut Evaluator, name: &[String]) -> Result<Value, EvalError> {
        match name.join(".").as_str() {
            "thing" => Ok(Value::Id("copy".into())),
            "foo" => Ok(Value::Str("ctx".into())),
            other => Err(EvalError::Undetermined(format!("unknown: {other}"))),
        }
    }
}

fn run_with(ctx: &TestCtx, text: &str) -> Outcome {
    Evaluator::new(ctx).eval_text(text)
}

fn assert_limit_fast(o: &Outcome, start: Instant) {
    assert!(
        start.elapsed() < Duration::from_millis(500),
        "took {:?}",
        start.elapsed()
    );
    assert_eq!(o.undetermined.as_deref(), Some("evaluation limit"));
}

#[test]
fn array_doubling_is_capped() {
    let start = Instant::now();
    let o = run("for(a=[1], 1, a=[a,a])");
    assert_limit_fast(&o, start);
}

#[test]
fn array_nesting_is_capped() {
    let start = Instant::now();
    let o = run("for(a=[1], 1, a=[a])");
    assert_limit_fast(&o, start);
}

#[test]
fn growth_of_a_host_array_is_capped() {
    let ctx = NoCtx;
    let mut ev = Evaluator::new(&ctx);
    ev.set_var("a", Value::Array(vec![Value::Number(1.0)]));
    let start = Instant::now();
    let o = ev.eval_text("for(i=0, 1, a=[a,a])");
    assert_limit_fast(&o, start);
}

#[test]
fn large_eval_in_a_loop_is_capped() {
    let ctx = NoCtx;
    let mut ev = Evaluator::new(&ctx);
    ev.set_var("s", Value::Str("1".repeat(1_000_000)));
    let start = Instant::now();
    let o = ev.eval_text("for(i=0, 1, eval(s))");
    assert_limit_fast(&o, start);
}

#[test]
fn string_growth_is_capped_on_its_own() {
    let ctx = NoCtx;
    let mut ev = Evaluator::new(&ctx);
    ev.set_var("s", Value::Str("a".repeat(600_000)));
    assert_eq!(
        ev.eval_text("s + s").undetermined.as_deref(),
        Some("evaluation limit")
    );
    assert_eq!(ev.eval_text("s + 'b'").undetermined, None);
}

#[test]
fn reentrant_eval_does_not_reset_caps_or_side_effect() {
    let ctx = TestCtx::new();
    let start = Instant::now();
    let o = run_with(&ctx, "for(i=0, 1, probe())");
    assert_limit_fast(&o, start);
    let o = run_with(&ctx, "probe()");
    assert!(o.side_effect);
    assert_eq!(o.undetermined, None);
}

#[test]
fn or_short_circuits() {
    assert_eq!(val("true || unknown.fn()"), Value::Bool(true));
    assert_eq!(val("true or unknown.fn()"), Value::Bool(true));
    assert_eq!(val("0 or 2"), Value::Bool(true));
    assert_eq!(val("1 and 0"), Value::Bool(false));
}

#[test]
fn side_effect_flag_comes_through_context() {
    let ctx = TestCtx::new();
    assert!(run_with(&ctx, "ping()").side_effect);
    assert!(!run_with(&ctx, "1+1").side_effect);
}

#[test]
fn id_equals_str_by_name() {
    let ctx = TestCtx::new();
    assert_eq!(run_with(&ctx, "thing == 'COPY'").value, Value::Bool(true));
    assert_eq!(run_with(&ctx, "thing != 'copy'").value, Value::Bool(false));
    assert_eq!(run_with(&ctx, "thing == 'cut'").value, Value::Bool(false));
}

#[test]
fn light_and_invert() {
    let rgba = |r, g, b, a| Value::Color(Rgba { r, g, b, a });
    assert_eq!(val("#000.light(100)"), rgba(255, 255, 255, 255));
    assert_eq!(val("#000.light(50)"), rgba(128, 128, 128, 255));
    assert_eq!(val("#f00.invert"), rgba(0, 255, 255, 255));
    assert_eq!(val("#f008.invert"), rgba(0, 255, 255, 136));
}

#[test]
fn name_resolution_order() {
    let ctx = TestCtx::new();
    let mut ev = Evaluator::new(&ctx);
    // ctx.member is last for a single segment.
    assert_eq!(ev.eval_text("foo").value, Value::Str("ctx".into()));
    // A variable beats ctx.
    ev.set_var("foo", Value::Number(1.0));
    assert_eq!(ev.eval_text("foo").value, Value::Number(1.0));
    // A constant beats a variable.
    ev.set_var("true", Value::Number(5.0));
    assert_eq!(ev.eval_text("true").value, Value::Bool(true));
    ev.set_var("x", Value::Number(7.0));
    assert_eq!(ev.eval_text("$x").value, Value::Number(7.0));
    assert_eq!(ev.eval_text("var.x").value, Value::Number(7.0));
    assert_eq!(ev.eval_text("var('X')").value, Value::Number(7.0));
    ev.set_var(
        "c",
        Value::Color(Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        }),
    );
    let white = Value::Color(Rgba {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    });
    assert_eq!(ev.eval_text("var.c.light(100)").value, white);
    assert_eq!(ev.eval_text("$c.light(100)").value, white);
    assert_eq!(ev.eval_text("c.light(100)").value, white);
}

#[test]
fn for_counter_accepts_sigil_and_var_prefix() {
    for text in ["for($i=0, $i<5, s+=$i)", "for(var.i=0, var.i<5, s+=var.i)"] {
        let ctx = NoCtx;
        let mut ev = Evaluator::new(&ctx);
        ev.set_var("s", Value::Number(0.0));
        let o = ev.eval_text(text);
        assert_eq!(o.undetermined, None, "{text}");
        assert_eq!(ev.var("s"), Some(&Value::Number(10.0)), "{text}");
    }
}

#[test]
fn for_counter_assigned_in_body_is_not_incremented() {
    // The body assigns i (to the value it already has), so there is no implicit increment.
    let ctx = NoCtx;
    let mut ev = Evaluator::new(&ctx);
    ev.set_var("n", Value::Number(0.0));
    let o = ev.eval_text("for(i=0, n<3, { i = 0\n n += 1 })");
    assert_eq!(o.undetermined, None);
    assert_eq!(ev.var("n"), Some(&Value::Number(3.0)));
    assert_eq!(ev.var("i"), Some(&Value::Number(0.0)));
}

#[test]
fn an_overall_deadline_bounds_every_evaluation() {
    let ctx = NoCtx;
    let mut ev = Evaluator::new(&ctx);
    // Within the budget, evaluation is normal.
    ev.set_overall_deadline(Some(Instant::now() + Duration::from_secs(60)));
    assert_eq!(ev.eval_text("1+1").value, Value::Number(2.0));
    // A loop that outlives the budget stops at it, with the budget as the reason.
    ev.set_overall_deadline(Some(Instant::now() + Duration::from_millis(5)));
    let started = Instant::now();
    let o = ev.eval_text("for(i=0, 1, i+=1)");
    let took = started.elapsed();
    assert!(took < Duration::from_millis(40), "{took:?}");
    assert_eq!(o.undetermined.as_deref(), Some("preview time budget"));
    // Once it has passed, even a constant is undetermined.
    let o = ev.eval_text("1+1");
    assert_eq!(o.undetermined.as_deref(), Some("preview time budget"));
    assert_eq!(o.value, Value::Null);
    // Clearing it leaves only the per-expression caps.
    ev.set_overall_deadline(None);
    assert_eq!(ev.eval_text("1+1").value, Value::Number(2.0));
}
