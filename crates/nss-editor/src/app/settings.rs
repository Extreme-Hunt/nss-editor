//! What `settings.json` keeps, and changing it.

use crate::config::{
    Backdrop, IndentSetting, Look, PreviewPos, Settings, read_settings, save_settings,
};

use super::App;

impl App {
    /// Shows the app in `look` from the next frame on and saves the choice in `settings.json`.
    pub fn set_look(&mut self, look: Look) {
        self.look = look;
        self.save_setting(|s| s.look = look);
    }

    pub fn look(&self) -> Look {
        self.look
    }

    /// Draws `backdrop` behind the preview's menu and saves the choice in `settings.json`.
    pub fn set_backdrop(&mut self, backdrop: Backdrop) {
        self.backdrop.set(backdrop.clone());
        self.save_setting(|s| s.preview_backdrop = backdrop);
    }

    /// Docks the preview to `pos` and saves the choice in `settings.json`.
    pub fn set_preview_pos(&mut self, pos: PreviewPos) {
        self.panels.preview_pos = pos;
        self.save_setting(|s| s.preview_pos = pos);
    }

    /// Shows or hides the text and saves the choice in `settings.json`.
    pub fn set_text_shown(&mut self, on: bool) {
        if on {
            self.open_text();
            self.open_some_file();
        } else {
            self.panels.text = false;
            self.leave_text();
        }
        self.save_setting(|s| s.show_text = on);
    }

    /// Turns format on save on or off and saves the choice in `settings.json`.
    pub fn set_format_on_save(&mut self, on: bool) {
        self.format_on_save = on;
        self.save_setting(|s| s.format_on_save = on);
    }

    pub fn format_on_save(&self) -> bool {
        self.format_on_save
    }

    /// Sets the indent formatting uses and saves the choice in `settings.json`.
    pub fn set_indent(&mut self, indent: IndentSetting) {
        self.indent = indent;
        self.save_setting(|s| s.indent = indent);
    }

    pub fn indent(&self) -> IndentSetting {
        self.indent
    }

    /// Changes one setting in `settings.json`, keeping the others as saved; a failure goes to
    /// the status bar. No config folder: nothing is saved.
    pub(super) fn save_setting(&mut self, change: impl FnOnce(&mut Settings)) {
        if let Err(e) = self.update_settings(change) {
            self.status_error = Some(e);
        }
    }

    /// Loads `settings.json`, applies `change` and saves it; returns the saved settings.
    /// `Ok(None)` without a config folder (nothing is saved). A `settings.json` that can't be read
    /// is never saved over.
    pub(crate) fn update_settings(
        &self,
        change: impl FnOnce(&mut Settings),
    ) -> Result<Option<Settings>, String> {
        let Some(dir) = &self.config_dir else {
            return Ok(None);
        };
        let mut settings = read_settings(dir).map_err(|e| {
            let file = dir.join("settings.json");
            format!("Settings not saved: could not read {}: {e}", file.display())
        })?;
        change(&mut settings);
        save_settings(dir, &settings).map_err(|e| format!("Could not save the settings: {e}"))?;
        Ok(Some(settings))
    }

    /// Shows the text because something in it was asked for; the saved choice stays.
    pub fn open_text(&mut self) {
        self.panels.text = true;
    }

    /// Whether the text is on screen: also while the preview is hidden, so that the middle is
    /// never empty.
    pub fn text_shown(&self) -> bool {
        self.panels.text || !self.panels.preview
    }

    pub fn preview_pos(&self) -> PreviewPos {
        self.panels.preview_pos
    }

    pub fn backdrop(&self) -> &Backdrop {
        self.backdrop.choice()
    }

    /// Why the chosen backdrop image is not drawn (the checkerboard is, instead).
    pub fn backdrop_note(&self) -> Option<&str> {
        self.backdrop.note()
    }

    /// The backdrop's image is still being read or prepared off the UI thread.
    pub fn backdrop_loading(&self) -> bool {
        self.backdrop.loading()
    }

    /// How many times a backdrop image was scaled and blurred (once per image and size).
    pub fn backdrop_blurs(&self) -> usize {
        self.backdrop.blurs()
    }
}
