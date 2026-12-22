//! The caps on one evaluation and on what variables carry to the next. The clock is a fake one, so
//! no test depends on the machine's speed: a frozen clock leaves only the step and byte budgets.

use nss_eval::{Evaluator, FakeSystem, Outcome, Rgba, Scenario, ScenarioCtx, Value};
use std::cell::Cell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const LIMIT: Option<&str> = Some("evaluation limit");

/// Runs `f` with an evaluator whose clock moves on by `tick` each time it is read.
fn with_clock<T>(tick: Duration, f: impl FnOnce(&mut Evaluator) -> T) -> T {
    let sc = Scenario::default();
    let system = FakeSystem::new();
    let loc = HashMap::new();
    let ctx = ScenarioCtx {
        scenario: &sc,
        system: &system,
        this: None,
        loc: &loc,
        theme_dark: false,
        image_colors: [Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        }; 3],
    };
    let now = Cell::new(Instant::now());
    let clock = || {
        now.set(now.get() + tick);
        now.get()
    };
    let mut ev = Evaluator::new(&ctx);
    ev.set_clock(&clock);
    f(&mut ev)
}

fn frozen(text: &str) -> Outcome {
    with_clock(Duration::ZERO, |ev| ev.eval_text(text))
}

fn value(text: &str) -> Value {
    let o = frozen(text);
    assert_eq!(o.undetermined, None, "{text}");
    o.value
}

#[test]
fn many_needles_in_a_long_text_hit_the_byte_budget() {
    for f in ["contains", "start", "end", "equals"] {
        let o = frozen(&format!(
            "str.{f}(str.repeat('a', 1000000), str.split(str.repeat('b,', 30000), ','))"
        ));
        // Only `contains` reads the whole text again for each needle.
        let want = if f == "contains" { LIMIT } else { None };
        assert_eq!(o.undetermined.as_deref(), want, "{f}");
    }
    let found = value("str.contains('Program Files', str.split('x,FILES', ','))");
    assert_eq!(found, Value::Bool(true));
}

#[test]
fn finding_a_long_needle_is_linear() {
    // Comparing at every position would take about 5 * 10^10 steps.
    let hay = "str.repeat('a', 900000)";
    let needle = "str.repeat('A', 450000)";
    let at = |t: String| value(&t).as_number().unwrap();
    assert_eq!(at(format!("str.find({hay}, {needle} + 'b')")), -1.0);
    assert_eq!(at(format!("str.findlast({hay}, 'b' + {needle})")), -1.0);
    assert_eq!(at(format!("str.find('b' + {hay}, {needle})")), 1.0);
    assert_eq!(at("str.find('aXbXc', 'x', 2)".into()), 3.0);
    assert_eq!(at("str.find('abc', '')".into()), 0.0);
    assert_eq!(at("str.findlast('abc', '')".into()), 3.0);
}

#[test]
fn the_deadline_is_checked_between_matches() {
    for text in [
        // Each match reads the rest of the text first.
        "regex.matches(str.repeat('a', 8000), '.*[^a]|a')",
        "regex.split(str.repeat('a', 8000), '.*[^a]|a')",
        "regex.replace(str.repeat('a', 8000), '.*[^a]|a', 'b')",
        "str.split(str.repeat('a', 8000), 'a')",
    ] {
        let o = with_clock(Duration::from_millis(1), |ev| ev.eval_text(text));
        assert_eq!(o.undetermined.as_deref(), LIMIT, "{text}");
        assert_eq!(frozen(text).undetermined, None, "{text}");
    }
}

#[test]
fn regex_input_is_bounded_before_searching() {
    for text in [
        "regex.match(str.repeat('a', 9000), 'b')",
        "regex.match('a', str.repeat('a', 2000))",
        // Small enough for a short text, too large a pattern for a long one.
        r"regex.match(str.repeat('ab', 4000), '[ab]*a([ab]{1000}){3}c')",
    ] {
        assert_eq!(frozen(text).undetermined.as_deref(), LIMIT, "{text}");
    }
    for (text, want) in [
        (r"regex.match(str.repeat('a', 8000) + '1', '\w+\d')", true),
        (r"regex.match('C:\Dir\a.JPEG', '\.(jpe?g|png|gif)$')", true),
        (r"regex.match('a b c d e f g h i j ', '(\w+\s){10}')", true),
        ("regex.match('aab', '[ab]*a([ab]{1000}){3}c')", false),
    ] {
        assert_eq!(value(text), Value::Bool(want), "{text}");
    }
}

#[test]
fn a_long_replacement_template_is_charged_per_match() {
    let text = "regex.replace(str.repeat('a', 8000), 'a', '${' + str.repeat('x', 1000000) + '}')";
    assert_eq!(frozen(text).undetermined.as_deref(), LIMIT);
}

#[test]
fn environment_expansion_stops_at_the_byte_budget() {
    let sc = Scenario::default();
    let system = FakeSystem::new().with_env("BIG", &"x".repeat(1 << 20));
    let loc = HashMap::new();
    let ctx = ScenarioCtx {
        scenario: &sc,
        system: &system,
        this: None,
        loc: &loc,
        theme_dark: false,
        image_colors: [Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        }; 3],
    };
    let o = Evaluator::new(&ctx).eval_text(&format!("'{}'", "%BIG%".repeat(5000)));
    assert_eq!(o.undetermined.as_deref(), LIMIT);
    assert!(system.calls().len() < 100, "{}", system.calls().len());
}

fn depth(v: &Value) -> usize {
    let items = match v {
        Value::Array(items) => items,
        Value::Icon(i) => &i.args,
        _ => return 0,
    };
    1 + items.first().map_or(0, depth)
}

#[test]
fn nesting_does_not_grow_across_evaluations() {
    // On the main thread's 1 MiB stack a deep value overflows when it is dropped.
    let run = || {
        for grow in ["for(i=0, 1, a=[a])", "for(i=0, 1, a=icon.x(a))"] {
            with_clock(Duration::ZERO, |ev| {
                ev.eval_text("a=[1]");
                for _ in 0..100 {
                    let o = ev.eval_text(grow);
                    assert_eq!(o.undetermined.as_deref(), LIMIT);
                    assert!(depth(ev.var("a").unwrap()) <= 64, "{grow}");
                }
            });
        }
        // Set by the host: refused, not kept.
        with_clock(Duration::ZERO, |ev| {
            let deep = (0..200).fold(Value::Null, |v, _| Value::Array(vec![v]));
            ev.set_var("d", Value::Null);
            ev.set_var("d", deep);
            assert_eq!(ev.var("d"), None);
        });
        // The recursion cap itself fits the same stack.
        with_clock(Duration::ZERO, |ev| {
            for (body, start) in [("eval(s)", "eval(s)"), ("'@eval(s)'", "'@eval(s)'")] {
                ev.set_var("s", Value::Str(body.into()));
                assert_eq!(ev.eval_text(start).undetermined.as_deref(), LIMIT);
            }
        });
    };
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn variables_hold_a_few_mebibytes_in_total() {
    with_clock(Duration::ZERO, |ev| {
        let kept = (0..20)
            .filter(|i| {
                let o = ev.eval_text(&format!("v{i} = str.repeat('a', 1000000)"));
                o.undetermined.is_none()
            })
            .count();
        assert_eq!(kept, 4);
        assert_eq!(ev.var("v5"), None);
        // Room comes back when a variable is replaced or dropped.
        assert_eq!(ev.eval_text("v0 = 1").undetermined, None);
        assert_eq!(
            ev.eval_text("v5 = str.repeat('a', 1000000)").undetermined,
            None
        );
        ev.unset_var("V1");
        assert_eq!(
            ev.eval_text("v6 = str.repeat('a', 1000000)").undetermined,
            None
        );
    });
}

#[test]
fn a_huge_result_is_not_handed_out() {
    with_clock(Duration::ZERO, |ev| {
        ev.eval_text("x = str.repeat('a', 1000000)");
        let o = ev.eval_text("[x, x, x]");
        assert_eq!(o.undetermined.as_deref(), LIMIT);
        assert_eq!(o.value, Value::Null);
        assert_eq!(ev.eval_text("x").undetermined, None);
    });
}

#[test]
fn eval_does_not_parse_a_very_long_text() {
    let o = frozen("eval(str.repeat('1+', 50000) + '1')");
    assert_eq!(o.undetermined.as_deref(), LIMIT);
    assert_eq!(value("eval('1+' + '1')"), Value::Number(2.0));
}

#[test]
fn nested_arrays_keep_their_text() {
    assert_eq!(
        value("[1, [2, ['a', null]], []] + ''"),
        Value::Str("1, 2, a, , ".into())
    );
}
