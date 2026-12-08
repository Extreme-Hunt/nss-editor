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

fn convert(row: Row) -> SysItem {
    if row.sep {
        return SysItem {
            id: None,
            title: String::new(),
            glyph: None,
            sep: true,
            sub: Vec::new(),
        };
    }
    let id = row.id.unwrap_or_default();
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
    build(&id, row.title, sub)
}

fn table() -> &'static [(Vec<String>, Vec<SysItem>)] {
    TABLE.get_or_init(|| {
        // The table is embedded and `system_items_ids_exist` guards it.
        let parsed: Table = toml::from_str(include_str!("../data/system-items.toml"))
            .unwrap_or(Table { menu: Vec::new() });
        parsed
            .menu
            .into_iter()
            .map(|m| {
                let keys = m.target.iter().map(|k| k.to_lowercase()).collect();
                (keys, m.item.into_iter().map(convert).collect())
            })
            .collect()
    })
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
