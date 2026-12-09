//! Saved scenarios: `.nss-editor/scenarios.toml` under the project root.

use crate::scenario::{Scenario, builtin_scenarios};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

const DIR: &str = ".nss-editor";
const FILE: &str = "scenarios.toml";

#[derive(Serialize, Deserialize, Default)]
struct ScenarioFile {
    #[serde(default)]
    scenario: Vec<Scenario>,
}

/// Whether two scenario names are the same: names ignore case ("file" is the built-in "File").
pub fn same_scenario_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The built-in scenarios, then the saved ones; a saved scenario named like a built-in replaces
/// it in place. A missing file is normal; an unreadable or broken one gives the built-ins and a
/// message.
pub fn load_scenarios(project_root: &Path) -> (Vec<Scenario>, Option<String>) {
    let mut list = builtin_scenarios();
    let path = project_root.join(DIR).join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (list, None),
        Err(e) => return (list, Some(format!("cannot read {}: {e}", path.display()))),
    };
    let saved = match toml::from_str::<ScenarioFile>(&text) {
        Ok(f) => f.scenario,
        Err(e) => {
            let msg = format!("ignoring {}: {e}", path.display());
            return (list, Some(msg));
        }
    };
    for s in saved {
        match list
            .iter_mut()
            .find(|b| same_scenario_name(&b.name, &s.name))
        {
            Some(slot) => *slot = s,
            None => list.push(s),
        }
    }
    (list, None)
}

/// Writes every scenario that is not an unchanged built-in, atomically.
pub fn save_scenarios(project_root: &Path, list: &[Scenario]) -> io::Result<()> {
    let builtins = builtin_scenarios();
    let file = ScenarioFile {
        scenario: list
            .iter()
            .filter(|s| !builtins.contains(s))
            .cloned()
            .collect(),
    };
    let text = toml::to_string(&file).map_err(io::Error::other)?;
    let dir = project_root.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, dir.join(FILE)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}
