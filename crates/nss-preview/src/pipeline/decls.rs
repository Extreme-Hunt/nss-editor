//! Reading the declarations of a project: nesting, languages and variables.

use nss_eval::Value;
use nss_model::project::Project;
use nss_model::{AstNode, Entry, LiteralValue, Root, literal_value};
use nss_syntax::{SyntaxKind, SyntaxNode};
use rowan::TextRange;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use super::values::var_value;
use super::{Builder, Decl, Flat, GlobalDecl, ImageDecls, Saved};

/// How often each entry was met so far.
pub(super) type Numbers = HashMap<(PathBuf, TextRange), usize>;

pub(super) fn nest(
    flat: &mut std::iter::Peekable<std::vec::IntoIter<(PathBuf, Entry, usize)>>,
    depth: usize,
    numbers: &mut Numbers,
) -> Vec<Decl> {
    let mut out = Vec::new();
    while flat.peek().is_some_and(|(_, _, d)| *d >= depth) {
        let Some((file, entry, _)) = flat.next() else {
            break;
        };
        let nth = match entry {
            Entry::Item(_) | Entry::Menu(_) | Entry::Separator(_) => {
                let key = (file.clone(), entry.syntax().text_range());
                let met = numbers.entry(key).or_default();
                *met += 1;
                *met - 1
            }
            _ => 0,
        };
        let kids = if matches!(entry, Entry::Menu(_)) {
            nest(flat, depth + 1, numbers)
        } else {
            Vec::new()
        };
        out.push(Decl {
            file,
            entry,
            nth,
            kids,
        });
    }
    out
}

pub(crate) fn literal_text(expr: &SyntaxNode) -> Option<String> {
    Some(match literal_value(expr)? {
        LiteralValue::Str(s) | LiteralValue::Color(s) => s,
        LiteralValue::Number(n) => Value::Number(n).to_text(),
        LiteralValue::Glyph(c) => c.to_string(),
    })
}

pub(super) fn is_lang_section(key: &[String]) -> bool {
    key.first().is_some_and(|k| k == "lang" || k == "loc")
}

/// `key = 'text'` assignments of a language file or of the entries of a `lang{}` block.
pub(super) fn lang_entries(
    entries: impl Iterator<Item = Entry>,
    prefix: &[String],
    out: &mut HashMap<String, String>,
) {
    for entry in entries {
        match entry {
            Entry::Assign(a) => {
                let mut key = prefix.to_vec();
                key.extend(a.key());
                if let (false, Some(text)) =
                    (key.is_empty(), a.value().and_then(|v| literal_text(&v)))
                {
                    out.insert(key.join("."), text);
                }
            }
            Entry::Section(s) => {
                let key = s.key();
                if prefix.is_empty() && key.len() == 1 && is_lang_section(&key) {
                    lang_entries(s.children().into_iter(), &[], out);
                } else {
                    let mut p = prefix.to_vec();
                    p.extend(key);
                    lang_entries(s.children().into_iter(), &p, out);
                }
            }
            _ => {}
        }
    }
}

/// `loc.key` texts from `import lang` files and `lang{}`/`loc{}` sections, in import order.
pub(super) fn collect_loc(project: &Project, flat: &Flat) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for (file, entry, depth) in flat {
        if *depth != 0 {
            continue;
        }
        match entry {
            Entry::Section(s) if is_lang_section(&s.key()) => {
                lang_entries(s.children().into_iter(), &[], &mut map);
            }
            Entry::Assign(a)
                if a.syntax()
                    .parent()
                    .is_some_and(|p| p.kind() == SyntaxKind::ROOT) =>
            {
                let key = a.key();
                if key.len() > 1
                    && is_lang_section(&key)
                    && let Some(text) = a.value().and_then(|v| literal_text(&v))
                {
                    map.insert(key[1..].join("."), text);
                }
            }
            Entry::Import(i) if i.is_lang() => {
                let range = i.syntax().text_range();
                let target = project
                    .imports
                    .iter()
                    .find(|e| e.lang && e.exists && e.from == *file && e.range == range)
                    .and_then(|e| project.file(&e.to));
                if let Some(sf) = target {
                    lang_entries(Root::parse(&sf.text).0.entries(), &[], &mut map);
                }
            }
            _ => {}
        }
    }
    map
}

impl<'a> Builder<'a> {
    // ---- variables ----

    pub(super) fn declare(&mut self, saved: &mut Saved, name: &str, value: Value) {
        saved.push((name.to_string(), self.ev.var(name).cloned()));
        self.ev.set_var(name, value);
    }

    pub(super) fn restore(&mut self, saved: Saved) {
        for (name, old) in saved.into_iter().rev() {
            match old {
                Some(v) => self.ev.set_var(&name, v),
                None => self.ev.unset_var(&name),
            }
        }
    }

    pub(super) fn declare_var(&mut self, entry: &Entry, saved: &mut Saved) {
        let Entry::VarDecl(v) = entry else { return };
        let value = var_value(&mut self.ev, v);
        self.declare(saved, &v.name(), value);
    }

    // ---- step 1: globals ----

    pub(super) fn globals(&mut self, flat: &Flat) -> (ImageDecls, Vec<GlobalDecl>) {
        let mut images = BTreeMap::new();
        let mut vars = Vec::new();
        self.clear_this();
        for (file, entry, depth) in flat {
            match entry {
                Entry::VarDecl(v) if *depth == 0 => {
                    let value = var_value(&mut self.ev, v);
                    vars.push((v.name(), v.value()));
                    self.ev.set_var(&v.name(), value);
                }
                Entry::ImageDecl(i) => {
                    if let Some(value) = i.value() {
                        for name in i.names() {
                            images.insert(name, (file.clone(), value.clone()));
                        }
                    }
                }
                _ => {}
            }
        }
        (images, vars)
    }
}
