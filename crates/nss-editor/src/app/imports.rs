//! What is done with the project's files and the lines that import them.

use std::path::Path;
use std::time::Instant;

use nss_model::edit::{EditError, TextEdit};
use nss_model::edit_entries::{Container, insert_entry};
use nss_model::imports::{ImportLine, import_lines, remove_import, set_import_enabled};
use nss_model::project::Encoding;
use nss_model::{Entry, Root};

use super::{App, Selection};
use crate::document::EditKind;
use crate::drop::FILE_CHANGED;
use crate::import_places::ImportAt;
use crate::ui::file_name;
use crate::ui::inspector::relative;

/// `path`, relative to `shell.nss`, as an import line has it. A string in `"` takes `@` and `'` as
/// they are.
fn import_text(path: &str) -> String {
    match path.contains(['\'', '@']) {
        true => format!("import \"{path}\""),
        false => format!("import '{path}'"),
    }
}

impl App {
    /// Switches the import that is number `index` among the file's `import_lines` (and has
    /// `path`) on or off, as one undo step.
    pub fn toggle_import(&mut self, file: &Path, index: usize, path: &str, enabled: bool) {
        self.edit_import(file, index, path, "switch", |root, line| {
            let edits = set_import_enabled(root, line, enabled);
            (line.enabled == enabled || !edits.is_empty()).then_some(edits)
        });
    }

    /// Takes the import `at` out of its file, on or off. Whether it is gone.
    pub(crate) fn remove_import(&mut self, at: &ImportAt) -> bool {
        let line = &at.line;
        self.edit_import(&at.file, at.index, &line.path, "remove", |root, line| {
            Some(remove_import(root, line)).filter(|edits| !edits.is_empty())
        })
    }

    /// The import is found again in the live parse by both its position and its path, never by a
    /// range from an earlier frame: when they disagree (the text changed since the row was drawn)
    /// nothing is edited and the status bar says so. It also says so when `plan` has no way to do
    /// it (`None`). Whether it is done.
    fn edit_import(
        &mut self,
        file: &Path,
        index: usize,
        path: &str,
        what: &str,
        plan: impl FnOnce(&Root, &ImportLine) -> Option<Vec<TextEdit>>,
    ) -> bool {
        let (mut found, mut planned) = (false, false);
        // Not `row_is_current`: that refuses any row while the file differs from the last
        // refresh. An import line is found again in the live parse by its place and its path, so
        // this works right after typing elsewhere (no wait for the refresh) and still never
        // changes another import.
        let result = self.edit_file(file, EditKind::Other, |root| {
            let lines = import_lines(root);
            let line = lines.get(index).filter(|l| l.path == path);
            found = line.is_some();
            let edits = line.and_then(|line| plan(root, line));
            planned = edits.is_some();
            edits.unwrap_or_default()
        });
        match result {
            Err(e) => self.status_error = Some(format!("Could not {what} the import: {e}")),
            Ok(()) if !found => self.status_note = Some(FILE_CHANGED.into()),
            Ok(()) if !planned => {
                self.status_error = Some(format!(
                    "Could not {what} the import: it shares its line with something else"
                ));
            }
            Ok(()) => return true,
        }
        false
    }

    /// Has `shell.nss` import `file`, after the imports it has. Whether it does.
    pub(crate) fn import_file(&mut self, file: &Path) -> bool {
        let done = self.add_import(file);
        if let Err(why) = &done {
            self.status_error = Some(format!("Could not add the import: {why}"));
        }
        done.is_ok()
    }

    /// [`Self::import_file`] for a file that was just made: that it isn't imported is said of both.
    pub(crate) fn import_new_file(&mut self, file: &Path) {
        let made = self.acts_on();
        match self.add_import(file) {
            // Saved without the file, the import would be of nothing.
            Ok(()) => self.changed_in(self.acts_on().into_iter().chain(made).collect()),
            Err(why) => {
                self.status_note = None;
                self.status_error = Some(format!(
                    "{} was made, but shell.nss doesn't import it: {why}",
                    file_name(file)
                ));
            }
        }
    }

    fn add_import(&mut self, file: &Path) -> Result<(), String> {
        let ws = self.ws.as_ref().ok_or("no project is open")?;
        let shell = ws.root().join("shell.nss");
        let text = import_text(&relative(ws.root(), file));
        if self.errors_note(&shell).is_some() {
            return Err("shell.nss has errors".into());
        }
        let mut refused: Option<EditError> = None;
        let result = self.edit_file(&shell, EditKind::Other, |root| {
            let is_import = |e: Entry| matches!(e, Entry::Import(_));
            let entries: Vec<Entry> = root.entries().collect();
            let after = entries
                .into_iter()
                .rposition(is_import)
                .map_or(0, |i| i + 1);
            insert_entry(&Container::Root(root.clone()), after, &text).unwrap_or_else(|e| {
                refused = Some(e);
                Vec::new()
            })
        });
        refused.map_or(result, Err).map_err(|e| e.to_string())
    }

    /// Makes an empty project file, which saving writes. Whether there is one now.
    pub(crate) fn create_file(&mut self, path: &Path) -> bool {
        let Some(ws) = self.ws.as_mut() else {
            return false;
        };
        let made = ws.restore(path, "", None, Encoding::Utf8, Instant::now());
        if made {
            self.changed_in(vec![path.to_path_buf()]);
        }
        self.status_note = Some(match made {
            true => "Save writes the new file".into(),
            false => {
                "The file could not be made: it has to be a new .nss file in the project's folder"
                    .into()
            }
        });
        made
    }

    /// Selects the import `at`, which shows it in the text and its form. One that is off is only a
    /// comment: it is marked in the text, and no entry is selected.
    pub(crate) fn go_to_import(&mut self, at: ImportAt) {
        let selection = Selection {
            file: at.file,
            range: at.line.range,
        };
        if at.line.enabled {
            self.open_text();
            self.click_row(selection, false);
        } else if self.row_is_current(&selection.file, false) {
            self.select_text(selection);
            // The Enter that chose this would replace the marked text.
            self.pending_focus = false;
            self.here.selection = None;
            self.status_note = None;
        } else {
            self.status_note = Some(FILE_CHANGED.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::import_text;

    #[test]
    fn a_path_is_quoted_so_that_it_is_read_back() {
        for path in ["imports/a.nss", "it's.nss", "a@b.nss"] {
            let root = nss_model::Root::parse(&import_text(path)).0;
            let lines = nss_model::imports::import_lines(&root);
            assert_eq!(lines.len(), 1, "{path}");
            assert_eq!((lines[0].path.as_str(), lines[0].literal), (path, true));
        }
    }
}
