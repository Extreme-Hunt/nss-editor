//! Duplicate, copy, cut, paste and move the selected entry: the commands, their shortcuts and
//! why one is not possible now. What they change in the text is `nss_model`'s
//! `edit_entries::actions`.

use std::path::Path;

use eframe::egui::text_selection::LabelSelectionState;
use eframe::egui::{self, Event, Id, ViewportCommand};
use nss_model::edit::map_range;
use nss_model::edit_entries::actions::{
    Action, ActionError, Direction, check_shift, check_whole, cut_entry, declared_names,
    duplicate_entry, entry_text, paste_entries, shift_entry,
};
use nss_model::locate::entry_at;
use nss_model::{Entry, Root};
use nss_preview::{columns::RowKey, shown_title};
use rowan::TextSize;

use crate::document::EditKind;

use super::entries::neighbour;
use super::shortcuts::{DUPLICATE, MOVE_DOWN, MOVE_UP};
use super::{App, Selection};

/// What can be done to the selected entry, besides adding and deleting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryAction {
    Cut,
    Copy,
    Paste,
    Duplicate,
    MoveUp,
    MoveDown,
}

impl EntryAction {
    /// All of them as the menus show them: name and shortcut, the moves last.
    pub(crate) const ALL: [(EntryAction, &'static str, &'static str); 6] = [
        (EntryAction::Cut, "Cut", "Ctrl+X"),
        (EntryAction::Copy, "Copy", "Ctrl+C"),
        (EntryAction::Paste, "Paste", "Ctrl+V"),
        (EntryAction::Duplicate, "Duplicate", "Ctrl+D"),
        (EntryAction::MoveUp, "Move up", "Alt+Up"),
        (EntryAction::MoveDown, "Move down", "Alt+Down"),
    ];
}

/// Why each action is not possible for the selection now; `None` where it is.
#[derive(Debug, Clone, Default)]
pub(crate) struct EntryBlocks {
    /// Cut, copy and duplicate.
    take: Option<String>,
    paste: Option<String>,
    up: Option<String>,
    down: Option<String>,
}

impl EntryBlocks {
    pub fn why_not(&self, action: EntryAction) -> Option<&str> {
        match action {
            EntryAction::Cut | EntryAction::Copy | EntryAction::Duplicate => &self.take,
            EntryAction::Paste => &self.paste,
            EntryAction::MoveUp => &self.up,
            EntryAction::MoveDown => &self.down,
        }
        .as_deref()
    }

    /// What `App::share_entry_blocks` left for the row menus.
    pub fn shared(ctx: &egui::Context) -> EntryBlocks {
        ctx.data(|d| d.get_temp(blocks_id())).unwrap_or_default()
    }
}

fn blocks_id() -> Id {
    Id::unique("nss-entry-blocks")
}

const NO_ENTRY: &str = "Select an entry first";

/// `it is …` as a sentence of its own.
fn sentence(e: &ActionError) -> String {
    let text = e.to_string();
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| {
        format!("{}{}", c.to_uppercase(), chars.as_str())
    })
}

/// What to say about declarations that got another name.
fn renamed_note(renamed: &[(String, String)]) -> Option<String> {
    let notes: Vec<String> = renamed
        .iter()
        .map(|(old, new)| format!("{old} exists already: the new one is {new}"))
        .collect();
    (!notes.is_empty()).then(|| notes.join("; "))
}

impl App {
    /// Acts on the keys and clipboard events that are for the selected entry. In a text field
    /// they are the field's. The code editor keeps the clipboard ones, but duplicates and moves
    /// the entry the caret is in.
    pub(super) fn entry_shortcuts(&mut self, ctx: &egui::Context) {
        if self.ws.is_none() {
            return;
        }
        let in_text = ctx.text_edit_focused();
        if !in_text {
            // Text selected in a label is what Ctrl+C copies then (egui does it).
            let in_label = ctx.plugin::<LabelSelectionState>().lock().has_selection();
            let mut events = Vec::new();
            ctx.input_mut(|i| {
                i.events.retain(|e| {
                    let ours = match e {
                        Event::Copy | Event::Cut => !in_label,
                        Event::Paste(_) => true,
                        _ => false,
                    };
                    if ours {
                        events.push(e.clone());
                    }
                    !ours
                });
            });
            if !events.is_empty() {
                self.select_focused(ctx);
            }
            for event in events {
                match event {
                    Event::Copy => self.copy_selected(ctx),
                    Event::Cut => self.cut_selected(ctx),
                    Event::Paste(text) => self.paste_text(&text),
                    _ => {}
                }
            }
        }
        // `cursor_byte`: the code editor has the focus.
        if in_text && self.cursor_byte().is_none() {
            return;
        }
        for (shortcut, action) in [
            (DUPLICATE, EntryAction::Duplicate),
            (MOVE_UP, EntryAction::MoveUp),
            (MOVE_DOWN, EntryAction::MoveDown),
        ] {
            if ctx.input_mut(|i| i.consume_shortcut(&shortcut)) {
                self.select_at_cursor();
                self.select_focused(ctx);
                self.run_entry_action(ctx, action);
            }
        }
    }

    /// Runs `action` on the selected entry. What can't be done changes nothing; the status bar
    /// says why.
    pub fn run_entry_action(&mut self, ctx: &egui::Context, action: EntryAction) {
        match action {
            EntryAction::Cut => self.cut_selected(ctx),
            EntryAction::Copy => self.copy_selected(ctx),
            // The window answers with the paste event that Ctrl+V sends, too.
            EntryAction::Paste => ctx.send_viewport_cmd(ViewportCommand::RequestPaste),
            EntryAction::Duplicate => self.duplicate_selected(),
            EntryAction::MoveUp => self.move_selected(Direction::Up),
            EntryAction::MoveDown => self.move_selected(Direction::Down),
        }
    }

    /// The caret moved since the selection was last derived from it, and the refresh that
    /// `sync_selection` waits for is still to come: the entry under the caret is what is meant.
    fn select_at_cursor(&mut self) {
        if self.cursor_byte().is_none()
            || self.cursor == self.synced_cursor
            || self.pending_cursor.is_some()
        {
            return;
        }
        let Some((file, byte)) = self.cursor.clone() else {
            return;
        };
        let Some(doc) = self.ws.as_mut().and_then(|ws| ws.doc_mut(&file)) else {
            return;
        };
        let offset = TextSize::new(u32::try_from(byte).unwrap_or(u32::MAX));
        self.here.selection = entry_at(&doc.parsed().root, offset).map(|e| Selection {
            file: file.clone(),
            range: e.syntax().text_range(),
        });
        self.here.windows = None;
        self.here.key_form = None;
        self.synced_cursor = Some((file, byte));
    }

    /// Why nothing can be done to the selected entry, when it is one of Windows' own.
    pub(crate) fn windows_item_note(&self) -> Option<String> {
        if let Some(note) = self.absent_windows() {
            return self.cursor_byte().is_none().then_some(note);
        }
        // With the focus in the code the caret says what is meant, not the last click.
        let RowKey::Windows { origin, .. } = self.here.windows.as_ref()? else {
            return None;
        };
        let name = match shown_title(&origin.title) {
            title if title.trim().is_empty() => "This separator".to_string(),
            title => title,
        };
        self.cursor_byte()
            .is_none()
            .then(|| format!("{name} is an item of Windows, not an entry in these files"))
    }

    /// Why no entry of the project's files is selected, if none is.
    pub(crate) fn no_entry(&mut self) -> Option<String> {
        self.no_entries_here()
            .or_else(|| self.windows_item_note())
            .or_else(|| self.current_entry().is_none().then(|| NO_ENTRY.to_string()))
    }

    /// Why each action is not possible now, for the menus.
    pub(crate) fn entry_blocks(&mut self) -> EntryBlocks {
        let no_project = self.add_target_file().is_none();
        let paste = no_project
            .then(|| "Open a project first".to_string())
            .or_else(|| self.no_entries_here());
        if let Some(why) = self.no_entry() {
            let why = Some(why);
            return EntryBlocks {
                take: why.clone(),
                paste,
                up: why.clone(),
                down: why,
            };
        }
        let entry = self.current_entry().map(|(_, e)| e);
        let why = |check: &dyn Fn(&Entry) -> Result<(), ActionError>| {
            entry
                .as_ref()
                .and_then(|e| check(e).err())
                .map(|e| sentence(&e))
        };
        EntryBlocks {
            take: why(&check_whole),
            paste,
            up: why(&|e| check_shift(e, Direction::Up)),
            down: why(&|e| check_shift(e, Direction::Down)),
        }
    }

    /// While a menu is open, leaves `entry_blocks` where the row menus find it: they are drawn
    /// while the project is borrowed. A row menu's row is the selection.
    pub(super) fn share_entry_blocks(&mut self, ctx: &egui::Context) {
        if egui::Popup::is_any_open(ctx) {
            let blocks = self.entry_blocks();
            ctx.data_mut(|d| d.insert_temp(blocks_id(), blocks));
        } else {
            ctx.data_mut(|d| d.remove::<EntryBlocks>(blocks_id()));
        }
    }

    fn copy_selected(&mut self, ctx: &egui::Context) {
        if let Some(why) = self.no_entry() {
            self.status_note = Some(why);
            return;
        }
        let Some((_, entry)) = self.current_entry() else {
            return;
        };
        match entry_text(&entry) {
            Ok(text) => {
                ctx.copy_text(text);
                self.succeeded();
                self.status_note = Some(format!("Copied the {}", entry.kind_name()));
            }
            Err(e) => self.status_error = Some(format!("Could not copy the entry: {e}")),
        }
    }

    /// Copies the selected entry and takes it out. The selection moves as after a delete.
    fn cut_selected(&mut self, ctx: &egui::Context) {
        if let Some(why) = self.no_entry() {
            self.status_note = Some(why);
            return;
        }
        let Some((file, entry)) = self.current_entry() else {
            return;
        };
        let (text, edits) = match entry_text(&entry).and_then(|t| Ok((t, cut_entry(&entry)?))) {
            Ok(cut) => cut,
            Err(e) => {
                self.status_error = Some(format!("Could not cut the entry: {e}"));
                return;
            }
        };
        let next = neighbour(&entry)
            .and_then(|n| map_range(n.syntax().text_range(), &edits))
            .map(|r| r.start());
        if let Err(e) = self.edit_file(&file, EditKind::Other, |_| edits) {
            self.status_error = Some(format!("Could not cut the entry: {e}"));
            return;
        }
        ctx.copy_text(text);
        match next {
            Some(offset) => self.select_neighbour(&file, offset),
            None => self.here.selection = None,
        }
    }

    fn duplicate_selected(&mut self) {
        if let Some(why) = self.no_entry() {
            self.status_note = Some(why);
            return;
        }
        let Some((file, entry)) = self.current_entry() else {
            return;
        };
        let names = self.names_elsewhere(&file);
        let action = duplicate_entry(&entry, &names);
        self.apply_action(&file, "duplicate the entry", action);
    }

    fn move_selected(&mut self, direction: Direction) {
        if let Some(why) = self.no_entry() {
            self.status_note = Some(why);
            return;
        }
        let Some((file, entry)) = self.current_entry() else {
            return;
        };
        match shift_entry(&entry, direction) {
            Err(e @ (ActionError::First | ActionError::Last)) => {
                self.status_note = Some(sentence(&e));
            }
            action => self.apply_action(&file, "move the entry", action),
        }
    }

    /// Pastes the entries in `text` after the selected entry (into it when it is an empty menu),
    /// else at the end of the file an add goes to.
    pub fn paste_text(&mut self, text: &str) {
        if let Some(why) = self.no_entries_here() {
            self.status_note = Some(why);
            return;
        }
        let Some(file) = self.add_target_file() else {
            return;
        };
        let names = self.names_elsewhere(&file);
        let at = self.current_entry().map(|(_, e)| e);
        let Some(root) = self.live_root(&file) else {
            return;
        };
        let action = paste_entries(&root, at.as_ref(), text, &names);
        self.apply_action(&file, "paste", action);
    }

    fn live_root(&mut self, file: &Path) -> Option<Root> {
        let doc = self.ws.as_mut()?.doc_mut(file)?;
        Some(doc.parsed().root.clone())
    }

    /// The variables and images that the project's files other than `file` declare.
    fn names_elsewhere(&mut self, file: &Path) -> Vec<String> {
        let files: Vec<_> = self.ws.as_ref().map_or_else(Vec::new, |ws| {
            ws.files()
                .filter(|f| *f != file && ws.is_reachable(f))
                .map(Path::to_path_buf)
                .collect()
        });
        files
            .iter()
            .filter_map(|f| self.live_root(f))
            .flat_map(|root| declared_names(&root))
            .collect()
    }

    /// Applies an action planned on `file`'s live text as one undo step and selects its entry.
    fn apply_action(&mut self, file: &Path, what: &str, action: Result<Action, ActionError>) {
        let applied = action.map_err(|e| e.to_string()).and_then(|a| {
            self.edit_file(file, EditKind::Other, |_| a.edits)
                .map_err(|e| e.to_string())?;
            Ok((a.entry, a.renamed))
        });
        match applied {
            Ok((entry, renamed)) => {
                self.select_after_edit(file, entry);
                self.status_note = renamed_note(&renamed);
            }
            Err(why) => self.status_error = Some(format!("Could not {what}: {why}")),
        }
    }
}
