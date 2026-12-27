//! Changing one of Windows' own entries with a rule in the user's files.

use nss_preview::columns::RowKey;
use nss_preview::{DropPlan, Wish, drop_edits, plan_rule};

use super::{App, Tab};
use crate::drop::FILE_CHANGED;

impl App {
    /// Builds the menu of the text as it is now, for a change that is tried on it.
    pub(crate) fn build_now(&mut self) {
        if let Some(ws) = self.ws.as_mut().filter(|ws| ws.refresh_pending()) {
            ws.refresh();
        }
        self.build_preview();
    }

    /// Does `wish` to Windows' entry `key` as one undo step, or says why not, here and in the
    /// status bar; then nothing is written. The entry stays selected if it was, and comes into
    /// view where it is then.
    pub(crate) fn change_windows(&mut self, key: &RowKey, wish: &Wish) -> Result<(), String> {
        self.build_now();
        let done = self.write_rule(key, wish);
        match &done {
            Ok(()) => {
                self.columns.reveal_moved = self.here.windows.as_ref() == Some(key);
                let title = match wish {
                    Wish::Title(title) => Some(title.as_str()),
                    _ => None,
                };
                self.follow_windows(key, title);
            }
            Err(why) => self.status_note = Some(why.clone()),
        }
        done
    }

    fn write_rule(&mut self, key: &RowKey, wish: &Wish) -> Result<(), String> {
        let ws = self.ws.as_ref().ok_or(FILE_CHANGED)?;
        let tree = self.preview.tree.as_ref();
        let tree = tree.filter(|_| self.preview.built_for == ws.generation());
        let tree = tree.ok_or(FILE_CHANGED)?;
        let project = ws.preview_project();
        let plan = self.preview.with_env(self.system.as_ref(), |env| {
            plan_rule(&project, tree, env, key, wish)
        });
        if let DropPlan::Refused(why) = plan {
            return Err(why);
        }
        let change = drop_edits(&project, &plan)?;
        let file = change.entry.0;
        if let Some(why) = self.row_refusal(&file, true) {
            return Err(why);
        }
        self.edit_files(change.files).map_err(|e| e.to_string())?;
        // What Ctrl+Z acts on. The text that is open stays.
        if self.tab() != Tab::Text {
            self.open_file(&file);
        }
        Ok(())
    }

    /// How often rules were tried for what is said of one of Windows' entries.
    pub fn windows_lookups(&self) -> u64 {
        self.columns.windows_lookups
    }
}
