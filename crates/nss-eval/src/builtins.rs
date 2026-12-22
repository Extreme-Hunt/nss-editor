//! The pure built-ins: globals and the `str`, `path`, `regex`, `color` and `image` namespaces.
//!
//! "Pure" means no system access: everything here is a function of its arguments (plus the
//! evaluator's deterministic `random` state). Namespace contexts call [`call_builtin`] first, for
//! calls and, with no arguments, for dotted members such as `color.red` or `str.empty`.

use crate::eval::{
    EvalError, Evaluator, INDEXOF_TAG, MAX_STRING_BYTES, apply_member, cost, shift, utf16_len,
    utf16_sub, values_equal,
};
use crate::value::{Rgba, Value};
use regex::{Regex, RegexBuilder};

type R = Result<Option<Value>, EvalError>;

static NULL: Value = Value::Null;

/// The fixed result of `str.guid`, so evaluations stay reproducible.
const FIXED_GUID: &str = "00000000-0000-0000-0000-000000000000";

/// Evaluates the pure built-in `name` (lowercased segments), or returns `None` when `name` is not
/// one. `exists`, `isdir` and `isfile` are not pure and are left to the system-backed context.
pub fn call_builtin(
    ev: &mut Evaluator,
    name: &[String],
    args: &[Value],
) -> Option<Result<Value, EvalError>> {
    let parts: Vec<&str> = name.iter().map(String::as_str).collect();
    let result = match parts.as_slice() {
        ["str", f] => str_fn(ev, f, args),
        ["path", f] => path_fn(ev, f, args),
        ["regex", f] => regex_fn(ev, f, args),
        ["color", f] => color_fn(f, args),
        ["image", f] => image_fn(ev, f, args),
        [f] => global_fn(ev, f, args),
        _ => Ok(None),
    };
    result.transpose()
}

// ---- argument helpers -------------------------------------------------------------------------

fn undetermined<T>(reason: &str) -> Result<T, EvalError> {
    Err(EvalError::Undetermined(reason.to_string()))
}

fn yes(v: Value) -> R {
    Ok(Some(v))
}

fn arg(args: &[Value], i: usize) -> &Value {
    args.get(i).unwrap_or(&NULL)
}

fn text(args: &[Value], i: usize) -> String {
    arg(args, i).to_text()
}

fn num(args: &[Value], i: usize) -> Result<f64, EvalError> {
    match arg(args, i).as_number() {
        Some(n) => Ok(n),
        None => undetermined("not a number"),
    }
}

/// A non-negative count or index from an optional numeric argument.
fn count(args: &[Value], i: usize) -> Option<usize> {
    arg(args, i).as_number().map(|n| n.max(0.0) as usize)
}

/// Charges `v` against the evaluation budget and returns it.
fn done(ev: &mut Evaluator, v: Value) -> R {
    ev.charge(cost(&v))?;
    yes(v)
}

/// A built string: over the 1 MiB cap is a limit error, otherwise it is charged.
fn made(ev: &mut Evaluator, s: String) -> R {
    if s.len() > MAX_STRING_BYTES {
        return Err(EvalError::Limit);
    }
    done(ev, Value::Str(s))
}

/// An array of the texts `items` finds. Each one is charged and the deadline checked, so a
/// search that finds many stops in time.
fn str_array(ev: &mut Evaluator, items: impl Iterator<Item = String>) -> R {
    let mut out = Vec::new();
    for item in items.map(Value::Str) {
        ev.charge(cost(&item))?;
        ev.check_deadline()?;
        out.push(item);
    }
    yes(Value::Array(out))
}

// ---- globals ----------------------------------------------------------------------------------

fn global_fn(ev: &mut Evaluator, f: &str, a: &[Value]) -> R {
    match f {
        "quote" => made(ev, format!("\"{}\"", text(a, 0))),
        "char" => match char::from_u32(num(a, 0)? as u32) {
            Some(c) => yes(Value::Str(c.to_string())),
            None => undetermined("not a character"),
        },
        "tohex" => yes(Value::Str(format!("{:x}", num(a, 0)? as i64))),
        "toint" => yes(Value::Number(to_int(arg(a, 0))?.trunc())),
        "equal" => yes(Value::Bool(values_equal(arg(a, 0), arg(a, 1)))),
        "not" => yes(Value::Bool(!arg(a, 0).truthy())),
        "greater" => yes(Value::Bool(num(a, 0)? > num(a, 1)?)),
        "less" => yes(Value::Bool(num(a, 0)? < num(a, 1)?)),
        "shl" | "shr" => shift(num(a, 0)?, num(a, 1)?, f == "shl").map(Some),
        // The preview resolves the tag against the sibling items' titles: the entry goes that many
        // places after the item (0, right before it, when not given), as in Shell. A third argument
        // is where it goes when nothing matches.
        "indexof" => {
            let offset = if a.len() > 1 { num(a, 1)? as i64 } else { 0 };
            let fallback = match a.len() {
                0..=2 => String::new(),
                _ => format!(",{}", text(a, 2).replace(':', "")),
            };
            made(
                ev,
                format!("{INDEXOF_TAG}{offset}{fallback}:{}", text(a, 0)),
            )
        }
        "random" => random(ev, a),
        "print" => {
            ev.mark_side_effect();
            yes(Value::Null)
        }
        _ => Ok(None),
    }
}

/// `toint`: numbers truncate, strings parse as decimal or `0x` hex.
fn to_int(v: &Value) -> Result<f64, EvalError> {
    if let Value::Str(s) = v {
        let t = s.trim();
        if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            return match i64::from_str_radix(hex, 16) {
                Ok(n) => Ok(n as f64),
                Err(_) => undetermined("not a number"),
            };
        }
    }
    match v.as_number() {
        Some(n) => Ok(n),
        None => undetermined("not a number"),
    }
}

/// `random()` is in `[0, 1)`, `random(max)` in `[0, max)` and `random(min, max)` in
/// `[min, max)`. The generator is SplitMix64 seeded with 0 for every `Evaluator`, so previews are
/// reproducible: the n-th call of an evaluator always returns the same number.
fn random(ev: &mut Evaluator, a: &[Value]) -> R {
    let state = ev.rng_mut();
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    let unit = (z >> 11) as f64 / (1u64 << 53) as f64;
    let (lo, hi) = match a.len() {
        0 => (0.0, 1.0),
        1 => (0.0, num(a, 0)?),
        _ => (num(a, 0)?, num(a, 1)?),
    };
    let v = lo + unit * (hi - lo);
    yes(Value::Number(if a.is_empty() { v } else { v.floor() }))
}

// ---- str --------------------------------------------------------------------------------------

/// Lowercases per char so that the indexes of the folded text match the original.
fn fold(s: &str) -> String {
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// True when `pred` holds for the lowercased needle, or for any element when the needle is an
/// array. Each try is charged as `work` bytes plus the needle's.
fn any_needle(ev: &mut Evaluator, needle: &Value, work: usize, pred: impl Fn(&str) -> bool) -> R {
    let needles = match needle {
        Value::Array(items) => items.as_slice(),
        other => std::slice::from_ref(other),
    };
    for n in needles {
        ev.charge(work as u64 + cost(n))?;
        if pred(&n.to_text().to_lowercase()) {
            return yes(Value::Bool(true));
        }
    }
    yes(Value::Bool(false))
}

/// The index of `needle` in `hay`, ignoring case: the first at or after `from`, or the last.
fn find_in(hay: &str, needle: &str, from: usize, last: bool) -> Option<usize> {
    let (hay, needle) = (fold(hay), fold(needle));
    if from > utf16_len(&hay) {
        return None;
    }
    let mut units = 0;
    let start = hay
        .char_indices()
        .find(|(_, c)| {
            let here = units >= from;
            units += c.len_utf16();
            here
        })
        .map_or(hay.len(), |(at, _)| at);
    let at = if last {
        hay.rfind(&needle)
    } else {
        hay[start..].find(&needle).map(|i| start + i)
    };
    at.map(|i| utf16_len(&hay[..i]))
}

fn str_fn(ev: &mut Evaluator, f: &str, a: &[Value]) -> R {
    let s = text(a, 0);
    match f {
        "len" | "length" => yes(Value::Number(utf16_len(&s) as f64)),
        "lower" => made(ev, s.to_lowercase()),
        "upper" => made(ev, s.to_uppercase()),
        "trim" => made(ev, s.trim().to_string()),
        "trimstart" => made(ev, s.trim_start().to_string()),
        "trimend" => made(ev, s.trim_end().to_string()),
        "start" | "end" | "contains" | "equals" => {
            let hay = s.to_lowercase();
            let work = if f == "contains" { hay.len() } else { 0 };
            any_needle(ev, arg(a, 1), work, |n| match f {
                "start" => hay.starts_with(n),
                "end" => hay.ends_with(n),
                "contains" => hay.contains(n),
                _ => hay == n,
            })
        }
        "find" | "findlast" => {
            let from = if f == "find" {
                count(a, 2).unwrap_or(0)
            } else {
                0
            };
            let at = find_in(&s, &text(a, 1), from, f == "findlast");
            yes(Value::Number(at.map_or(-1.0, |i| i as f64)))
        }
        "replace" => {
            let (old, new) = (text(a, 1), text(a, 2));
            if old.is_empty() {
                return made(ev, s);
            }
            let grown = s.matches(&old).count().saturating_mul(new.len());
            if s.len().saturating_add(grown) > MAX_STRING_BYTES {
                return Err(EvalError::Limit);
            }
            made(ev, s.replace(&old, &new))
        }
        "remove" => {
            let start = count(a, 1).unwrap_or(0);
            let len = count(a, 2).unwrap_or(usize::MAX);
            let head = utf16_sub(&s, 0, start);
            let tail = utf16_sub(&s, start.saturating_add(len), usize::MAX);
            made(ev, head + &tail)
        }
        "sub" => {
            let start = count(a, 1).unwrap_or(0);
            made(ev, utf16_sub(&s, start, count(a, 2).unwrap_or(usize::MAX)))
        }
        "left" => made(ev, utf16_sub(&s, 0, count(a, 1).unwrap_or(0))),
        "right" => {
            let n = count(a, 1).unwrap_or(0);
            let skip = utf16_len(&s).saturating_sub(n);
            made(ev, utf16_sub(&s, skip, n))
        }
        "padleft" | "padright" => {
            let width = count(a, 1).unwrap_or(0);
            let pad = text(a, 2).chars().next().unwrap_or(' ');
            let missing = width.saturating_sub(utf16_len(&s));
            if s.len()
                .saturating_add(missing.saturating_mul(pad.len_utf8()))
                > MAX_STRING_BYTES
            {
                return Err(EvalError::Limit);
            }
            let fill: String = std::iter::repeat_n(pad, missing).collect();
            made(ev, if f == "padleft" { fill + &s } else { s + &fill })
        }
        "split" => {
            let sep = text(a, 1);
            if sep.is_empty() {
                return str_array(ev, std::iter::once(s));
            }
            str_array(ev, s.split(&sep).map(str::to_string))
        }
        "join" => join(ev, a),
        "format" => format_text(ev, &s, a.get(1..).unwrap_or(&[])),
        "repeat" => {
            let n = count(a, 1).unwrap_or(0);
            if s.len().saturating_mul(n) > MAX_STRING_BYTES {
                return Err(EvalError::Limit);
            }
            made(ev, s.repeat(n))
        }
        "guid" => yes(Value::Str(FIXED_GUID.to_string())),
        "res" => undetermined("resource string"),
        "null" => yes(Value::Null),
        "empty" => yes(Value::Str(String::new())),
        _ => Ok(None),
    }
}

/// `str.join(sep, array)`, or `str.join(array, sep)`, or `str.join(sep, a, b, ...)`.
fn join(ev: &mut Evaluator, a: &[Value]) -> R {
    let (sep, items): (String, Vec<&Value>) = match (a.first(), a.get(1)) {
        (Some(Value::Array(items)), sep) => (
            sep.map(Value::to_text).unwrap_or_default(),
            items.iter().collect(),
        ),
        (sep, Some(Value::Array(items))) => (
            sep.map(Value::to_text).unwrap_or_default(),
            items.iter().collect(),
        ),
        (sep, _) => (
            sep.map(Value::to_text).unwrap_or_default(),
            a.iter().skip(1).collect(),
        ),
    };
    let mut out = String::new();
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push_str(&sep);
        }
        out.push_str(&item.to_text());
        if out.len() > MAX_STRING_BYTES {
            return Err(EvalError::Limit);
        }
    }
    made(ev, out)
}

/// `{0}`, `{1}` ... and sequential `{}`; `{{` and `}}` are literal braces.
fn format_text(ev: &mut Evaluator, fmt: &str, args: &[Value]) -> R {
    let mut out = String::new();
    let mut next = 0;
    let mut chars = fmt.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '{' => {
                let mut digits = String::new();
                while let Some(&d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                    digits.push(d);
                    chars.next();
                }
                if chars.peek() != Some(&'}') {
                    out.push('{');
                    out.push_str(&digits);
                    continue;
                }
                chars.next();
                let index = if digits.is_empty() {
                    next += 1;
                    Some(next - 1)
                } else {
                    digits.parse::<usize>().ok()
                };
                match index {
                    Some(i) => out.push_str(&arg(args, i).to_text()),
                    // A number too large for an index is not a placeholder.
                    None => out.push_str(&format!("{{{digits}}}")),
                }
            }
            c => out.push(c),
        }
        if out.len() > MAX_STRING_BYTES {
            return Err(EvalError::Limit);
        }
    }
    made(ev, out)
}

// ---- path -------------------------------------------------------------------------------------

fn is_sep(c: char) -> bool {
    matches!(c, '\\' | '/')
}

/// The root of `p` as a prefix length in bytes: `C:\`, a UNC `\\server\share\`, or a leading
/// separator. Zero for relative paths (`C:name` is relative).
fn root_len(p: &str) -> usize {
    let b = p.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && is_sep(b[2] as char) {
        return 3;
    }
    if b.len() >= 2 && is_sep(b[0] as char) && is_sep(b[1] as char) {
        // `\\server\share\`: take two components.
        let mut at = 2;
        for _ in 0..2 {
            at += p[at..].find(is_sep).map_or(p.len() - at, |i| i + 1);
        }
        return at.min(p.len());
    }
    usize::from(b.first().is_some_and(|c| is_sep(*c as char)))
}

fn root_text(p: &str) -> String {
    let r = &p[..root_len(p)];
    // A drive root is reported with a backslash whatever the input used.
    if r.len() == 3 && r.as_bytes()[1] == b':' {
        format!("{}\\", &r[..2])
    } else {
        r.to_string()
    }
}

fn file_name(p: &str) -> &str {
    let rest = p[root_len(p)..].trim_end_matches(is_sep);
    rest.rsplit(is_sep).next().unwrap_or("")
}

/// The extension with its dot. A leading dot alone (`.gitignore`) is a name, as in
/// `std::filesystem`.
fn extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && name != ".." => &name[i..],
        _ => "",
    }
}

fn parent(p: &str) -> String {
    let root = root_len(p);
    let rest = p[root..].trim_end_matches(is_sep);
    match rest.rfind(is_sep) {
        Some(i) => format!("{}{}", &p[..root], rest[..i].trim_end_matches(is_sep)),
        None if rest.is_empty() => String::new(),
        None => root_text(p),
    }
}

/// The parts joined with one `\` as Shell does it, on the text alone: an absolute part does not
/// start over, and an empty part gives what follows it.
fn join_paths(parts: &[Value]) -> String {
    let mut acc = String::new();
    for part in parts.iter().map(Value::to_text) {
        if acc.is_empty() || part.is_empty() {
            acc = part;
            continue;
        }
        match (acc.ends_with('\\'), part.starts_with('\\')) {
            (true, true) => acc.truncate(acc.trim_end_matches('\\').len()),
            (false, false) => acc.push('\\'),
            _ => {}
        }
        acc.push_str(&part);
    }
    acc
}

/// Normalises separators and resolves `.` and `..`, without touching the disk.
fn full_path(p: &str) -> String {
    let root = root_text(p);
    let mut stack: Vec<&str> = Vec::new();
    for comp in p[root_len(p)..].split(is_sep).filter(|c| !c.is_empty()) {
        match comp {
            "." => {}
            ".." if stack.last().is_some_and(|l| *l != "..") => {
                stack.pop();
            }
            ".." if !root.is_empty() => {}
            c => stack.push(c),
        }
    }
    format!("{root}{}", stack.join("\\"))
}

fn path_fn(ev: &mut Evaluator, f: &str, a: &[Value]) -> R {
    let p = text(a, 0);
    match f {
        "name" => made(ev, file_name(&p).to_string()),
        "title" => {
            let name = file_name(&p);
            made(ev, name[..name.len() - extension(name).len()].to_string())
        }
        "ext" => made(ev, extension(file_name(&p)).to_string()),
        "parent" => made(ev, parent(&p)),
        "root" => made(ev, root_text(&p)),
        "combine" | "join" => {
            let joined = join_paths(a);
            made(ev, joined)
        }
        "full" => made(ev, full_path(&p)),
        // Without the disk there is no 8.3 name to look up; the path is returned unchanged.
        "short" => made(ev, p),
        "quote" => {
            let quoted = if p.len() >= 2 && p.starts_with('"') && p.ends_with('"') {
                p
            } else {
                format!("\"{p}\"")
            };
            made(ev, quoted)
        }
        "isabsolute" => yes(Value::Bool(root_len(&p) > 0)),
        "isrelative" => yes(Value::Bool(root_len(&p) == 0)),
        _ => Ok(None),
    }
}

// ---- regex ------------------------------------------------------------------------------------

/// The longest pattern and text the `regex` functions take. A search is linear in the text times
/// the size of the compiled pattern and cannot be interrupted, so both are bounded beforehand.
const MAX_PATTERN: usize = 1 << 10;
const MAX_REGEX_TEXT: usize = 8 << 10;
/// The compiled size allowed is this over the text's length, within the two bounds: a path or a
/// title gets the full size, and `\w` still fits for the longest text.
const REGEX_WORK: usize = 1 << 28;
const REGEX_SIZE: (usize, usize) = (64 << 10, 1 << 20);

fn build_regex(ev: &Evaluator, pattern: &str, text: &str) -> Result<Regex, EvalError> {
    if pattern.len() > MAX_PATTERN || text.len() > MAX_REGEX_TEXT {
        return Err(EvalError::Limit);
    }
    let size = REGEX_WORK / text.len().max(1);
    let built = RegexBuilder::new(pattern)
        .case_insensitive(true)
        .size_limit(size.clamp(REGEX_SIZE.0, REGEX_SIZE.1))
        .build();
    ev.check_deadline()?;
    match built {
        Ok(re) => Ok(re),
        Err(regex::Error::CompiledTooBig(_)) => Err(EvalError::Limit),
        Err(_) => undetermined("invalid regex"),
    }
}

enum TemplateRef {
    Index(usize),
    Name(String),
}

/// Splits a replacement template (`$1`, `$name`, `${name}`, `$$`) into its literal byte count
/// and its group references, mirroring `regex::Captures::expand`.
fn parse_template(t: &str) -> (usize, Vec<TemplateRef>) {
    let b = t.as_bytes();
    let (mut literal, mut refs, mut i) = (0, Vec::new(), 0);
    let name_char = |c: u8| c == b'_' || c.is_ascii_alphanumeric();
    while i < b.len() {
        if b[i] != b'$' {
            literal += 1;
            i += 1;
            continue;
        }
        let rest = &t[i + 1..];
        if rest.starts_with('$') {
            literal += 1;
            i += 2;
            continue;
        }
        let (name, used) = match rest.strip_prefix('{').and_then(|r| r.split_once('}')) {
            Some((inner, _)) => (inner, inner.len() + 2),
            None => {
                let n = rest.bytes().take_while(|c| name_char(*c)).count();
                (&rest[..n], n)
            }
        };
        if name.is_empty() || !name.bytes().all(name_char) {
            // Not a reference: the `$` stays literal text.
            literal += 1;
            i += 1;
            continue;
        }
        refs.push(match name.parse::<usize>() {
            Ok(n) => TemplateRef::Index(n),
            Err(_) => TemplateRef::Name(name.to_string()),
        });
        i += 1 + used;
    }
    (literal, refs)
}

fn regex_fn(ev: &mut Evaluator, f: &str, a: &[Value]) -> R {
    if !matches!(f, "match" | "matches" | "replace" | "split") {
        return Ok(None);
    }
    let s = text(a, 0);
    let re = build_regex(ev, &text(a, 1), &s)?;
    match f {
        "match" => yes(Value::Bool(re.is_match(&s))),
        "matches" => str_array(ev, re.find_iter(&s).map(|m| m.as_str().to_string())),
        "split" => str_array(ev, re.split(&s).map(str::to_string)),
        _ => {
            let template = text(a, 2);
            let (literal_len, refs) = parse_template(&template);
            let mut out = String::new();
            let mut last = 0;
            for caps in re.captures_iter(&s) {
                let Some(whole) = caps.get(0) else { continue };
                out.push_str(&s[last..whole.start()]);
                // Bound the expansion before allocating it: the template's literal bytes plus
                // the length of every group it references. Reading the template is charged per match,
                // so a long one over many (even empty) matches stays bounded.
                ev.charge(template.len() as u64)?;
                ev.check_deadline()?;
                let group_len = |g: &TemplateRef| {
                    match g {
                        TemplateRef::Index(i) => caps.get(*i),
                        TemplateRef::Name(n) => caps.name(n),
                    }
                    .map_or(0, |m| m.len())
                };
                let grown = refs
                    .iter()
                    .map(group_len)
                    .fold(literal_len, usize::saturating_add);
                if out.len().saturating_add(grown) > MAX_STRING_BYTES {
                    return Err(EvalError::Limit);
                }
                caps.expand(&template, &mut out);
                last = whole.end();
            }
            out.push_str(&s[last..]);
            made(ev, out)
        }
    }
}

// ---- color ------------------------------------------------------------------------------------

/// The CSS colour names (`color.red`, ...), as lowercase name and `0xRRGGBB`.
const CSS_COLORS: &[(&str, u32)] = &[
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("grey", 0x808080),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];

/// The CSS colour names `color.<name>` knows (lowercase, in alphabetical order) and their
/// colours.
pub fn css_color_names() -> &'static [(&'static str, Rgba)] {
    static NAMES: std::sync::OnceLock<Vec<(&'static str, Rgba)>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        CSS_COLORS
            .iter()
            .map(|(n, rgb)| {
                let c = Rgba {
                    r: (rgb >> 16) as u8,
                    g: (rgb >> 8) as u8,
                    b: *rgb as u8,
                    a: 255,
                };
                (*n, c)
            })
            .collect()
    })
}

fn css_color(name: &str) -> Option<Rgba> {
    css_color_names()
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, c)| *c)
}

/// A colour from a colour value, a `#hex` string or a CSS name.
fn as_color(v: &Value) -> Option<Rgba> {
    match v {
        Value::Color(c) => Some(*c),
        Value::Str(s) => Rgba::parse(s.trim()).or_else(|| css_color(&s.trim().to_lowercase())),
        _ => None,
    }
}

fn channel(args: &[Value], i: usize) -> Result<u8, EvalError> {
    Ok(num(args, i)?.round().clamp(0.0, 255.0) as u8)
}

/// `color.rgba(r, g, b, a)` takes the alpha as 0-255, like the other channels.
fn color_fn(f: &str, a: &[Value]) -> R {
    let with_color = |member: &str| match as_color(arg(a, 0)) {
        Some(c) => {
            apply_member(&Value::Color(c), member, Some(a.get(1..).unwrap_or(&[]))).map(Some)
        }
        None => undetermined("not a color"),
    };
    match f {
        "rgb" => yes(Value::Color(Rgba {
            r: channel(a, 0)?,
            g: channel(a, 1)?,
            b: channel(a, 2)?,
            a: 255,
        })),
        "rgba" => yes(Value::Color(Rgba {
            r: channel(a, 0)?,
            g: channel(a, 1)?,
            b: channel(a, 2)?,
            a: channel(a, 3)?,
        })),
        "opacity" => with_color("opacity"),
        "lighten" | "light" => with_color("light"),
        "darken" | "dark" => with_color("dark"),
        "invert" => with_color("invert"),
        name => Ok(css_color(name).map(Value::Color)),
    }
}

// ---- image ------------------------------------------------------------------------------------

/// A glyph from a glyph value, a code point number, or a string such as `\uE0F3` or `A`.
fn as_glyph(v: &Value) -> Option<char> {
    match v {
        Value::Glyph(c) => Some(*c),
        Value::Number(n) => char::from_u32(*n as u32),
        Value::Str(s) => {
            let hex = ["\\u", "\\U", "\\x"].iter().find_map(|p| s.strip_prefix(p));
            match hex {
                Some(h) => u32::from_str_radix(h, 16).ok().and_then(char::from_u32),
                None => s.chars().next(),
            }
        }
        _ => None,
    }
}

fn image_color(v: &Value) -> Value {
    as_color(v).map_or_else(|| v.clone(), Value::Color)
}

fn image_size(v: &Value) -> Value {
    v.as_number().map_or_else(|| v.clone(), Value::Number)
}

fn glyph_array(a: &[Value], font: Option<&str>) -> Result<Value, EvalError> {
    let Some(glyph) = as_glyph(arg(a, 0)) else {
        return undetermined("not a glyph");
    };
    let font = match font {
        Some(f) => Value::Str(f.to_string()),
        None if a.len() > 3 => Value::Str(text(a, 3)),
        None => Value::Null,
    };
    Ok(Value::Array(vec![
        Value::Glyph(glyph),
        image_color(arg(a, 1)),
        image_size(arg(a, 2)),
        font,
    ]))
}

fn image_fn(ev: &mut Evaluator, f: &str, a: &[Value]) -> R {
    match f {
        "glyph" => done(ev, glyph_array(a, None)?),
        "segoe" => done(ev, glyph_array(a, Some("Segoe Fluent Icons"))?),
        "fluent" => done(ev, glyph_array(a, Some("Segoe Fluent Icons"))?),
        "mdl" => done(ev, glyph_array(a, Some("Segoe MDL2 Assets"))?),
        "svg" => made(ev, text(a, 0)),
        "svgf" => made(ev, format!("svgf:{}", text(a, 0))),
        "rect" => {
            let Some(c) = as_color(arg(a, 0)) else {
                return undetermined("not a color");
            };
            done(
                ev,
                Value::Array(vec![Value::Color(c), image_size(arg(a, 1))]),
            )
        }
        "res" => made(ev, format!("{},{}", text(a, 0), text(a, 1))),
        _ => Ok(None),
    }
}
