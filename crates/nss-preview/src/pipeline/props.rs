//! The properties of an entry or rule, evaluated onto a menu row.

use crate::icons::{command_exe, icon_file};
use crate::matchers::FindPattern;
use crate::tree::{MenuNode, VisState};
use nss_eval::{Target, Value};
use nss_model::{Entry, PropValue};
use nss_syntax::SyntaxNode;

use super::decls::literal_text;
use super::{B, Builder, Cond, Place, Pos, Vis};
use crate::tree::ONLY_REAL;

/// A property as written.
pub(crate) enum Prop {
    Absent,
    Bare,
    Val(SyntaxNode),
}

pub(crate) fn prop_of(entry: &Entry, name: &str) -> Prop {
    match entry.prop(name).map(|p| (p.has_assign(), p.value())) {
        None => Prop::Absent,
        Some((_, PropValue::Expr(n) | PropValue::Block(n))) => Prop::Val(n),
        Some((true, PropValue::Bare)) => Prop::Absent,
        Some((false, PropValue::Bare)) => Prop::Bare,
    }
}

pub(crate) fn raw(n: &SyntaxNode) -> String {
    n.text().to_string().trim().to_string()
}

/// Lowercase with `&` removed, as titles are compared.
pub(super) fn clean(s: &str) -> String {
    s.replace('&', "").trim().to_lowercase()
}

pub(super) fn target_label(t: Target) -> &'static str {
    match t {
        Target::File => "File",
        Target::Dir => "Folder",
        Target::Drive(_) => "Drive",
        Target::Back(_) => "Background",
        Target::Desktop => "Desktop",
        Target::Taskbar => "Taskbar",
        Target::RecycleBin => "Recycle Bin",
        Target::Namespace => "Namespace",
        Target::Computer => "Computer",
        Target::TitleBar => "Title bar",
        Target::Edit => "Edit",
        Target::Start => "Start",
    }
}

/// Splits a title at its first tab into title and keys. A `\t` written in a "…" string is a tab
/// by now; any other backslash is text (`C:\tools`).
pub(super) fn split_tab(text: &str) -> (String, Option<String>) {
    match text.split_once(['\t', '\u{8}']) {
        Some((title, keys)) => {
            let keys = keys.trim();
            (
                title.trim_end().to_string(),
                (!keys.is_empty()).then(|| keys.to_string()),
            )
        }
        None => (text.to_string(), None),
    }
}

pub(super) fn set_title(n: &mut MenuNode, text: &str) {
    let (title, keys) = split_tab(text);
    n.title = title;
    if keys.is_some() {
        n.keys = keys;
    }
}

/// A numeric position; -1 to -5 are Shell's numbers for the named ones.
pub(super) fn index_pos(n: f64) -> Pos {
    match n as i64 {
        -1 => Pos::Bottom,
        -2 => Pos::Top,
        -3 => Pos::Middle,
        -4 | -5 => Pos::Auto,
        n => Pos::Index(n),
    }
}

pub(super) fn parse_pos(v: &Value) -> Option<Pos> {
    match v {
        Value::Number(n) => Some(index_pos(*n)),
        Value::Str(s) => {
            let lower = s.trim().to_lowercase();
            Some(match lower.as_str() {
                "top" => Pos::Top,
                "bottom" => Pos::Bottom,
                "middle" => Pos::Middle,
                "auto" | "" => Pos::Auto,
                _ if lower.starts_with("indexof:") => {
                    let rest = s.trim().get("indexof:".len()..).unwrap_or_default();
                    let (n, title) = rest.split_once(':').unwrap_or(("0", rest));
                    let (n, fallback) = n.split_once(',').unwrap_or((n, ""));
                    let fallback = parse_pos(&Value::Str(fallback.to_string()));
                    Pos::After(
                        n.trim().parse().unwrap_or(0),
                        title.to_string(),
                        Box::new(fallback.unwrap_or(Pos::Auto)),
                    )
                }
                _ => v.as_number().map_or(Pos::Auto, index_pos),
            })
        }
        _ => None,
    }
}

pub(super) fn parse_sep(v: &Value) -> Option<(bool, bool)> {
    match v {
        Value::Bool(true) => Some((true, true)),
        Value::Str(s) => match s.trim().to_lowercase().as_str() {
            "top" | "before" => Some((true, false)),
            "bottom" | "after" => Some((false, true)),
            "both" => Some((true, true)),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn parse_vis(v: &Value, source: &str) -> Vis {
    match v {
        Value::Bool(false) => Vis::Hide(format!("Visibility: {source} is false")),
        Value::Number(n) if *n == 0.0 => Vis::Hide(format!("Visibility: {source} is false")),
        Value::Str(s) => match s.trim().to_lowercase().as_str() {
            "remove" | "hidden" => Vis::Hide(format!("Visibility is {}", s.trim().to_lowercase())),
            "disable" | "disabled" => Vis::Disabled,
            "static" | "label" => Vis::Label,
            _ => Vis::Normal,
        },
        _ => Vis::Normal,
    }
}

impl<'a> Builder<'a> {
    // ---- evaluating properties ----

    /// The value of `n`, or `None` after noting why it is undetermined on `b`.
    pub(super) fn value_of(&mut self, n: &SyntaxNode, b: &mut B, label: &str) -> Option<Value> {
        let out = self.ev.eval(n);
        b.n.side_effect |= out.side_effect;
        match out.undetermined {
            Some(r) => {
                b.n.undetermined.push(format!("{label}: {r}"));
                None
            }
            None => Some(out.value),
        }
    }

    pub(super) fn cond(&mut self, n: &SyntaxNode) -> Cond {
        let out = self.ev.eval(n);
        if out.side_effect {
            Cond::SideEffect
        } else if let Some(r) = out.undetermined {
            Cond::Unknown(r)
        } else if out.value.truthy() {
            Cond::Yes
        } else {
            Cond::No
        }
    }

    pub(super) fn eval_title(&mut self, n: &SyntaxNode, b: &mut B) {
        let out = self.ev.eval(n);
        b.n.side_effect |= out.side_effect;
        let text = match out.undetermined {
            Some(r) => {
                b.n.undetermined.push(format!("title: {r}"));
                literal_text(n).unwrap_or_else(|| raw(n))
            }
            // A title that only had a side effect shows its source, so the item is not dropped.
            None if out.side_effect && out.value.to_text().is_empty() => raw(n),
            None => out.value.to_text(),
        };
        // `title=''` means unset.
        if !text.is_empty() {
            set_title(&mut b.n, &text);
        }
    }

    /// Evaluates the properties shared by `modify` rules and new entries. `with_title` is false
    /// for new entries, whose title is evaluated first so the filters can see `this.title`.
    /// Returns the reason when `vis` hides the node.
    pub(super) fn apply_props(
        &mut self,
        entry: &Entry,
        b: &mut B,
        with_title: bool,
        is_new: bool,
    ) -> Option<String> {
        let on = |switch: bool| is_new || switch;
        let title = on(self.switches.title);
        let visibility = on(self.switches.visibility);
        if with_title
            && title
            && let Prop::Val(n) = prop_of(entry, "title")
        {
            self.eval_title(&n, b);
        }
        match prop_of(entry, "image") {
            // A bare `image` and `image=cmd` both take the icon from the command.
            Prop::Bare => {
                b.n.image_from_cmd = true;
                b.n.image = self.command_icon(entry).map(Value::Str);
            }
            Prop::Val(n) if raw(&n).eq_ignore_ascii_case("cmd") => {
                b.n.image_from_cmd = true;
                b.n.image = self.command_icon(entry).map(Value::Str);
            }
            Prop::Val(n) => {
                if let Some(v) = self.value_of(&n, b, "image") {
                    b.n.image_from_cmd = false;
                    b.n.image = match v {
                        Value::Null => None,
                        Value::Str(ref s) if s.trim().eq_ignore_ascii_case("none") => None,
                        other => Some(other),
                    };
                }
            }
            Prop::Absent => {}
        }
        if let Prop::Val(n) = prop_of(entry, "tip")
            && let Some(v) = self.value_of(&n, b, "tip")
        {
            let text = match &v {
                Value::Array(items) => items.first().map(Value::to_text).unwrap_or_default(),
                other => other.to_text(),
            };
            b.n.tip = (!text.is_empty()).then_some(text);
        }
        if let Prop::Val(n) = prop_of(entry, "keys")
            && let Some(v) = self.value_of(&n, b, "keys")
        {
            let text = v.to_text();
            if !text.is_empty() {
                b.n.keys = Some(text);
            }
        }
        match prop_of(entry, "checked") {
            Prop::Bare => {
                b.n.checked = 1;
                b.n.evaluated.push(("checked".into(), "✓".into()));
            }
            Prop::Val(n) => {
                let seen = b.n.undetermined.len();
                if let Some(v) = self.value_of(&n, b, "checked") {
                    b.n.checked = v
                        .as_number()
                        .map_or(u8::from(v.truthy()), |n| n.clamp(0.0, 2.0) as u8);
                    let text = if b.n.checked == 0 { "✗" } else { "✓" };
                    b.n.evaluated.push(("checked".into(), text.into()));
                } else if let Some(r) = b.n.undetermined.get(seen) {
                    let r = r.strip_prefix("checked: ").unwrap_or(r);
                    let text = format!("can't evaluate: {r}");
                    b.n.evaluated.push(("checked".into(), text));
                }
            }
            Prop::Absent => {}
        }
        if is_new {
            for (name, slot) in [("default", 0), ("col", 1), ("expanded", 2)] {
                let flag = match prop_of(entry, name) {
                    Prop::Bare => Some(true),
                    Prop::Val(n) => self.value_of(&n, b, name).map(|v| v.truthy()),
                    Prop::Absent => None,
                };
                if let Some(f) = flag {
                    match slot {
                        0 => b.n.default = f,
                        1 => b.n.col = f,
                        _ => b.n.expanded = f,
                    }
                }
            }
        }
        let hide = visibility.then(|| self.apply_vis(entry, b)).flatten();
        self.record_place(entry, b, is_new);
        hide
    }

    /// The file a bare `image` takes its icon from: the program of the entry's command. The
    /// typed commands and a bare `cmd` (its args run through cmd.exe) name their shell; a `cmd`
    /// value is evaluated (quietly: a command that cannot be decided, or that has a side effect,
    /// just gives no icon) and resolved by [`command_exe`]. Runs once per build, through the
    /// build's memoised system.
    pub(super) fn command_icon(&mut self, entry: &Entry) -> Option<String> {
        let system = self.ctx.env.system;
        let root = || system.env("SystemRoot");
        let typed = |name| !matches!(prop_of(entry, name), Prop::Absent);
        let cmd = prop_of(entry, "cmd");
        if typed("cmd-line") || matches!(cmd, Prop::Bare) {
            return icon_file(&format!(r"{}\System32\cmd.exe", root()?), system);
        }
        if typed("cmd-ps") {
            let ps = format!(
                r"{}\System32\WindowsPowerShell\v1.0\powershell.exe",
                root()?
            );
            return icon_file(&ps, system);
        }
        if typed("cmd-pwsh") {
            return icon_file(&system.which("pwsh.exe")?, system);
        }
        if typed("cmd-shell") || typed("cmd-explorer") {
            return icon_file(&format!(r"{}\explorer.exe", root()?), system);
        }
        let Prop::Val(n) = cmd else {
            return None;
        };
        let out = self.ev.eval(&n);
        if out.undetermined.is_some() || out.side_effect {
            return None;
        }
        command_exe(&out.value.to_text(), system)
    }

    /// R13: a new entry's `find` filters on the selected paths (all of them must match).
    /// Returns the reason when it hides the entry; an undetermined `find` keeps it.
    pub(super) fn apply_find(&mut self, entry: &Entry, b: &mut B) -> Option<String> {
        let Prop::Val(n) = prop_of(entry, "find") else {
            return None;
        };
        let seen = b.n.undetermined.len();
        let Some(value) = self.value_of(&n, b, "Find") else {
            if let Some(r) = b.n.undetermined.get(seen) {
                let r = r.strip_prefix("Find: ").unwrap_or(r);
                let text = format!("can't evaluate: {r}");
                b.n.evaluated.push(("find".into(), text));
            }
            return None;
        };
        let text = value.to_text();
        // An empty pattern (or one that only had a side effect) filters nothing.
        if text.trim().is_empty() {
            return None;
        }
        let pattern = FindPattern::parse(&text);
        let paths = &self.scenario.paths;
        if paths.is_empty() {
            b.n.evaluated
                .push(("find".into(), "✗ nothing is selected".into()));
            return Some(format!("find '{text}': nothing is selected"));
        }
        if paths.iter().all(|p| pattern.matches_path(p)) {
            b.n.evaluated.push(("find".into(), "✓".into()));
            None
        } else {
            b.n.evaluated.push(("find".into(), "✗".into()));
            Some(format!("find '{text}' doesn't match the selection"))
        }
    }

    pub(super) fn apply_vis(&mut self, entry: &Entry, b: &mut B) -> Option<String> {
        let Prop::Val(n) = prop_of(entry, "vis") else {
            return None;
        };
        let out = self.ev.eval(&n);
        if out.side_effect {
            b.n.side_effect = true;
            b.n.evaluated.push(("vis".into(), ONLY_REAL.into()));
            return None;
        }
        if let Some(r) = out.undetermined {
            b.n.evaluated
                .push(("vis".into(), format!("can't evaluate: {r}")));
            b.n.undetermined.push(format!("Visibility: {r}"));
            return None;
        }
        b.n.evaluated.push(("vis".into(), out.value.to_text()));
        match parse_vis(&out.value, &raw(&n)) {
            Vis::Hide(why) => Some(why),
            Vis::Disabled => {
                b.n.state = VisState::Disabled;
                None
            }
            Vis::Label => {
                b.n.state = VisState::Label;
                None
            }
            Vis::Normal => {
                b.n.state = VisState::Normal;
                None
            }
        }
    }

    pub(super) fn record_place(&mut self, entry: &Entry, b: &mut B, is_new: bool) {
        let on = |switch: bool| is_new || switch;
        b.place = Place::default();
        if on(self.switches.parent)
            && let Prop::Val(n) = prop_of(entry, "menu")
        {
            b.place.menu = self.value_of(&n, b, "menu").map(|v| v.to_text());
        }
        if on(self.switches.position)
            && let Prop::Val(n) = prop_of(entry, "pos")
        {
            b.place.pos = self.value_of(&n, b, "pos").and_then(|v| parse_pos(&v));
        }
        if on(self.switches.separator) {
            b.place.sep = match prop_of(entry, "sep") {
                Prop::Bare => Some((true, true)),
                Prop::Val(n) => self.value_of(&n, b, "sep").and_then(|v| parse_sep(&v)),
                Prop::Absent => None,
            };
        }
    }

    pub(super) fn text_prop(&mut self, entry: &Entry, name: &str) -> Result<Option<String>, ()> {
        match prop_of(entry, name) {
            Prop::Val(n) => {
                let out = self.ev.eval(&n);
                if out.undetermined.is_some() {
                    Err(())
                } else {
                    Ok(Some(out.value.to_text()))
                }
            }
            _ => Ok(None),
        }
    }
}
