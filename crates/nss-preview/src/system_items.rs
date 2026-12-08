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
    #[serde(default)]
    item: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    id: Option<String>,
    title: Option<String>,
    #[serde(default)]
    sep: bool,
    #[serde(default)]
    sub: Vec<String>,
}

static TABLE: OnceLock<Vec<(Vec<String>, Vec<SysItem>)>> = OnceLock::new();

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

fn convert(row: Row) -> Result<SysItem, String> {
    if row.sep {
        return Ok(SysItem {
            id: None,
            title: String::new(),
            glyph: None,
            sep: true,
            sub: Vec::new(),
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
    Ok(build(&id, row.title, sub))
}

type Menus = Vec<(Vec<String>, Vec<SysItem>)>;

fn parse_table(text: &str) -> Result<Menus, String> {
    let parsed: Table = toml::from_str(text).map_err(|e| e.to_string())?;
    parsed
        .menu
        .into_iter()
        .map(|m| {
            let keys = m.target.iter().map(|k| k.to_lowercase()).collect();
            let items = m.item.into_iter().map(convert).collect::<Result<_, _>>()?;
            Ok((keys, items))
        })
        .collect()
}

fn table() -> &'static [(Vec<String>, Vec<SysItem>)] {
    // The table is embedded and `embedded_table_parses` guards it; a failure is only a bad build.
    TABLE.get_or_init(|| parse_table(include_str!("../data/system-items.toml")).unwrap_or_default())
}

/// The Windows items for a target: the first table whose keys intersect its type names.
pub fn system_items(target: &Target) -> Vec<SysItem> {
    let names = target.type_names();
    table()
        .iter()
        .find(|(keys, _)| keys.iter().any(|k| names.contains(&k.as_str())))
        .map(|(_, items)| items.clone())
        .unwrap_or_default()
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
    fn row_without_id_or_sep_is_an_error() {
        let bad = "[[menu]]\ntarget = [\"file\"]\nitem = [{ title = \"x\" }]\n";
        assert!(parse_table(bad).is_err());
        assert!(parse_table("not toml [").is_err());
    }
}
