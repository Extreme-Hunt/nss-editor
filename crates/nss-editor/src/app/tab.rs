//! The tabs of the window: which one is open, and what each remembers.

use std::path::PathBuf;

use eframe::egui;
use nss_model::Entry;
use nss_model::locate::entry_at;
use nss_model::outline::OutlineNode;
use nss_preview::columns::RowKey;

use crate::ui::files_tab::{self, FilesState};
use crate::ui::inspector::{InspectorState, finish_title, section_of};
use crate::ui::keys_tab::KeysState;
use crate::ui::text_tab::Beside;

use super::lists::{NewRule, RuleKind};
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
    Files,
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

    /// The section whose keys it has.
    pub(crate) fn section(self) -> Option<&'static str> {
        match self {
            Tab::Theme => Some("theme"),
            Tab::Settings => Some("settings"),
            _ => None,
        }
    }

    pub(super) fn group(self) -> Group {
        match self {
            Tab::Menu | Tab::Preview | Tab::Text => Group::Entry,
            Tab::Rules => Group::Rules,
            Tab::Theme => Group::Theme,
            Tab::Settings => Group::Settings,
            Tab::Files => Group::Files,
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
    /// The rule that is being added, whose form shows instead of the selected entry's.
    pub new_rule: Option<NewRule>,
    /// The key that is chosen in Theme or Settings.
    pub keys: KeysState,
    /// What is shown in Files.
    pub files: FilesState,
    /// The inspector form's drafts and chosen modes.
    pub inspector: InspectorState,
    /// The active file when the tab was left; it is that again.
    pub(super) active: Option<PathBuf>,
    /// The editor's caret in `active` when the tab was left; it goes back there.
    pub(super) caret: Option<(PathBuf, usize)>,
}

impl TabState {
    /// Has `change` look at each file it is about.
    pub(super) fn follow(&mut self, change: impl Fn(&mut PathBuf)) {
        let selected = self.selection.as_mut().map(|s| &mut s.file);
        let caret = self.caret.as_mut().map(|(file, _)| file);
        selected
            .into_iter()
            .chain(&mut self.active)
            .chain(caret)
            .for_each(change);
    }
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
        self.text.beside = None;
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
        // The page that is over it has to stay, and with it what is behind.
        if self.is_applying() {
            return;
        }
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
        self.forget_refused();
        let (from, to) = (self.tab.group(), tab.group());
        if from != to || self.tab == Tab::Preview || tab == Tab::Preview {
            // The tab is opened for what it shows, not for the details from the other one.
            self.columns.details = false;
        }
        self.here.inspector.leave();
        self.here.new_rule = None;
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

    /// Whether the open tab can show the entry at `sel`: it is of the kind of its list, or in it.
    /// Preview, Files and Text have the form of any entry.
    pub(super) fn tab_shows(&mut self, sel: &Selection) -> bool {
        let Some(ws) = &self.ws else { return true };
        let o = ws.outline();
        let in_list = match self.tab {
            Tab::Preview | Tab::Files | Tab::Text => return true,
            Tab::Menu | Tab::Rules => false,
            Tab::Theme => holds(&o.theme, sel),
            Tab::Settings => holds(&o.settings, sel),
        };
        in_list || self.tab_of(sel) == self.tab
    }

    /// The tab whose list has entries like the one at `sel`; Text for the others (an import, say).
    pub(crate) fn tab_of(&mut self, sel: &Selection) -> Tab {
        let doc = self.ws.as_mut().and_then(|ws| ws.doc_mut(&sel.file));
        let Some(entry) = doc.and_then(|d| entry_at(&d.parsed().root, sel.range.start())) else {
            return Tab::Text;
        };
        match section_of(self, &sel.file, &entry) {
            Some("theme") => return Tab::Theme,
            Some(_) => return Tab::Settings,
            None => {}
        }
        if RuleKind::of(&entry).is_some() {
            // The lists have what Shell reads.
            let ws = self.ws.as_ref();
            return match ws.is_some_and(|ws| ws.is_reachable(&sel.file)) {
                true => Tab::Rules,
                false => Tab::Text,
            };
        }
        // What is inside a menu is in the list of the menus.
        let outermost = entry.syntax().ancestors().filter_map(Entry::cast).last();
        match outermost {
            Some(Entry::Item(_) | Entry::Menu(_) | Entry::Separator(_)) => Tab::Menu,
            _ => Tab::Text,
        }
    }

    /// Why no entry can be acted on in the open tab: it shows none, the selected one is out of
    /// sight, or the row that was gone to can't be selected. Every key and menu item that is for the
    /// selected entry asks this.
    pub(super) fn no_entries_here(&self) -> Option<String> {
        self.why_not_here(self.entry_in_sight())
    }

    /// [`Self::no_entries_here`] for a paste: into a submenu goes what shows in its open column,
    /// also in a narrow window, which has the submenu's own row in the column before.
    pub(super) fn no_paste_here(&self) -> Option<String> {
        let is_open = || {
            let row = self.selected_row();
            self.tab == Tab::Menu && row.is_some() && row == self.column_path.last()
        };
        self.why_not_here(self.entry_in_sight() || is_open())
    }

    fn why_not_here(&self, in_sight: bool) -> Option<String> {
        let why = match self.tab {
            _ if self.here.new_rule.is_some() => Some("Say first what the new rule finds"),
            Tab::Files if files_tab::is_making(self) => Some("Create or cancel the new file first"),
            Tab::Files if files_tab::chosen_file(self).is_none() => Some("Choose a file first"),
            _ => (!in_sight).then_some("The selected entry is not in sight"),
        };
        why.map(String::from).or_else(|| self.refused_note())
    }

    /// Whether the tab shows the selected entry, in its form or its list: a narrow window shows one
    /// part of the tab at a time. True when nothing is selected.
    fn entry_in_sight(&self) -> bool {
        if !self.columns.narrow || self.chosen() == (None, None) {
            return true;
        }
        match self.tab {
            Tab::Menu => self.columns.details || self.selected_is_in_last(),
            Tab::Preview => self.columns.details || self.selected_is_shown(),
            Tab::Rules => self.columns.details || self.list.in_list,
            Tab::Theme | Tab::Settings => self.here.keys.shows_chosen(),
            Tab::Files => self.here.files.shows_entries(),
            // The caret is in it.
            Tab::Text => self.text.beside != Some(Beside::Files),
        }
    }

    /// Whether the keyboard is at something that is no entry (a file, a problem, an open list or
    /// menu), so that its keys are not for the selected one.
    pub(super) fn keys_are_elsewhere(&self, ctx: &egui::Context) -> bool {
        let at_other = match self.tab {
            Tab::Files => files_tab::is_at_file(self, ctx),
            Tab::Text => self.text.in_lists,
            _ => false,
        };
        at_other || egui::Popup::is_any_open(ctx)
    }
}
