//! The Windows items shown for each kind of target, from `data/system-items.toml`.

use nss_eval::{Target, id_info};
use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysItem {
    pub id: Option<String>,
    pub title: String,
    pub glyph: Option<char>,
    pub sep: bool,
    pub sub: Vec<SysItem>,
}

#[derive(Deserialize)]
struct Table {
    menu: Vec<Menu>,
}

#[derive(Deserialize)]
struct Menu {
    target: Vec<String>,
    builds: Option<String>,
    #[serde(default)]
    item: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    id: Option<String>,
    title: Option<String>,
    builds: Option<String>,
    #[serde(default)]
    sep: bool,
    /// Windows shows the row only while Shift is held ("extended" verbs).
    #[serde(default)]
    extended: bool,
    #[serde(default)]
    sub: Vec<String>,
}

/// An inclusive range of Windows builds; `None` ends are open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Builds {
    from: Option<u32>,
    to: Option<u32>,
}

impl Builds {
    /// `"22000.."`, `"..21999"` or `"19041..19045"`; no text is every build.
    fn parse(text: Option<&str>) -> Result<Builds, String> {
        let Some(text) = text else {
            return Ok(Builds::default());
        };
        let (from, to) = text
            .split_once("..")
            .ok_or_else(|| format!("builds `{text}` is not `from..to`"))?;
        let end = |s: &str| -> Result<Option<u32>, String> {
            let s = s.trim();
            if s.is_empty() {
                Ok(None)
            } else {
                s.parse()
                    .map(Some)
                    .map_err(|_| format!("builds `{text}` has a bad number"))
            }
        };
        Ok(Builds {
            from: end(from)?,
            to: end(to)?,
        })
    }

    fn contains(self, build: u32) -> bool {
        self.from.is_none_or(|f| build >= f) && self.to.is_none_or(|t| build <= t)
    }
}

/// One table: its target keys, its build range, and its rows with theirs.
struct SysMenu {
    keys: Vec<String>,
    builds: Builds,
    items: Vec<TableRow>,
}

/// A row with the builds it applies to and whether it needs Shift.
struct TableRow {
    builds: Builds,
    extended: bool,
    item: SysItem,
}

static TABLE: OnceLock<Vec<SysMenu>> = OnceLock::new();

/// "documents_folder" -> "Documents folder", for submenu entries that have no id of their own.
fn humanize(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn build(id: &str, title: Option<String>, sub: Vec<SysItem>) -> SysItem {
    let info = id_info(id);
    SysItem {
        id: Some(id.to_lowercase()),
        title: title
            .or_else(|| info.map(|i| i.title.clone()))
            .unwrap_or_else(|| humanize(id)),
        glyph: info.and_then(|i| i.glyph),
        sep: false,
        sub,
    }
}

fn convert(row: Row) -> Result<TableRow, String> {
    let extended = row.extended;
    let builds = Builds::parse(row.builds.as_deref())?;
    if row.sep {
        let sep = SysItem {
            id: None,
            title: String::new(),
            glyph: None,
            sep: true,
            sub: Vec::new(),
        };
        return Ok(TableRow {
            builds,
            extended,
            item: sep,
        });
    }
    let id = row
        .id
        .filter(|i| !i.is_empty())
        .ok_or("system-items row has neither `id` nor `sep`")?;
    let sub = row
        .sub
        .iter()
        .map(|s| {
            if id_info(s).is_some() {
                build(s, None, Vec::new())
            } else {
                SysItem {
                    id: None,
                    title: humanize(s),
                    glyph: None,
                    sep: false,
                    sub: Vec::new(),
                }
            }
        })
        .collect();
    Ok(TableRow {
        builds,
        extended,
        item: build(&id, row.title, sub),
    })
}

fn parse_table(text: &str) -> Result<Vec<SysMenu>, String> {
    let parsed: Table = toml::from_str(text).map_err(|e| e.to_string())?;
    parsed
        .menu
        .into_iter()
        .map(|m| {
            Ok(SysMenu {
                keys: m.target.iter().map(|k| k.to_lowercase()).collect(),
                builds: Builds::parse(m.builds.as_deref())?,
                items: m.item.into_iter().map(convert).collect::<Result<_, _>>()?,
            })
        })
        .collect()
}

fn table() -> &'static [SysMenu] {
    // The table is embedded and `embedded_table_parses` guards it; a failure is only a bad build.
    TABLE.get_or_init(|| parse_table(include_str!("../data/system-items.toml")).unwrap_or_default())
}

/// The Windows items for a target on a Windows build: the first table whose keys intersect the
/// target's type names and whose range holds the build, with its rows for that build. `None`
/// when no table is known; an empty list when Windows shows no items there. Rows marked
/// `extended` appear only with `shift`.
pub(crate) fn lookup(target: &Target, windows_build: u32, shift: bool) -> Option<Vec<SysItem>> {
    let names = target.type_names();
    table()
        .iter()
        .find(|m| {
            m.builds.contains(windows_build) && m.keys.iter().any(|k| names.contains(&k.as_str()))
        })
        .map(|m| {
            m.items
                .iter()
                .filter(|r| r.builds.contains(windows_build) && (shift || !r.extended))
                .map(|r| r.item.clone())
                .collect()
        })
}

/// The Windows items for a target on a Windows build (see `data/system-items.toml`), as shown
/// without Shift.
pub fn system_items(target: &Target, windows_build: u32) -> Vec<SysItem> {
    lookup(target, windows_build, false).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_table_parses() {
        let t = parse_table(include_str!("../data/system-items.toml")).expect("table parses");
        assert!(t.len() >= 7);
    }

    #[test]
    fn build_ranges() {
        let b = |t| Builds::parse(Some(t)).unwrap();
        assert!(b("22000..").contains(22000) && !b("22000..").contains(21999));
        assert!(b("..21999").contains(19045) && !b("..21999").contains(22000));
        assert!(b("19041..19045").contains(19045) && !b("19041..19045").contains(19046));
        assert!(Builds::parse(None).unwrap().contains(0));
        assert!(Builds::parse(Some("22000")).is_err());
        assert!(Builds::parse(Some("x..")).is_err());
    }

    #[test]
    fn rows_follow_their_build_range() {
        let text = "[[menu]]\ntarget = [\"file\"]\n\
                    item = [{ id = \"open\" }, { id = \"edit\", builds = \"22000..\" }]\n";
        let t = parse_table(text).unwrap();
        let kept = |build| {
            t[0].items
                .iter()
                .filter(|r| r.builds.contains(build))
                .count()
        };
        assert_eq!((kept(19045), kept(22631)), (1, 2));
    }

    fn ids(items: Vec<SysItem>) -> Vec<String> {
        items.into_iter().filter_map(|i| i.id).collect()
    }

    #[test]
    fn shift_adds_extended_verbs() {
        let has = |build, shift, id: &str| {
            ids(lookup(&Target::File, build, shift).unwrap()).contains(&id.to_string())
        };
        // Windows 10: Copy as path and the PowerShell verb need Shift.
        assert!(!has(19045, false, "copy_as_path") && has(19045, true, "copy_as_path"));
        assert!(!has(19045, false, "open_powershell_window_here"));
        assert!(has(19045, true, "open_powershell_window_here"));
        // Windows 11 shows Copy as path always, once.
        assert!(has(22631, false, "copy_as_path"));
        let n = |shift| {
            ids(lookup(&Target::File, 22631, shift).unwrap())
                .iter()
                .filter(|i| *i == "copy_as_path")
                .count()
        };
        assert_eq!((n(false), n(true)), (1, 1));
        assert_eq!(
            ids(system_items(&Target::File, 19045)),
            ids(lookup(&Target::File, 19045, false).unwrap())
        );
    }

    #[test]
    fn row_without_id_or_sep_is_an_error() {
        let bad = "[[menu]]\ntarget = [\"file\"]\nitem = [{ title = \"x\" }]\n";
        assert!(parse_table(bad).is_err());
        assert!(parse_table("not toml [").is_err());
    }
}
