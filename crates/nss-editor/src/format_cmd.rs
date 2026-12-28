//! Edit → Format document, Format all project files, and format on save: the formatter run
//! through the app's normal edit and save paths.

use std::path::{Path, PathBuf};
use std::time::Instant;

use nss_model::edit::{EditError, TextEdit};
use nss_model::format::{FormatError, FormatOptions, format};
use nss_model::project::SourceFile;

use crate::app::{App, Tab};

/// Why a file was not formatted.
enum NotFormatted {
    /// The formatter refused (parse errors).
    Refused(FormatError),
    /// Its edits did not apply to the document.
    NotApplied(EditError),
    /// The page that is open could not go on in the formatted text.
    PageOpen,
}

impl NotFormatted {
    /// As the status bar puts it after "Not formatted: " or a file name.
    fn why(&self) -> String {
        match self {
            NotFormatted::Refused(FormatError::ParseErrors { errors }) => {
                format!(
                    "fix {errors} error{} first",
                    if *errors == 1 { "" } else { "s" }
                )
            }
            NotFormatted::Refused(FormatError::BadIndent) => {
                "the indent must be at least one space".into()
            }
            NotFormatted::NotApplied(e) => format!("could not apply the edits: {e}"),
            NotFormatted::PageOpen => "close the open page first".into(),
        }
    }
}

impl App {
    /// The edits that format `file`'s current text with the chosen indent (none for a file the
    /// workspace doesn't hold).
    fn format_edits(&self, file: &Path) -> Result<Vec<TextEdit>, FormatError> {
        let opts = FormatOptions {
            indent: self.indent.indent(),
        };
        match self.ws.as_ref().and_then(|ws| ws.doc(file)) {
            Some(doc) => format(doc.text(), &opts),
            None => Ok(Vec::new()),
        }
    }

    /// Formats `file` as one undo step, through the normal edit path. True when the text
    /// changed.
    fn format_file(&mut self, file: &Path, now: Instant) -> Result<bool, NotFormatted> {
        let edits = self.format_edits(file).map_err(NotFormatted::Refused)?;
        if edits.is_empty() {
            return Ok(false);
        }
        self.formatted(file, &edits, now)?;
        Ok(true)
    }

    fn formatted(
        &mut self,
        file: &Path,
        edits: &[TextEdit],
        now: Instant,
    ) -> Result<(), NotFormatted> {
        match self.apply_format(file, edits, now) {
            Ok(true) => Ok(()),
            Ok(false) => Err(NotFormatted::PageOpen),
            Err(e) => Err(NotFormatted::NotApplied(e)),
        }
    }

    /// What Edit → Format document formats: the open text; in the other tabs, where that is out of
    /// sight, what Save is for.
    pub(crate) fn to_format(&self) -> Vec<PathBuf> {
        match self.tab() {
            Tab::Text => self.active.iter().cloned().collect(),
            _ => self.acts_on(),
        }
    }

    /// Edit → Format document (see [`Self::to_format`]), one undo step for each file.
    pub fn format_document(&mut self) {
        self.format_files(&self.to_format());
    }

    /// Formats `files`. One that cannot be formatted (parse errors) is left as it is; the status bar
    /// says why.
    pub(crate) fn format_files(&mut self, files: &[PathBuf]) {
        let mut notes: Vec<String> = files.iter().filter_map(|f| self.format_one(f)).collect();
        notes.dedup();
        self.format_note = (!notes.is_empty()).then(|| notes.join("; "));
    }

    /// Formats `file` as one undo step; what there is to say of it.
    fn format_one(&mut self, file: &Path) -> Option<String> {
        match self.format_file(file, Instant::now()) {
            Ok(true) => None,
            Ok(false) => Some("Already formatted".into()),
            Err(NotFormatted::Refused(e)) => Some(e.to_string()),
            Err(e) => Some(format!("Not formatted: {}", e.why())),
        }
    }

    /// Edit → Format all project files: every file the workspace holds, each as one undo step.
    /// A file with unsaved changes is formatted in the editor and stays unsaved; any other file
    /// is formatted and saved, so it ends formatted on disk. Skipped and listed in the status
    /// bar: a file that cannot be formatted, one that would be written through a link out of the
    /// project, and one whose disk text is not the one the editor last saw (an external change
    /// not taken in yet, or one it cannot read). Saving changes opens the Reload Shell prompt as
    /// a save does.
    pub fn format_all(&mut self) {
        let Some(ws) = self.ws.as_ref() else { return };
        let root = ws.root().to_path_buf();
        let real_root = std::fs::canonicalize(&root).ok();
        let files: Vec<PathBuf> = ws.files().map(Path::to_path_buf).collect();
        let now = Instant::now();
        let (mut changed, mut skipped) = (Vec::new(), Vec::new());
        let mut wrote = false;
        for file in files {
            let name = file
                .strip_prefix(&root)
                .unwrap_or(&file)
                .display()
                .to_string();
            let edits = match self.format_edits(&file) {
                Ok(edits) if edits.is_empty() => continue,
                Ok(edits) => edits,
                Err(e) => {
                    skipped.push(format!("{name} ({})", NotFormatted::Refused(e).why()));
                    continue;
                }
            };
            let Some(doc) = self.ws.as_ref().and_then(|ws| ws.doc(&file)) else {
                continue;
            };
            let save = !doc.is_dirty();
            if save {
                if !resolves_inside(real_root.as_deref(), &file) {
                    skipped.push(format!("{name} (a link out of the project)"));
                    continue;
                }
                let on_disk = SourceFile::load(&file).ok().map(|sf| sf.text);
                if on_disk.as_deref() != doc.saved_text() {
                    skipped.push(format!("{name} (changed on disk)"));
                    continue;
                }
            }
            if let Err(e) = self.formatting(|app| app.formatted(&file, &edits, now)) {
                skipped.push(format!("{name} ({})", e.why()));
                continue;
            }
            if save && let Some(ws) = self.ws.as_mut() {
                match ws.save(&file) {
                    Ok(()) => wrote = true,
                    Err(e) => self.save_failed(&file, &e),
                }
            }
            changed.push(name);
        }
        let mut note = match changed.len() {
            0 => "No file needed formatting".to_string(),
            1 => format!("Formatted 1 file ({})", changed[0]),
            n => format!("Formatted {n} files ({})", changed.join(", ")),
        };
        if !skipped.is_empty() {
            note.push_str(&format!(
                "; skipped {}: {}",
                skipped.len(),
                skipped.join(", ")
            ));
        }
        self.format_note = Some(note);
        if wrote {
            self.offer_reload();
        }
    }

    /// With format on save on, formats `files` before they are written, each as one undo step.
    /// A file that cannot be formatted is saved as it is (saving never fails because formatting
    /// does); the status bar says why.
    pub(crate) fn format_for_save(&mut self, files: &[PathBuf]) {
        if !self.format_on_save {
            self.format_note = None;
            return;
        }
        let now = Instant::now();
        let mut refused = Vec::new();
        for file in files {
            if let Err(e) = self.formatting(|app| app.format_file(file, now)) {
                refused.push((file, e));
            }
        }
        let root = self.ws.as_ref().map(|ws| ws.root().to_path_buf());
        let name = |f: &Path| {
            let rel = root.as_deref().and_then(|r| f.strip_prefix(r).ok());
            rel.unwrap_or(f).display().to_string()
        };
        self.format_note = match refused.as_slice() {
            [] => None,
            [(_, e)] if files.len() == 1 => Some(format!("Not formatted: {}", e.why())),
            _ => {
                let list: Vec<String> = refused
                    .iter()
                    .map(|(f, e)| format!("{}: {}", name(f), e.why()))
                    .collect();
                Some(format!("Not formatted: {}", list.join("; ")))
            }
        };
    }
}

/// Whether `file`, links resolved, lies inside the project folder `real_root` (also resolved).
fn resolves_inside(real_root: Option<&Path>, file: &Path) -> bool {
    match (real_root, std::fs::canonicalize(file)) {
        (Some(root), Ok(real)) => real.starts_with(root),
        _ => false,
    }
}
