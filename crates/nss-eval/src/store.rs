//! Saved scenarios: `.nss-editor/scenarios.toml` under the project root.

use crate::scenario::{Scenario, builtin_scenarios};
use std::io::{self, Write};
use std::path::Path;
use toml::{Table, Value};

const DIR: &str = ".nss-editor";
const FILE: &str = "scenarios.toml";

/// The key of the array of scenarios.
const LIST: &str = "scenario";

/// Whether two scenario names are the same: names ignore case ("file" is the built-in "File").
pub fn same_scenario_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The scenarios file's tables, or why it is not one. A missing file is an empty table.
fn read(path: &Path) -> io::Result<(String, Result<Table, String>)> {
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
    let mut table = match read(&path) {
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

/// Writes one scenario into the file as it is now, replacing the one of that name (which keeps
/// its spelling and any keys this version does not know). Everything else in the file stays; a
/// new scenario is added after the text, comments included. An unchanged built-in the file does
/// not have is not written.
///
/// A file that is not valid TOML is first moved to `scenarios.toml.bad` (or `.bad.1`, …), never
/// overwritten; that name is returned.
pub fn save_scenario(project_root: &Path, scenario: &Scenario) -> io::Result<Option<String>> {
    let dir = project_root.join(DIR);
    let path = dir.join(FILE);
    let mut moved = None;
    let (mut text, mut table) = match read(&path)? {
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
        .iter_mut()
        .rev()
        .find(|e| same_scenario_name(name_of(e), &scenario.name));
    if let Some(entry) = found {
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
        text = toml::to_string(&table).map_err(io::Error::other)?;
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
        text = format!("{text}{gap}{added}");
        // A list written inline (`scenario = [...]`) cannot be added to that way.
        if parse(&text).as_ref() != Ok(&table) {
            text = toml::to_string(&table).map_err(io::Error::other)?;
        }
    }
    std::fs::create_dir_all(&dir)?;
    write(&dir, &path, &text)?;
    Ok(moved)
}

/// Takes the scenario of that name out of the file as it is now; everything else in it stays, but
/// for comments. A file that can't be read is an error and stays as it is.
pub fn remove_scenario(project_root: &Path, name: &str) -> io::Result<()> {
    let dir = project_root.join(DIR);
    let path = dir.join(FILE);
    let mut table = read(&path)?.1.map_err(io::Error::other)?;
    let Some(Value::Array(entries)) = table.get_mut(LIST) else {
        return Ok(());
    };
    let before = entries.len();
    entries.retain(|e| !same_scenario_name(name_of(e), name));
    if entries.len() == before {
        return Ok(());
    }
    let text = toml::to_string(&table).map_err(io::Error::other)?;
    write(&dir, &path, &text)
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
