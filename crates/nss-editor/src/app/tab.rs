//! The tabs of the window: which one is open, and what each remembers.

use std::path::PathBuf;

use nss_model::Entry;
use nss_model::locate::entry_at;
use nss_model::outline::OutlineNode;
use nss_preview::columns::RowKey;

use crate::ui::inspector::{InspectorState, finish_title, section_of};

use super::{App, Selection};

/// The window's tabs, in the order of the top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Menu,
    Preview,
    Rules,
    Theme,
    Settings,
    Files,
    Text,
}

/// Tabs of one group share a [`TabState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Group {
    Entry,
    Rules,
    Theme,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 7] = [
        Tab::Menu,
        Tab::Preview,
        Tab::Rules,
        Tab::Theme,
        Tab::Settings,
        Tab::Files,
        Tab::Text,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tab::Menu => "Menu",
            Tab::Preview => "Preview",
            Tab::Rules => "Rules",
            Tab::Theme => "Theme",
            Tab::Settings => "Settings",
            Tab::Files => "Files",
            Tab::Text => "Text",
        }
    }

    /// Whether its rows are those of the built menu.
    pub(super) fn shows_menu(self) -> bool {
        matches!(self, Tab::Menu | Tab::Preview)
    }

    pub(super) fn group(self) -> Group {
        match self {
            Tab::Menu | Tab::Preview | Tab::Files | Tab::Text => Group::Entry,
            Tab::Rules => Group::Rules,
            Tab::Theme => Group::Theme,
            Tab::Settings => Group::Settings,
        }
    }
}

/// What a tab, or the tabs that share an entry, remember while another is open.
#[derive(Default)]
pub(crate) struct TabState {
    /// The selected entry: the lists, the form and the caret follow it.
    pub selection: Option<Selection>,
    /// The selected entry when it is one of Windows' own: there is nothing in the files to act on,
    /// and `selection` is `None`.
    pub windows: Option<RowKey>,
    /// The list (`variables` or `images`) or section form chosen by its outline group, while no
    /// entry is selected; see [`App::form_section`].
    pub key_form: Option<&'static str>,
    /// The inspector form's drafts and chosen modes.
    pub inspector: InspectorState,
    /// The selection the outline last revealed (opened parents, scrolled to).
    pub revealed: Option<Selection>,
    /// The active file when the tab was left: Undo and Save act on it again. A form makes its
    /// file active without a caret there.
    pub(super) active: Option<PathBuf>,
    /// The editor's caret in `active` when the tab was left; it goes back there.
    pub(super) caret: Option<(PathBuf, usize)>,
}

fn holds(nodes: &[OutlineNode], sel: &Selection) -> bool {
    nodes
        .iter()
        .any(|n| (n.range == sel.range && n.file == sel.file) || holds(&n.children, sel))
}

impl App {
    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// Opens `tab` as its button does; Text then has a file to show.
    pub fn set_tab(&mut self, tab: Tab) {
        self.switch_tab(tab);
        if tab == Tab::Text {
            self.open_some_file();
        }
    }

    /// Opens the Text tab because something in the text was asked for.
    pub fn open_text(&mut self) {
        self.switch_tab(Tab::Text);
    }

    /// Ctrl+E: to the text, and from there back to the tab before.
    pub(super) fn toggle_text(&mut self) {
        self.set_tab(match self.tab {
            Tab::Text => self.before_text,
            _ => Tab::Text,
        });
    }

    fn switch_tab(&mut self, tab: Tab) {
        if tab == self.tab {
            self.close_over();
            return;
        }
        self.drop_over();
        // Refused, it stays in its field with the reason.
        finish_title(self);
        if self.tab == Tab::Text {
            self.leave_text();
        } else {
            self.before_text = self.tab;
        }
        if self.tab.shows_menu() {
            self.forget_refused();
        }
        if self.tab == Tab::Preview || tab == Tab::Preview {
            // The tab is opened for what it shows, not for the details from the other one.
            self.columns.details = false;
        }
        self.here.inspector.leave();
        let (from, to) = (self.tab.group(), tab.group());
        self.tab = tab;
        if from == to {
            return;
        }
        let next = self.away.remove(&to).unwrap_or_default();
        let mut left = std::mem::replace(&mut self.here, next);
        let in_active = |at: &(PathBuf, usize)| self.active.as_ref() == Some(&at.0);
        let pending = self.pending_cursor.take().filter(in_active);
        left.caret = pending.or_else(|| self.caret.clone().filter(in_active));
        left.active = self.active.clone();
        self.away.insert(from, left);
        self.pending_anchor = None;
        // A caret no selection of this tab goes with: the text it is in decides, once focused.
        self.synced_cursor = None;
        let caret = self.here.caret.take();
        // Not visited yet, or its file was closed: the file stays.
        let is_open = |file: &PathBuf| {
            let has_doc = self.ws.as_ref().is_some_and(|ws| ws.doc(file).is_some());
            has_doc && self.tabs.contains(file)
        };
        let Some(file) = self.here.active.take().filter(is_open) else {
            return;
        };
        self.active = Some(file);
        if let Some(at) = caret {
            self.caret = Some(at.clone());
            self.synced_cursor = Some(at.clone());
            self.pending_cursor = Some(at);
        }
    }

    /// The section form (`theme`, `settings`) or list (`variables`, `images`) the inspector shows
    /// while no entry is selected.
    pub(crate) fn form_section(&self) -> Option<&'static str> {
        self.here.key_form.or(match self.tab {
            Tab::Theme => Some("theme"),
            Tab::Settings => Some("settings"),
            _ => None,
        })
    }

    /// Whether the open tab can show the entry at `sel`: it is in its list, or it is of a kind
    /// that will be (the outline is from the last refresh). Preview and Text have the form of any
    /// entry.
    pub(super) fn tab_shows(&mut self, sel: &Selection) -> bool {
        let Some(ws) = &self.ws else { return true };
        let o = ws.outline();
        let lists: &[&Vec<OutlineNode>] = match self.tab {
            Tab::Preview | Tab::Files | Tab::Text => return true,
            Tab::Menu => &[&o.menus],
            Tab::Rules => &[&o.rules, &o.variables, &o.images],
            Tab::Theme => &[&o.theme],
            Tab::Settings => &[&o.settings],
        };
        lists.iter().any(|nodes| holds(nodes, sel)) || self.tab_of(sel) == self.tab
    }

    /// The tab whose list has entries like the one at `sel`; Text for the others (an import, say).
    pub(super) fn tab_of(&mut self, sel: &Selection) -> Tab {
        let doc = self.ws.as_mut().and_then(|ws| ws.doc_mut(&sel.file));
        let Some(entry) = doc.and_then(|d| entry_at(&d.parsed().root, sel.range.start())) else {
            return Tab::Text;
        };
        match section_of(self, &sel.file, &entry) {
            Some("theme") => return Tab::Theme,
            Some(_) => return Tab::Settings,
            None => {}
        }
        // What is inside a menu is in the list of the menus, a rule too.
        let outermost = entry.syntax().ancestors().filter_map(Entry::cast).last();
        match outermost {
            Some(Entry::Item(_) | Entry::Menu(_) | Entry::Separator(_)) => Tab::Menu,
            Some(Entry::Modify(_) | Entry::Remove(_) | Entry::VarDecl(_) | Entry::ImageDecl(_)) => {
                Tab::Rules
            }
            _ => Tab::Text,
        }
    }

    /// Why no entry can be acted on in the open tab, when it shows none or the row that was gone to
    /// can't be selected.
    pub(super) fn no_entries_here(&self) -> Option<String> {
        (self.tab == Tab::Files)
            .then(|| "Files shows no entries: select one in Menu".to_string())
            .or_else(|| self.refused_note())
    }
}
