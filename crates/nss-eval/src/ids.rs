//! The built-in `id.*` table: titles and fallback glyphs.

use serde::Deserialize;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdInfo {
    pub name: String,
    pub title: String,
    /// Segoe Fluent Icons glyph, the built-in icon fallback.
    pub glyph: Option<char>,
}

#[derive(Deserialize)]
struct Table {
    id: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    name: String,
    title: String,
    glyph: Option<String>,
}

static TABLE: OnceLock<HashMap<String, IdInfo>> = OnceLock::new();

fn parse() -> Result<HashMap<String, IdInfo>, toml::de::Error> {
    let parsed: Table = toml::from_str(include_str!("../data/ids.toml"))?;
    Ok(parsed
        .id
        .into_iter()
        .map(|r| {
            let glyph = r
                .glyph
                .and_then(|g| u32::from_str_radix(&g, 16).ok())
                .and_then(char::from_u32);
            let name = r.name.to_lowercase();
            (
                name.clone(),
                IdInfo {
                    name,
                    title: r.title,
                    glyph,
                },
            )
        })
        .collect())
}

fn table() -> &'static HashMap<String, IdInfo> {
    // The table is embedded; `ids_toml_parses` guards it, so a failure here is only a bad build.
    TABLE.get_or_init(|| parse().unwrap_or_default())
}

/// Every id, sorted by name.
pub fn all_ids() -> impl Iterator<Item = &'static IdInfo> {
    static SORTED: OnceLock<Vec<&'static IdInfo>> = OnceLock::new();
    SORTED
        .get_or_init(|| {
            let mut ids: Vec<&'static IdInfo> = table().values().collect();
            ids.sort_by(|a, b| a.name.cmp(&b.name));
            ids
        })
        .iter()
        .copied()
}

/// Looks an id up case-insensitively.
pub fn id_info(name: &str) -> Option<&'static IdInfo> {
    table().get(&name.to_lowercase())
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_toml_parses() {
        let table = super::parse().expect("data/ids.toml must parse");
        assert!(table.len() > 60);
        assert!(table.values().all(|i| i.glyph.is_some()));
    }
}
