//! `ScenarioCtx`: the `Context` the preview evaluates against for a simulated right-click.

use crate::builtins::call_builtin;
use crate::eval::{Context, EvalError, Evaluator, utf16_len};
use crate::ids::id_info;
use crate::scenario::{BackOf, Scenario, Target};
use crate::system::System;
use crate::value::{IconRef, Rgba, Value};
use std::collections::HashMap;

/// The menu item under evaluation (`this`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThisItem {
    pub id: Option<String>,
    pub title: String,
    /// 0 item, 1 menu, 2 separator.
    pub kind: u8,
    pub pos: i32,
    pub count: usize,
    pub level: u32,
    pub parent_title: Option<String>,
    pub sys: bool,
}

pub struct ScenarioCtx<'a> {
    pub scenario: &'a Scenario,
    pub system: &'a dyn System,
    pub this: Option<ThisItem>,
    pub loc: &'a HashMap<String, String>,
    pub theme_dark: bool,
    pub image_colors: [Rgba; 3],
}

type R = Result<Value, EvalError>;

fn undetermined<T>(reason: impl Into<String>) -> Result<T, EvalError> {
    Err(EvalError::Undetermined(reason.into()))
}

fn unknown(name: &[&str]) -> R {
    undetermined(format!("unknown: {}", name.join(".")))
}

fn text(s: impl Into<String>) -> R {
    Ok(Value::Str(s.into()))
}

fn boolean(b: bool) -> R {
    Ok(Value::Bool(b))
}

fn number(n: impl Into<f64>) -> R {
    Ok(Value::Number(n.into()))
}

fn count_value(n: usize) -> R {
    Ok(Value::Number(n as f64))
}

/// One of the `path.*` string functions applied to `p` (empty stays empty).
fn path_part(ev: &mut Evaluator, f: &str, p: &str) -> Result<String, EvalError> {
    if p.is_empty() {
        return Ok(String::new());
    }
    let name = ["path".to_string(), f.to_string()];
    match call_builtin(ev, &name, &[Value::Str(p.to_string())]) {
        Some(r) => r.map(|v| v.to_text()),
        None => undetermined(format!("unknown: path.{f}")),
    }
}

fn quoted(p: &str) -> String {
    format!("\"{p}\"")
}

/// Namespaces that read the real machine (through `System`) or have side effects (stubbed).
const SYSTEM_NAMESPACES: &[&str] = &[
    "path",
    "io",
    "reg",
    "package",
    "appx",
    "uwp",
    "font",
    "msg",
    "command",
    "cmd",
    "clipboard",
    "input",
    "ini",
];

/// Windows versions with the first and last build of each.
const WINDOWS: &[(f64, u32, u32)] = &[
    (7.0, 7600, 9199),
    (8.0, 9200, 9599),
    (8.1, 9600, 10239),
    (10.0, 10240, 21999),
    (11.0, 22000, u32::MAX),
];

fn windows_range(version: f64) -> Option<(u32, u32)> {
    WINDOWS
        .iter()
        .find(|(v, ..)| (v - version).abs() < 1e-9)
        .map(|&(_, first, last)| (first, last))
}

/// `io.*` path segments that change the disk.
const IO_EFFECTS: &[&str] = &[
    "copy", "move", "delete", "rename", "write", "create", "append",
];

/// True when calling `name` with `nargs` arguments would act on the machine; the preview skips
/// the action, returns Null and flags the outcome.
fn is_side_effect(name: &[&str], nargs: usize) -> bool {
    match name {
        ["msg" | "command" | "cmd" | "input", ..] => true,
        ["clipboard" | "ini", "set"] => true,
        ["reg", f] => matches!(*f, "set" | "delete" | "create" | "write"),
        // `io.dt.created(p)` reads; `io.dt.created(p, time)` sets.
        ["io", "dt", ..] => nargs >= 2,
        ["io", rest @ ..] => rest.iter().any(|s| IO_EFFECTS.contains(s)),
        _ => false,
    }
}

/// What a path argument is asked about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PathQuery {
    Exists,
    IsDir,
    IsFile,
}

/// Where a path sits relative to the fake selection when `use_real_paths` is off.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// One of `scenario.paths` (true when its target is a directory).
    Own(bool),
    /// The folder holding a scenario path.
    Folder,
    /// Anything else under a scenario path or its folder: it does not exist.
    Fake,
    /// Unrelated to the selection: a real query.
    Outside,
}

/// Lowercased path components, with `\` and `/` alike and empty parts dropped.
fn components(p: &str) -> Vec<String> {
    p.trim()
        .split(['\\', '/'])
        .filter(|c| !c.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// True when `path` is `base` or below it, comparing whole components.
fn is_under(path: &[String], base: &[String]) -> bool {
    !base.is_empty() && path.starts_with(base)
}

const SYS_FOLDERS: &[&str] = &[
    "root",
    "dir",
    "bin",
    "bin32",
    "bin64",
    "prog",
    "prog32",
    "programdata",
    "appdata",
    "temp",
    "users",
    "templates",
];

const USER_FOLDERS: &[&str] = &[
    "home",
    "desktop",
    "documents",
    "downloads",
    "pictures",
    "music",
    "videos",
    "appdata",
    "localappdata",
    "temp",
    "profile",
    "sendto",
    "startmenu",
];

impl ScenarioCtx<'_> {
    fn first_path(&self) -> &str {
        self.scenario.paths.first().map_or("", String::as_str)
    }

    fn is_back(&self) -> bool {
        matches!(self.scenario.target, Target::Back(_))
    }

    fn is_dir_like(&self) -> bool {
        matches!(
            self.scenario.target,
            Target::Dir | Target::Drive(_) | Target::Back(_) | Target::Desktop
        )
    }

    fn dispatch(&self, ev: &mut Evaluator, name: &[String], args: Option<&[Value]>) -> R {
        // `.len` / `.length` work on any string member.
        if args.is_none()
            && let [prefix @ .., last] = name
            && !prefix.is_empty()
            && matches!(last.as_str(), "len" | "length")
        {
            match self.dispatch(ev, prefix, None) {
                Ok(Value::Str(s)) => return count_value(utf16_len(&s)),
                Err(EvalError::Undetermined(r)) if !r.starts_with("unknown") => {
                    return undetermined(r);
                }
                _ => {}
            }
        }
        let p: Vec<&str> = name.iter().map(String::as_str).collect();
        match p.as_slice() {
            ["sel", rest @ ..] => self.sel(ev, rest, args),
            ["this", rest @ ..] => self.this_member(rest, args),
            ["id", x] => Ok(Value::Id((*x).to_string())),
            ["id", x, "title"] | ["title", x] => match id_info(x) {
                Some(info) => text(info.title.clone()),
                None => undetermined("unknown id"),
            },
            ["id", x, "icon"] | ["icon", x] => Ok(Value::Icon(IconRef {
                name: (*x).to_string(),
                args: args.map(<[Value]>::to_vec).unwrap_or_default(),
            })),
            ["window" | "wnd", rest @ ..] => self.window(rest),
            ["process", rest @ ..] => self.process(rest),
            // `key(a, b, ...)`: true when every key is held; no keys is false.
            ["key" | "keys"] => match args {
                Some(a) => boolean(!a.is_empty() && a.iter().all(|k| self.key_held(&k.to_text()))),
                None => unknown(&p),
            },
            // A bare `key.shift` is the key's name, the form `key(key.shift, ...)` consumes;
            // `key.shift()` and `keys.shift` are the held state.
            ["key", k] if args.is_none() => text(*k),
            ["key" | "keys", k] => boolean(self.key_held(k)),
            ["sys", rest @ ..] => self.sys(rest, args),
            ["user", rest @ ..] => self.user(rest),
            ["app", rest @ ..] => self.app(ev, rest),
            ["theme", rest @ ..] => self.theme(rest),
            ["loc", rest @ ..] if !rest.is_empty() => {
                let key = rest.join(".");
                match self.loc.get(&key) {
                    Some(t) => text(t.clone()),
                    None => text(key.replace('_', " ")),
                }
            }
            ["sep", "top"] => text("before"),
            ["sep", "bottom"] => text("after"),
            [
                "mode" | "vis" | "sep" | "pos" | "view" | "tip" | "type",
                rest @ ..,
            ] if !rest.is_empty() => text(rest.join(".")),
            ["effect", e] => match *e {
                "none" => number(0),
                "transparent" => number(1),
                "blur" => number(2),
                "acrylic" => number(3),
                "mica" => number(4),
                "tabbed" => number(5),
                _ => unknown(&p),
            },
            ["image", "color1"] => Ok(Value::Color(self.image_colors[0])),
            ["image", "color2"] => Ok(Value::Color(self.image_colors[1])),
            ["image", "color3"] => Ok(Value::Color(self.image_colors[2])),
            [ns, ..] if SYSTEM_NAMESPACES.contains(ns) => self.system_call(ev, &p, args),
            _ => unknown(&p),
        }
    }

    // ---- path, io, reg, package, font, side effects -----------------------------------------

    fn system_call(&self, ev: &mut Evaluator, p: &[&str], args: Option<&[Value]>) -> R {
        let a = args.unwrap_or_default();
        if is_side_effect(p, a.len()) {
            ev.mark_side_effect();
            return Ok(Value::Null);
        }
        let first = a.first().map(Value::to_text).unwrap_or_default();
        match p {
            ["path", "exists"] | ["io", "exists" | "file" | "dir", "exists"] | ["io", "exists"] => {
                let q = match p {
                    ["io", "dir", "exists"] => PathQuery::IsDir,
                    ["io", "file", "exists"] => PathQuery::IsFile,
                    _ => PathQuery::Exists,
                };
                boolean(self.path_query(&first, q)?)
            }
            ["path", "isdir"] => boolean(self.path_query(&first, PathQuery::IsDir)?),
            ["path", "isfile"] => boolean(self.path_query(&first, PathQuery::IsFile)?),
            ["io", "attributes"] => number(self.attributes(&first)?),
            [
                "io",
                "attribute",
                k @ ("hidden" | "system" | "readonly" | "archive"),
            ] => {
                let bit = match *k {
                    "readonly" => 0x1,
                    "hidden" => 0x2,
                    "system" => 0x4,
                    _ => 0x20,
                };
                // `io.attribute.hidden(bits)` tests bits from `io.attributes(path)`.
                let bits = match a.first() {
                    Some(Value::Number(n)) if n.is_finite() && *n >= 0.0 => *n as u32,
                    _ => self.attributes(&first)?,
                };
                boolean(bits & bit != 0)
            }
            ["package" | "appx" | "uwp", "exists"] => {
                boolean(self.system.package_path(&first).is_some())
            }
            ["package" | "appx" | "uwp", "path"] => Ok(self
                .system
                .package_path(&first)
                .map_or(Value::Null, Value::Str)),
            ["reg", "get"] => {
                let value = a.get(1).map(Value::to_text).unwrap_or_default();
                Ok(self.system.reg_get(&first, &value).unwrap_or(Value::Null))
            }
            ["reg", "exists"] => {
                // One argument asks for the key. As in Shell, an empty name is never a value.
                let value = a.get(1).map(Value::to_text);
                boolean(
                    !first.trim().is_empty()
                        && value.as_deref() != Some("")
                        && self.system.reg_exists(&first, value.as_deref()),
                )
            }
            ["font", "exists"] => boolean(self.system.font_exists(&first)),
            // Getters such as `clipboard.get`, `ini.get`, `io.dt.created(p)`.
            _ => undetermined(format!("system query: {}", p.join("."))),
        }
    }

    /// Refuses a path that could leave the machine before anything asks about it.
    fn local_only(&self, p: &str) -> Result<(), EvalError> {
        if self.system.is_remote(p) {
            return undetermined("network path not queried");
        }
        Ok(())
    }

    /// Where `raw` sits relative to the fake selection (see [`Scope`]).
    fn scope(&self, raw: &str) -> Scope {
        let want = components(raw);
        let mut scope = Scope::Outside;
        for sp in &self.scenario.paths {
            let own = components(sp);
            if own == want {
                return Scope::Own(self.scenario.target != Target::File);
            }
            // A drive root (or a file directly on one) never fakes the whole drive.
            if own.len() <= 1 {
                continue;
            }
            if is_under(&want, &own) {
                scope = Scope::Fake;
            }
            let folder = &own[..own.len() - 1];
            if folder == want.as_slice() {
                return Scope::Folder;
            }
            if folder.len() > 1 && is_under(&want, folder) {
                scope = Scope::Fake;
            }
        }
        scope
    }

    /// `path.exists` and friends. Without `use_real_paths` the fake selection is answered from
    /// the scenario and never reaches `System`; every other path is a real, read-only query.
    /// Network and device paths are never queried (see [`System::is_remote`]).
    fn path_query(&self, raw: &str, q: PathQuery) -> Result<bool, EvalError> {
        if raw.trim().is_empty() {
            return Ok(false);
        }
        if !self.scenario.use_real_paths {
            match (self.scope(raw), q) {
                (Scope::Outside, _) => {}
                (Scope::Fake, _) => return Ok(false),
                (Scope::Folder, PathQuery::IsFile) => return Ok(false),
                (Scope::Folder, _) => return Ok(true),
                (Scope::Own(_), PathQuery::Exists) => return Ok(true),
                (Scope::Own(dir), PathQuery::IsDir) => return Ok(dir),
                (Scope::Own(dir), PathQuery::IsFile) => return Ok(!dir),
            }
        }
        self.local_only(raw)?;
        Ok(match q {
            PathQuery::Exists => self.system.path_exists(raw),
            PathQuery::IsDir => self.system.is_dir(raw),
            PathQuery::IsFile => self.system.path_exists(raw) && !self.system.is_dir(raw),
        })
    }

    /// `FILE_ATTRIBUTE_*` bits of a path; 0 for the fake selection unless the scenario uses
    /// real paths.
    fn attributes(&self, path: &str) -> Result<u32, EvalError> {
        if path.is_empty() || (!self.scenario.use_real_paths && self.scope(path) != Scope::Outside)
        {
            return Ok(0);
        }
        self.local_only(path)?;
        Ok(self.system.attributes(path).unwrap_or(0))
    }

    // ---- sel --------------------------------------------------------------------------------

    fn sel(&self, ev: &mut Evaluator, rest: &[&str], args: Option<&[Value]>) -> R {
        let path = self.first_path();
        let file_name = |ev: &mut Evaluator| {
            if self.scenario.target == Target::File {
                path_part(ev, "name", path)
            } else {
                Ok(String::new())
            }
        };
        match rest {
            [] => {
                let a = args.unwrap_or_default();
                let quote = a.first().is_none_or(Value::truthy);
                let sep = a.get(1).map_or_else(|| " ".to_string(), Value::to_text);
                let parts: Vec<String> = self
                    .scenario
                    .paths
                    .iter()
                    .map(|p| if quote { quoted(p) } else { p.clone() })
                    .collect();
                text(parts.join(&sep))
            }
            ["path", f @ ("name" | "title" | "quote" | "raw")] => self.sel(ev, &[f], None),
            ["path" | "raw" | "short"] => text(path),
            ["quote"] => text(quoted(path)),
            ["name"] => text(path_part(ev, "name", path)?),
            ["title"] => text(path_part(ev, "title", path)?),
            ["dir"] if self.is_dir_like() => text(path),
            ["dir" | "parent" | "location"] => text(path_part(ev, "parent", path)?),
            ["curdir"] if self.is_back() => text(path),
            ["curdir"] => text(path_part(ev, "parent", path)?),
            ["root"] => text(path_part(ev, "root", path)?),
            ["count"] => count_value(self.scenario.sel_count()),
            ["paths"] => Ok(Value::Array(
                self.scenario
                    .paths
                    .iter()
                    .map(|p| Value::Str(p.clone()))
                    .collect(),
            )),
            ["path", "get"] | ["get"] => {
                let i = args
                    .and_then(|a| a.first())
                    .and_then(Value::as_number)
                    .filter(|n| *n >= 0.0)
                    .map_or(usize::MAX, |n| n as usize);
                text(self.scenario.paths.get(i).cloned().unwrap_or_default())
            }
            // file 1, dir 2, drive 3, back/desktop 4, anything else 0.
            ["type"] => number(match self.scenario.target {
                Target::File => 1,
                Target::Dir => 2,
                Target::Drive(_) => 3,
                Target::Back(_) | Target::Desktop => 4,
                _ => 0,
            }),
            ["mode"] => text(self.scenario.sel_mode()),
            ["back"] => boolean(self.is_back()),
            ["file"] | ["file", "name"] => text(file_name(ev)?),
            ["file", "title"] => {
                let n = file_name(ev)?;
                text(path_part(ev, "title", &n)?)
            }
            ["file", "ext"] => {
                let n = file_name(ev)?;
                text(path_part(ev, "ext", &n)?)
            }
            ["file", "quote"] => text(quoted(&file_name(ev)?)),
            ["lnk"] => {
                let is_lnk = path_part(ev, "ext", path)?.eq_ignore_ascii_case(".lnk");
                if !(is_lnk && self.scenario.use_real_paths) {
                    return boolean(false);
                }
                self.local_only(path)?;
                boolean(self.system.path_exists(path))
            }
            ["readonly"] => boolean(self.attributes(path)? & 0x1 != 0),
            ["hidden"] => boolean(self.attributes(path)? & 0x2 != 0),
            _ => {
                let mut full = vec!["sel"];
                full.extend_from_slice(rest);
                unknown(&full)
            }
        }
    }

    // ---- this -------------------------------------------------------------------------------

    fn this_member(&self, rest: &[&str], args: Option<&[Value]>) -> R {
        let full = || {
            let mut f = vec!["this"];
            f.extend_from_slice(rest);
            f
        };
        let Some(this) = &self.this else {
            return undetermined("no item context");
        };
        match rest {
            ["id"] => match args {
                Some(a) => {
                    let mine = this.id.as_deref().unwrap_or_default();
                    boolean(
                        !mine.is_empty()
                            && a.iter().any(|v| v.to_text().eq_ignore_ascii_case(mine)),
                    )
                }
                None => Ok(Value::Id(this.id.clone().unwrap_or_default())),
            },
            ["title"] => text(this.title.clone()),
            ["name"] => text(this.title.replace('&', "")),
            ["type"] => number(this.kind),
            ["pos"] => number(this.pos),
            ["count"] => count_value(this.count),
            ["level"] => number(this.level),
            ["parent"] | ["parent", "title" | "name"] => {
                text(this.parent_title.clone().unwrap_or_default())
            }
            ["sys"] => boolean(this.sys),
            ["disabled"] => boolean(false),
            _ => unknown(&full()),
        }
    }

    // ---- window, process, key ---------------------------------------------------------------

    fn window(&self, rest: &[&str]) -> R {
        let t = self.scenario.target;
        match rest {
            ["is_taskbar"] => boolean(t == Target::Taskbar),
            ["is_desktop"] => boolean(matches!(t, Target::Desktop | Target::Back(BackOf::Desktop))),
            ["is_explorer"] => boolean(matches!(
                t,
                Target::File | Target::Dir | Target::Drive(_) | Target::Back(_)
            )),
            ["is_edit"] => boolean(t == Target::Edit),
            ["is_start"] => boolean(t == Target::Start),
            ["is_titlebar"] => boolean(t == Target::TitleBar),
            ["is_tree" | "is_side" | "is_nav"] => boolean(false),
            ["name"] => text(if t == Target::Taskbar {
                "Shell_TrayWnd"
            } else {
                "CabinetWClass"
            }),
            _ => {
                let mut full = vec!["window"];
                full.extend_from_slice(rest);
                unknown(&full)
            }
        }
    }

    fn process(&self, rest: &[&str]) -> R {
        let name = &self.scenario.process;
        match rest {
            ["name"] => text(name.clone()),
            ["is_explorer"] => boolean(name.eq_ignore_ascii_case("explorer")),
            ["id"] => number(0),
            ["path"] => text(format!(r"C:\Windows\{name}.exe")),
            _ => {
                let mut full = vec!["process"];
                full.extend_from_slice(rest);
                unknown(&full)
            }
        }
    }

    fn key_held(&self, key: &str) -> bool {
        let k = &self.scenario.keys;
        match key {
            "shift" | "lshift" | "rshift" => k.shift,
            "ctrl" | "control" | "lctrl" | "rctrl" | "lcontrol" | "rcontrol" => k.ctrl,
            "alt" | "lalt" | "ralt" => k.alt,
            "win" | "lwin" | "rwin" => k.win,
            "lbutton" => k.lbutton,
            "rbutton" => k.rbutton,
            _ => false,
        }
    }

    // ---- sys, user, app, theme --------------------------------------------------------------

    fn folder(&self, key: &str, full: &str) -> R {
        match self.system.known_folder(key) {
            Some(p) => text(p),
            None => undetermined(format!("system query: {full}")),
        }
    }

    fn sys(&self, rest: &[&str], args: Option<&[Value]>) -> R {
        let build = self.scenario.windows_build;
        match rest {
            [v @ ("is7" | "is8" | "is81" | "is8_1" | "is10" | "is11")] => {
                let version = match *v {
                    "is7" => 7.0,
                    "is8" => 8.0,
                    "is81" | "is8_1" => 8.1,
                    "is10" => 10.0,
                    _ => 11.0,
                };
                boolean(windows_range(version).is_some_and(|(a, b)| (a..=b).contains(&build)))
            }
            [f @ ("isorgreater" | "isorearlier")] => {
                let Some(v) = args.and_then(|a| a.first()).and_then(Value::as_number) else {
                    return undetermined("not a number");
                };
                let Some((first, last)) = windows_range(v) else {
                    return undetermined("unknown windows version");
                };
                boolean(if *f == "isorgreater" {
                    build >= first
                } else {
                    build <= last
                })
            }
            ["ver"] => text(format!("10.0.{build}")),
            ["ver", "major"] => number(10),
            ["ver", "minor"] => number(0),
            ["ver", "build"] => number(build),
            ["dark"] => boolean(self.scenario.dark),
            ["lang"] => text("en-US"),
            ["is64"] => boolean(true),
            ["name"] => match self.system.env("COMPUTERNAME") {
                Some(n) => text(n),
                None => undetermined("system query: sys.name"),
            },
            ["var"] => {
                let name = args
                    .and_then(|a| a.first())
                    .map(Value::to_text)
                    .unwrap_or_default();
                self.env_var(&name)
            }
            ["var", name] => self.env_var(name),
            ["datetime"] => undetermined("time"),
            // `sys.appdata` is the machine-wide one; `user.appdata` is the roaming profile.
            ["appdata"] => self.folder("programdata", "sys.appdata"),
            [f] if SYS_FOLDERS.contains(f) => self.folder(f, &format!("sys.{f}")),
            _ => {
                let mut full = vec!["sys"];
                full.extend_from_slice(rest);
                unknown(&full)
            }
        }
    }

    fn env_var(&self, name: &str) -> R {
        Ok(self.system.env(name).map_or(Value::Null, Value::Str))
    }

    fn user(&self, rest: &[&str]) -> R {
        match rest {
            ["name"] => match self.system.env("USERNAME") {
                Some(n) => text(n),
                None => undetermined("system query: user.name"),
            },
            ["dir"] => self.folder("profile", "user.dir"),
            [f] if USER_FOLDERS.contains(f) => self.folder(f, &format!("user.{f}")),
            _ => {
                let mut full = vec!["user"];
                full.extend_from_slice(rest);
                unknown(&full)
            }
        }
    }

    fn app(&self, ev: &mut Evaluator, rest: &[&str]) -> R {
        let dir = self.scenario.install_dir.trim_end_matches('\\');
        match rest {
            ["dir"] => text(self.scenario.install_dir.clone()),
            ["cfg"] => text(format!(r"{dir}\shell.nss")),
            ["exe"] => text(format!(r"{dir}\shell.exe")),
            ["dll"] => text(format!(r"{dir}\shell.dll")),
            ["name"] => text("Shell"),
            ["ver"] => text("1.9.18"),
            ["is64"] => boolean(true),
            ["reload" | "unload"] => {
                ev.mark_side_effect();
                Ok(Value::Null)
            }
            ["about"] => undetermined("system query: app.about"),
            _ => {
                let mut full = vec!["app"];
                full.extend_from_slice(rest);
                unknown(&full)
            }
        }
    }

    fn theme(&self, rest: &[&str]) -> R {
        match rest {
            ["isdark"] => boolean(self.theme_dark),
            ["islight"] => boolean(!self.theme_dark),
            ["dpi"] => number(96),
            ["ishighcontrast"] => boolean(false),
            _ => {
                let mut full = vec!["theme"];
                full.extend_from_slice(rest);
                unknown(&full)
            }
        }
    }
}

impl Context for ScenarioCtx<'_> {
    fn call(&self, ev: &mut Evaluator, name: &[String], args: &[Value]) -> R {
        if let Some(r) = call_builtin(ev, name, args) {
            return r;
        }
        self.dispatch(ev, name, Some(args))
    }

    fn member(&self, ev: &mut Evaluator, name: &[String]) -> R {
        if let Some(r) = call_builtin(ev, name, &[]) {
            return r;
        }
        self.dispatch(ev, name, None)
    }
}
