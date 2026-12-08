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

fn table() -> &'static HashMap<String, IdInfo> {
    TABLE.get_or_init(|| {
        let parsed: Table =
            toml::from_str(include_str!("../data/ids.toml")).unwrap_or(Table { id: Vec::new() });
        parsed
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
            .collect()
    })
}

/// Looks an id up case-insensitively.
pub fn id_info(name: &str) -> Option<&'static IdInfo> {
    table().get(&name.to_lowercase())
}
