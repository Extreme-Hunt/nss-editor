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
