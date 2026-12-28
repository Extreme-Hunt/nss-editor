//! Saved scenarios: `.nss-editor/scenarios.toml` under the project root.

use crate::scenario::{Scenario, builtin_scenarios};
use nss_model::links::{leads_to_share, refused};
use std::io::{self, Write};
use std::ops::Range;
use std::path::Path;
use toml::de::{DeTable, DeValue};
use toml::{Spanned, Table, Value};

const DIR: &str = ".nss-editor";
const FILE: &str = "scenarios.toml";

/// The key of the array of scenarios.
const LIST: &str = "scenario";

/// Whether two scenario names are the same: names ignore case ("file" is the built-in "File").
pub fn same_scenario_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The tables of the scenarios file of the project in `root`, or why it is not one. A missing file
/// is an empty table.
fn read(root: &Path, path: &Path) -> io::Result<(String, Result<Table, String>)> {
    if leads_to_share(Some(root), path) {
        return Err(refused());
    }
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        // Not UTF-8, so not TOML.
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            return Ok((String::new(), Err(e.to_string())));
        }
        Err(e) => return Err(e),
    };
    let table = parse(&text);
    Ok((text, table))
}

fn parse(text: &str) -> Result<Table, String> {
    let table: Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
    match table.get(LIST) {
        None | Some(Value::Array(_)) => Ok(table),
        Some(_) => Err(format!("`{LIST}` is not a list of tables")),
    }
}

fn name_of(entry: &Value) -> &str {
    entry.get("name").and_then(Value::as_str).unwrap_or("")
}

/// The built-in scenarios, then the saved ones; a saved scenario named like a built-in replaces
/// it in place. A missing file is normal. An unreadable or broken one gives the built-ins and a
/// message; a scenario that cannot be read is left out, with a message, and hides no other.
pub fn load_scenarios(project_root: &Path) -> (Vec<Scenario>, Option<String>) {
    let mut list = builtin_scenarios();
    let path = project_root.join(DIR).join(FILE);
    let mut table = match read(project_root, &path) {
        Ok((_, Ok(t))) => t,
        Ok((_, Err(e))) => return (list, Some(format!("ignoring {}: {e}", path.display()))),
        Err(e) => return (list, Some(format!("cannot read {}: {e}", path.display()))),
    };
    let Some(Value::Array(entries)) = table.remove(LIST) else {
        return (list, None);
    };
    let mut bad = Vec::new();
    for (i, entry) in entries.into_iter().enumerate() {
        let name = name_of(&entry).to_string();
        if name.trim().is_empty() {
            bad.push(format!("situation {} has no name", i + 1));
            continue;
        }
        let s: Scenario = match entry.try_into() {
            Ok(s) => s,
            Err(e) => {
                bad.push(format!("situation '{name}': {}", e.to_string().trim_end()));
                continue;
            }
        };
        match list
            .iter_mut()
            .find(|b| same_scenario_name(&b.name, &s.name))
        {
            Some(slot) => *slot = s,
            None => list.push(s),
        }
    }
    let message = (!bad.is_empty())
        .then(|| format!("ignoring part of {}: {}", path.display(), bad.join("; ")));
    (list, message)
}

/// What a name stands for already, spelled as it is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named {
    /// A saved scenario.
    Saved(String),
    /// One that is in the file, but that this version can't read.
    Unreadable(String),
    /// A built-in that nothing in the file replaces.
    Builtin(String),
}

/// What [`save_scenario`] would replace under `name`, from the file as it is now. One that isn't
/// valid TOML has nothing: it would be moved aside.
pub fn scenario_named(project_root: &Path, name: &str) -> io::Result<Option<Named>> {
    let table = read(project_root, &project_root.join(DIR).join(FILE))?.1;
    let table = table.unwrap_or_default();
    let entries = table.get(LIST).and_then(Value::as_array);
    // The last one of a name is the one that is loaded.
    let mut entries = entries.into_iter().flatten().rev();
    if let Some(entry) = entries.find(|e| same_scenario_name(name_of(e), name)) {
        let there = name_of(entry).to_string();
        return Ok(Some(match entry.clone().try_into::<Scenario>() {
            Ok(_) => Named::Saved(there),
            Err(_) => Named::Unreadable(there),
        }));
    }
    let mut builtins = builtin_scenarios().into_iter();
    let builtin = builtins.find(|b| same_scenario_name(&b.name, name));
    Ok(builtin.map(|b| Named::Builtin(b.name)))
}

/// Writes one scenario into the file as it is now, in the place of the one of that name (which
/// keeps its spelling and any keys this version does not know), or after the text. The rest of the
/// text stays as it is. An unchanged built-in the file does not have is not written.
///
/// A file that is not valid TOML is first moved to `scenarios.toml.bad` (or `.bad.1`, …), never
/// overwritten; that name is returned.
pub fn save_scenario(project_root: &Path, scenario: &Scenario) -> io::Result<Option<String>> {
    let dir = project_root.join(DIR);
    let path = dir.join(FILE);
    let mut moved = None;
    let (mut text, mut table) = match read(project_root, &path)? {
        (text, Ok(table)) => (text, table),
        (_, Err(_)) => {
            moved = Some(move_aside(&dir)?);
            (String::new(), Table::new())
        }
    };
    let mut scenario = scenario.clone();
    let entries = table
        .entry(LIST)
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| io::Error::other("not a list of situations"))?;
    // The last one of a name is the one that is loaded.
    let found = entries
        .iter()
        .rposition(|e| same_scenario_name(name_of(e), &scenario.name));
    if let Some(i) = found {
        let entry = &mut entries[i];
        scenario.name = name_of(entry).to_string();
        let new = Table::try_from(&scenario).map_err(io::Error::other)?;
        if let Some(old) = entry.as_table_mut() {
            for (key, value) in new {
                match (old.get_mut(&key), value) {
                    (Some(Value::Table(old)), Value::Table(new)) if key == "keys" => {
                        old.extend(new);
                    }
                    (_, value) => {
                        old.insert(key, value);
                    }
                }
            }
        }
        let new = entry.clone();
        text = with_entry(&text, i, Some(&new)).ok_or_else(not_found)?;
        if !is_same(&text, table) {
            return Err(not_found());
        }
    } else {
        let builtins = builtin_scenarios();
        if let Some(b) = builtins
            .iter()
            .find(|b| same_scenario_name(&b.name, &scenario.name))
        {
            scenario.name = b.name.clone();
        }
        if moved.is_none() && builtins.contains(&scenario) {
            return Ok(None);
        }
        let new = Value::try_from(&scenario).map_err(io::Error::other)?;
        entries.push(new.clone());
        let added = toml::to_string(&Table::from_iter([(
            LIST.to_string(),
            Value::Array(vec![new]),
        )]))
        .map_err(io::Error::other)?;
        let gap = match text.as_str() {
            "" => "",
            t if t.ends_with('\n') => "\n",
            _ => "\n\n",
        };
        text = format!("{text}{}", with_ends_of(&text, format!("{gap}{added}")));
        // A list written inline (`scenario = [...]`) cannot be added to that way.
        if parse(&text).as_ref() != Ok(&table) {
            let whole = toml::to_string(&table).map_err(io::Error::other)?;
            text = match with_ends_of(&text, whole.clone()) {
                // A line end in a value is a part of it.
                ends if parse(&ends).as_ref() == Ok(&table) => ends,
                _ => whole,
            };
        }
    }
    std::fs::create_dir_all(&dir)?;
    write(&dir, &path, &text)?;
    Ok(moved)
}

/// Takes the scenario of that name out of the file as it is now; the rest of the text stays as it
/// is. A file that can't be read is an error and stays as it is.
pub fn remove_scenario(project_root: &Path, name: &str) -> io::Result<()> {
    let dir = project_root.join(DIR);
    let path = dir.join(FILE);
    let (mut text, table) = read(project_root, &path)?;
    let mut table = table.map_err(io::Error::other)?;
    let Some(Value::Array(entries)) = table.get_mut(LIST) else {
        return Ok(());
    };
    let is_it = |e: &Value| same_scenario_name(name_of(e), name);
    let found: Vec<usize> = (0..entries.len()).filter(|i| is_it(&entries[*i])).collect();
    if found.is_empty() {
        return Ok(());
    }
    entries.retain(|e| !is_it(e));
    for i in found.into_iter().rev() {
        text = with_entry(&text, i, None).ok_or_else(not_found)?;
    }
    if !is_same(&text, table) {
        return Err(not_found());
    }
    write(&dir, &path, &text)
}

fn not_found() -> io::Error {
    io::Error::other(format!("its place in {FILE} was not found"))
}

/// Whether `text` reads as `table`.
fn is_same(text: &str, table: Table) -> bool {
    // As text: a number that is none doesn't equal itself. No entries are the same as no list.
    let written = |mut table: Table| {
        if table
            .get(LIST)
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            table.remove(LIST);
        }
        toml::to_string(&table).ok()
    };
    parse(text).is_ok_and(|read| written(read) == written(table))
}

/// `added`, with its lines ending as those of `text`.
fn with_ends_of(text: &str, added: String) -> String {
    match text.contains("\r\n") {
        true => added.replace('\n', "\r\n"),
        false => added,
    }
}

/// `text` with `new` in the place of entry number `i`, or without that.
fn with_entry(text: &str, i: usize, new: Option<&Value>) -> Option<String> {
    let doc = DeTable::parse(text).ok()?;
    let entry = doc.get_ref().get(LIST)?.get_ref().get(i)?;
    let is_inline = !is_header(text, entry);
    let mut pieces = match is_inline {
        true => vec![entry.span()],
        false => pieces(text, entry),
    };
    let new = match new {
        None => String::new(),
        Some(new) if is_inline => new.to_string(),
        Some(new) => {
            let list = Value::Array(vec![new.clone()]);
            let new = toml::to_string(&Table::from_iter([(LIST.to_string(), list)])).ok()?;
            with_ends_of(text, new)
        }
    };
    if is_inline && new.is_empty() {
        pieces.extend(comma_after(text, entry.span().end));
    }
    let mut out = String::new();
    let mut at = 0;
    for (n, piece) in pieces.into_iter().enumerate() {
        out.push_str(&text[at..piece.start]);
        if n == 0 {
            out.push_str(&new);
        }
        at = piece.end;
    }
    out.push_str(&text[at..]);
    Some(out)
}

/// Whether `value` is a table with a header of its own, which is its place then.
fn is_header(text: &str, value: &Spanned<DeValue>) -> bool {
    value.get_ref().is_table() && text[value.span()].starts_with('[')
}

/// The lines of an entry under headers: each header's, down to its last value. What is between
/// them, or after a value of the last, is no part of it.
fn pieces(text: &str, entry: &Spanned<DeValue>) -> Vec<Range<usize>> {
    let (mut headers, mut values) = (Vec::new(), Vec::new());
    add_places(text, entry, &mut headers, &mut values);
    headers.sort_by_key(|h| h.start);
    let next = headers.iter().skip(1).map(|h| h.start);
    let next: Vec<usize> = next.chain([text.len()]).collect();
    let lines = |(header, next): (&Range<usize>, usize)| {
        let own = values
            .iter()
            .filter(|v| (header.end..next).contains(&v.start));
        let end = own.map(|v| v.end).max().unwrap_or(header.end);
        let start = text[..header.start].rfind('\n').map_or(0, |i| i + 1);
        start..text[end..].find('\n').map_or(text.len(), |i| end + i + 1)
    };
    headers.iter().zip(next).map(lines).collect()
}

/// Where the headers and the values of `value` are.
fn add_places(
    text: &str,
    value: &Spanned<DeValue>,
    headers: &mut Vec<Range<usize>>,
    values: &mut Vec<Range<usize>>,
) {
    match value.get_ref() {
        DeValue::Table(table) if !text[value.span()].starts_with('{') => {
            if is_header(text, value) {
                headers.push(value.span());
            }
            for value in table.values() {
                add_places(text, value, headers, values);
            }
        }
        // Under headers.
        DeValue::Array(list) if list.iter().any(|v| is_header(text, v)) => {
            for value in list.iter() {
                add_places(text, value, headers, values);
            }
        }
        _ => values.push(value.span()),
    }
}

/// The comma after an entry that ends at `end`.
fn comma_after(text: &str, end: usize) -> Option<Range<usize>> {
    let mut in_comment = false;
    for (i, c) in text[end..].char_indices() {
        match c {
            '\n' => in_comment = false,
            _ if in_comment || c.is_whitespace() => {}
            '#' => in_comment = true,
            ',' => return Some(end + i..end + i + 1),
            _ => return None,
        }
    }
    None
}

/// Moves the scenarios file to the first free `.bad` name (a rename would replace an earlier
/// backup) and returns that name.
fn move_aside(dir: &Path) -> io::Result<String> {
    let backup = (0..1000)
        .map(|n| match n {
            0 => format!("{FILE}.bad"),
            n => format!("{FILE}.bad.{n}"),
        })
        .find(|name| !dir.join(name).exists())
        .ok_or_else(|| io::Error::other(format!("too many {FILE} backups")))?;
    std::fs::rename(dir.join(FILE), dir.join(&backup)).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("could not move the unreadable {FILE} aside: {e}"),
        )
    })?;
    Ok(backup)
}

/// Replaces `path` in one step, with the new text on the disk before the old one goes.
fn write(dir: &Path, path: &Path, text: &str) -> io::Result<()> {
    let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}
