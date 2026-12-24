//! The keyboard shortcuts of the window.

use std::time::Instant;

use eframe::egui::{self, Event, InputState, Key, KeyboardShortcut, Modifiers};

use super::App;
use crate::ui;

pub(super) const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);

pub(super) const REDO_Y: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);

pub(super) const REDO_SHIFT_Z: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);

pub(super) const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);

pub(super) const SAVE_ALL: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);

pub(super) const FORMAT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::SHIFT.plus(Modifiers::ALT), Key::F);

/// Shows or hides the text.
pub(super) const TEXT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::E);

pub(super) const DUPLICATE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::D);

pub(super) const MOVE_UP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowUp);

pub(super) const MOVE_DOWN: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::ALT, Key::ArrowDown);

/// `consume_shortcut` for a shortcut without Ctrl. For those the window also sends the text the
/// key types (`F` for Shift+Alt+F), right after the key: it goes too, or the focused text field
/// would type it.
pub(super) fn consume_shortcut_and_text(i: &mut InputState, shortcut: &KeyboardShortcut) -> bool {
    let mut pressed = false;
    let mut after_key = false;
    i.events.retain(|event| {
        let its_text = after_key && matches!(event, Event::Text(_));
        after_key = matches!(
            event,
            Event::Key { key, modifiers, pressed: true, .. }
                if *key == shortcut.logical_key && modifiers.matches_logically(shortcut.modifiers)
        );
        pressed |= after_key;
        !after_key && !its_text
    });
    pressed
}

impl App {
    /// Whether a modal dialog (unsaved changes, Restore, Apply, Switch back, Reload, Install
    /// folder or a conflict) is up. The image picker is modal too, but has text fields (see
    /// `handle_shortcuts`).
    pub(super) fn modal_open(&self) -> bool {
        self.dialogs.unsaved.is_some()
            || self.dialogs.recover.is_some()
            || self.dialogs.apply.is_some()
            || self.dialogs.switch_back.is_some()
            || self.dialogs.reload
            || self.dialogs.install_folder.is_some()
            || self
                .ws
                .as_ref()
                .is_some_and(|ws| !ws.conflicts().is_empty())
    }

    pub(super) fn handle_shortcuts(&mut self, ctx: &egui::Context, now: Instant) {
        // Behind the image picker nothing may act on the document either, but undo and redo stay
        // for the picker's own text fields.
        if self.inspector.picker_open() && !self.modal_open() {
            return;
        }
        // The find fields keep undo and redo for what is typed into them.
        let in_find = !self.modal_open() && ui::find::field_focused(ctx);
        // Most specific first: `consume_shortcut` ignores extra Shift.
        let (redo, undo, save_all, save, format, text) = ctx.input_mut(|i| {
            let redo =
                !in_find && (i.consume_shortcut(&REDO_SHIFT_Z) | i.consume_shortcut(&REDO_Y));
            let undo = !in_find && i.consume_shortcut(&UNDO);
            let save_all = i.consume_shortcut(&SAVE_ALL);
            let save = i.consume_shortcut(&SAVE);
            let format = consume_shortcut_and_text(i, &FORMAT);
            let text = i.consume_shortcut(&TEXT);
            (redo, undo, save_all, save, format, text)
        });
        // Behind a modal prompt the keys are swallowed: the document must not
        // change, or be saved, while the prompt asks about it.
        if self.modal_open() {
            return;
        }
        // Del deletes the entry unless a text field has the focus (the text editor and the form's
        // text fields keep it as a text delete). A focused row or button does not count: a row
        // selected with the keyboard keeps the focus. A search result does: it is no entry.
        // Nor does one in an open list or menu.
        let elsewhere = self.search.in_results() || egui::Popup::is_any_open(ctx);
        let delete = !elsewhere
            && !ctx.text_edit_focused()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete));
        if delete {
            self.delete_selected();
        }
        if !elsewhere {
            self.entry_shortcuts(ctx);
        }
        self.find_shortcuts(ctx);
        if text && self.ws.is_some() && self.panels.preview {
            self.set_text_shown(!self.panels.text);
        }
        if undo {
            self.undo(now);
        }
        if redo {
            self.redo(now);
        }
        if format {
            self.format_document();
        }
        if save_all {
            self.user_save(true);
        } else if save {
            self.user_save(false);
        }
    }
}
