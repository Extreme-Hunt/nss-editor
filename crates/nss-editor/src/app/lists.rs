//! The lists of the Rules tab: their rows as of the last build of the preview, and which one is
//! selected. The app's selection says that; here is only its row.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use eframe::egui;
use nss_eval::{System, id_info, is_fixed};
use nss_model::ast::PropValue;
use nss_model::locate::entry_starting_at;
use nss_model::outline::{OutlineNode, as_label, project_outline};
use nss_model::rule_text::{Says, Words, says};
use nss_model::templates::{NewEntry, entry_template, rule_template};
use nss_model::{Entry, Property, Root};
use nss_preview::columns::RowKey;
use nss_preview::{FieldValue, RuleLog, SourceRef, fixed_variables, shown_title};
use rowan::TextRange;

use crate::document::EditKind;
use crate::drop::FILE_CHANGED;
use crate::preview_state::{PreviewState, same_file};
use crate::ui::over::row_id;
use nss_model::project::relative;

use super::{App, Placement, Selection, Tab};

/// The kinds of the Rules tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RuleKind {
    #[default]
    Rules,
    Variables,
    Images,
}

impl RuleKind {
    pub const ALL: [RuleKind; 3] = [RuleKind::Rules, RuleKind::Variables, RuleKind::Images];

    pub fn name(self) -> &'static str {
        match self {
            RuleKind::Rules => "Rules",
            RuleKind::Variables => "Variables",
            RuleKind::Images => "Images",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            RuleKind::Rules => "Change Windows' entries",
            RuleKind::Variables => "Names you can reuse",
            RuleKind::Images => "Icons with a name",
        }
    }

    /// The kind `entry` is of.
    pub fn of(entry: &Entry) -> Option<RuleKind> {
        Some(match entry {
            Entry::Modify(_) | Entry::Remove(_) => RuleKind::Rules,
            Entry::VarDecl(_) => RuleKind::Variables,
            Entry::ImageDecl(_) => RuleKind::Images,
            _ => return None,
        })
    }
}

/// What a row says.
pub(crate) struct RowText {
    pub title: String,
    pub about: Option<String>,
    /// More of it, for the tooltip.
    pub hint: Option<String>,
    /// The name of the image to show with it.
    pub image: Option<String>,
}

pub(crate) struct ListRow {
    pub sel: Selection,
    node: OutlineNode,
    /// Worked out when the row is first in sight.
    text: Option<Arc<RowText>>,
}

#[derive(Default)]
pub(crate) struct ListState {
    /// The chosen kind of the Rules tab; it follows the selection.
    pub kind: RuleKind,
    /// A narrow window shows the list instead of the kinds.
    pub in_list: bool,
    /// What the rows are of: the kind, the refresh and the build of the preview.
    built: Option<(RuleKind, u64, u64)>,
    pub rows: Vec<ListRow>,
    /// Their files as they were read for that build, as far as they were asked for.
    roots: HashMap<PathBuf, Root>,
    /// The variables that have one value, as of a refresh.
    fixed: Option<(u64, Rc<HashSet<String>>)>,
    /// The file most rows are from, which goes without saying.
    main_file: Option<PathBuf>,
    /// The row of the selection. After an edit it stays until the list has that edit.
    pub selected: Option<usize>,
    /// The row that was gone to last, when it can't be selected.
    pub(super) refused: Option<Refused>,
    /// Scroll to this row.
    pub reveal: Option<usize>,
    /// The kinds get the focus, which the list had.
    pub to_kinds: bool,
}

/// A row that couldn't be selected.
pub(super) struct Refused {
    /// Its entry, which moves along with the edits; `None` when they took it.
    pub key: Option<RowKey>,
    /// Its place in the rows.
    row: usize,
}

/// A new rule: nothing is written before it is said what it finds.
pub(crate) struct NewRule {
    pub kind: NewEntry,
    pub find: String,
    /// Its field gets the focus.
    pub focus: bool,
    /// Why it couldn't be written.
    pub refused: Option<String>,
}

impl ListState {
    /// The tab is left: what was gone to last counts no more.
    pub(super) fn leave(&mut self) {
        (self.selected, self.refused) = (None, None);
    }

    /// The row Tab gets to.
    pub fn stop(&self) -> usize {
        let refused = self.refused.as_ref().map(|r| r.row);
        refused.or(self.selected).unwrap_or(0)
    }

    /// Which entry row `i` is, as the columns have it.
    pub fn key(&self, i: usize) -> RowKey {
        let sel = &self.rows[i].sel;
        let same = |r: &&ListRow| r.sel.range == sel.range && r.sel.file == sel.file;
        RowKey::Own {
            source: SourceRef {
                file: sel.file.clone(),
                range: sel.range,
            },
            nth: self.rows[..i].iter().filter(same).count(),
        }
    }

    fn find(&self, key: &RowKey) -> Option<usize> {
        let RowKey::Own { source, nth } = key else {
            return None;
        };
        let is_it = |r: &ListRow| r.sel.range == source.range && r.sel.file == source.file;
        let mut rows = self.rows.iter().enumerate().filter(|(_, r)| is_it(r));
        rows.nth(*nth).map(|(i, _)| i)
    }
}

/// The words of a project for what a rule says (see [`says`]).
struct ProjectWords<'a> {
    preview: &'a mut PreviewState,
    system: &'a dyn System,
    /// The rule in the text the preview was built from; `None` while that is another one.
    rule: Option<(&'a Path, TextRange)>,
    /// The variables that have one value.
    fixed: &'a HashSet<String>,
}

impl Words for ProjectWords<'_> {
    fn id_title(&self, id: &str) -> Option<String> {
        id_info(id).map(|info| info.title.clone())
    }

    fn value(&mut self, p: &Property) -> Option<String> {
        let (file, range) = self.rule?;
        let PropValue::Expr(expr) = p.value() else {
            return None;
        };
        // What the preview says is of the right-click it shows.
        if !is_fixed(&expr, &|var| self.fixed.contains(var)) {
            return None;
        }
        let name = p.canonical();
        match self
            .preview
            .field_value(self.system, file, range, &name, &expr)?
        {
            FieldValue::Yes => Some("true".into()),
            FieldValue::No => Some("false".into()),
            FieldValue::Text(text) => Some(text),
            FieldValue::CantEvaluate(_) | FieldValue::SideEffect => None,
        }
    }
}

impl App {
    /// The kind whose list is open.
    pub(crate) fn list_kind(&self) -> Option<RuleKind> {
        (self.tab == Tab::Rules).then_some(self.list.kind)
    }

    /// The numbers of rules, variables and images.
    pub(crate) fn rule_counts(&self) -> [usize; 3] {
        self.ws.as_ref().map_or([0; 3], |ws| {
            let o = ws.outline();
            [&o.rules, &o.variables, &o.images].map(Vec::len)
        })
    }

    /// Shows the list of `kind`, with nothing selected.
    pub(crate) fn show_rule_kind(&mut self, kind: RuleKind) {
        if kind != self.list.kind {
            self.list.kind = kind;
            self.select_nothing();
        }
    }

    /// What `rule` of `file` says. `built`: it is from the text the preview was built from, which
    /// can then say what its expressions come to.
    pub(crate) fn says(&mut self, file: &Path, rule: &Entry, built: bool) -> Says {
        let fixed = self.fixed_variables();
        let mut words = ProjectWords {
            preview: &mut self.preview,
            system: self.system.as_ref(),
            rule: built.then(|| (file, rule.syntax().text_range())),
            fixed: &fixed,
        };
        says(rule, &mut words)
    }

    /// The variables that have one value, whatever is right-clicked; found once per refresh.
    fn fixed_variables(&mut self) -> Rc<HashSet<String>> {
        let Some(ws) = &self.ws else {
            return Rc::default();
        };
        let now = ws.generation();
        match &self.list.fixed {
            Some((generation, fixed)) if *generation == now => fixed.clone(),
            _ => {
                let fixed = Rc::new(fixed_variables(&ws.preview_project()));
                self.list.fixed = Some((now, fixed.clone()));
                fixed
            }
        }
    }

    /// What the rule at `range` of `file` did in the menu, when that is of the text as it is.
    pub(crate) fn rule_log(&self, file: &Path, range: TextRange) -> Option<&RuleLog> {
        let tree = self.preview.tree.as_ref()?;
        let current = self.preview.built_for == self.ws.as_ref()?.generation();
        let mut rules = tree.rules.iter().filter(|_| current);
        rules.find(|r| r.source.range == range && same_file(&r.source.file, file))
    }

    /// Call after the preview was built: the rows are those of the build, and the selection has its
    /// row there.
    pub(super) fn sync_list(&mut self, ctx: &egui::Context) {
        let current = self.current_entry();
        if self.tab == Tab::Rules
            && let Some(kind) = current.as_ref().and_then(|(_, e)| RuleKind::of(e))
        {
            self.list.kind = kind;
        }
        let (Some(of), Some(ws)) = (self.list_kind(), self.ws.as_ref()) else {
            return;
        };
        let built = (of, ws.generation(), self.preview.rebuild_count());
        let same = self.list.built.is_some_and(|b| b.0 == of);
        let pending = ws.refresh_pending();
        if self.list.built != Some(built) {
            self.build_list(of);
            self.list.built = Some(built);
            self.select_refused_row(ctx, same);
        }
        if same && pending {
            return;
        }
        let current = current.filter(|(file, _)| self.errors_note(file).is_none());
        let selected = current.and_then(|(file, e)| {
            let start = e.syntax().text_range().start();
            let is_it = |r: &ListRow| r.sel.range.start() == start && same_file(&r.sel.file, &file);
            // Of a file that is imported twice, the row that was selected stays so.
            let rows = &self.list.rows;
            let same = self
                .list
                .selected
                .filter(|i| rows.get(*i).is_some_and(is_it));
            same.or_else(|| rows.iter().position(is_it))
        });
        let before = std::mem::replace(&mut self.list.selected, selected);
        if selected == before && same {
            return;
        }
        self.list.reveal = selected;
        // The row has another place now: the keyboard focus goes along.
        if let (Some(old), Some(new)) = (before, selected)
            && same
            && ctx.memory(|m| m.focused()) == Some(row_id(of.name(), old))
        {
            ctx.memory_mut(|m| m.request_focus(row_id(of.name(), new)));
        }
    }

    /// Selects the row that couldn't be before the build, where it is now, unless something else
    /// was since. The keyboard focus goes along with it, never to the row in its place.
    fn select_refused_row(&mut self, ctx: &egui::Context, same: bool) {
        let Some(Refused { key, row }) = self.list.refused.take().filter(|_| same) else {
            return;
        };
        if self.here.selection.is_some() {
            return;
        }
        let now = key.as_ref().and_then(|key| self.list.find(key));
        let widget = |i| row_id(self.list.kind.name(), i);
        let has_focus = ctx.memory(|m| m.has_focus(widget(row)));
        if now != Some(row) && has_focus {
            ctx.memory_mut(|m| match now {
                Some(i) => m.request_focus(widget(i)),
                None => m.surrender_focus(widget(row)),
            });
        }
        let Some(i) = now else { return };
        if self
            .row_refusal(&self.list.rows[i].sel.file, true)
            .is_some()
        {
            self.list.refused = Some(Refused { key, row: i });
        } else {
            let late = self.columns.late.take();
            if self.select_row_of_list(i) {
                self.columns.open_late(late, has_focus);
            }
        }
    }

    fn build_list(&mut self, of: RuleKind) {
        let Some(ws) = self.ws.as_ref() else { return };
        // As the preview: a file with errors as it last was.
        let last_good;
        let outline = match ws.stale_files().is_empty() {
            true => ws.outline(),
            false => {
                last_good = project_outline(&ws.preview_project());
                &last_good
            }
        };
        let rows = match of {
            RuleKind::Rules => &outline.rules,
            RuleKind::Variables => &outline.variables,
            RuleKind::Images => &outline.images,
        };
        let list = &mut self.list;
        let mut files: Vec<(&PathBuf, usize)> = Vec::new();
        for n in rows {
            match files.iter_mut().find(|(f, _)| *f == &n.file) {
                Some((_, count)) => *count += 1,
                None => files.push((&n.file, 1)),
            }
        }
        // Of as many the first.
        let most = files.iter().rev().max_by_key(|(_, count)| *count);
        list.main_file = most.map(|(f, _)| (*f).clone());
        list.roots.clear();
        list.rows = rows
            .iter()
            .map(|node| ListRow {
                sel: Selection {
                    file: node.file.clone(),
                    range: node.range,
                },
                node: node.clone(),
                text: None,
            })
            .collect();
    }

    /// The entry of row `i`, in the text its place is of.
    pub(crate) fn list_entry(&mut self, i: usize) -> Option<Entry> {
        let sel = self.list.rows.get(i)?.sel.clone();
        if !self.list.roots.contains_key(&sel.file) {
            let root = self.built_root(&sel.file)?;
            self.list.roots.insert(sel.file.clone(), root);
        }
        entry_starting_at(self.list.roots.get(&sel.file)?, sel.range.start())
    }

    /// The text of `file` that the preview was built from: one with errors as it last was.
    pub(crate) fn built_root(&mut self, file: &Path) -> Option<Root> {
        let ws = self.ws.as_mut()?;
        match ws.stale_files().iter().any(|f| same_file(f, file)) {
            true => Some(ws.preview_project().file(file)?.text.root()),
            false => ws.parsed(file),
        }
    }

    pub(crate) fn list_text(&mut self, i: usize) -> Arc<RowText> {
        if let Some(text) = &self.list.rows[i].text {
            return text.clone();
        }
        let text = Arc::new(self.row_text(i));
        self.list.rows[i].text = Some(text.clone());
        text
    }

    fn row_text(&mut self, i: usize) -> RowText {
        let node = self.list.rows[i].node.clone();
        let value = |v: Option<nss_syntax::SyntaxNode>| v.map(|v| as_label(&v.text().to_string()));
        let (mut hint, mut image) = (None, None);
        let mut about = Vec::new();
        let title = match self.list_entry(i) {
            Some(rule @ (Entry::Modify(_) | Entry::Remove(_))) => {
                let says = self.says(&node.file, &rule, true);
                about.push(says.what);
                let idle = self.rule_log(&node.file, node.range);
                if let Some(idle) = idle.and_then(|log| log.idle.clone()) {
                    about.push(idle.short);
                    hint = idle.why;
                }
                says.which
            }
            Some(Entry::VarDecl(d)) => {
                about.extend(value(d.value()));
                node.label.clone()
            }
            Some(Entry::ImageDecl(d)) => {
                image = d.names().first().cloned();
                about.extend(value(d.value()));
                node.label.clone()
            }
            _ => node.label.clone(),
        };
        if !node.within.is_empty() {
            let names: Vec<_> = node.within.iter().map(|m| shown_title(m)).collect();
            about.push(format!("in {}", names.join(" / ")));
        }
        let elsewhere = self.list.main_file.as_ref() != Some(&node.file);
        if let Some(ws) = self.ws.as_ref().filter(|_| elsewhere) {
            about.push(relative(ws.root(), &node.file));
        }
        RowText {
            title,
            about: (!about.is_empty()).then(|| about.join(" · ")),
            hint,
            image,
        }
    }

    /// Selects row `i`. When it does not match the text any more nothing is, and the status line
    /// says why.
    pub(crate) fn select_row_of_list(&mut self, i: usize) -> bool {
        let Some(sel) = self.list.rows.get(i).map(|r| r.sel.clone()) else {
            return false;
        };
        let selected = self.click_row(sel, true);
        if !selected {
            self.select_nothing();
        }
        self.columns.late = None;
        self.list.selected = selected.then_some(i);
        self.list.refused = (!selected).then(|| Refused {
            key: Some(self.list.key(i)),
            row: i,
        });
        self.list.reveal = Some(i);
        selected
    }

    /// See [`Self::refused_note`].
    pub(super) fn refused_row_note(&self) -> Option<String> {
        self.list_kind()?;
        let row = self.list.rows.get(self.list.refused.as_ref()?.row)?;
        let here = self.here.selection.is_none();
        here.then(|| {
            let why = self.row_refusal(&row.sel.file, true);
            why.unwrap_or_else(|| FILE_CHANGED.into())
        })
    }

    /// See [`Self::select_focused`].
    pub(super) fn select_focused_row(&mut self, focused: egui::Id) {
        let Some(of) = self.list_kind() else { return };
        let mut all = 0..self.list.rows.len();
        let Some(i) = all.find(|i| row_id(of.name(), *i) == focused) else {
            return;
        };
        if self.list.selected != Some(i) || self.here.new_rule.is_some() {
            self.select_row_of_list(i);
        }
    }

    /// Goes back to the list from the form, with the focus on its row.
    pub(super) fn back_to_list(&mut self, ctx: &egui::Context) {
        self.here.new_rule = None;
        self.columns.details = false;
        if let Some(of) = self.list_kind() {
            let stop = self.list.stop();
            self.list.reveal = Some(stop);
            ctx.memory_mut(|m| m.request_focus(row_id(of.name(), stop)));
        }
        ctx.request_repaint();
    }

    /// The next entry of the list the selected one is in, else the one before it; `None` too when
    /// the list isn't of the text as it is.
    pub(super) fn next_in_list(&self) -> Option<Selection> {
        let ws = self.ws.as_ref()?;
        let i = self.list.selected?;
        (self.list_kind().is_some() && !ws.refresh_pending()).then_some(())?;
        let rows = &self.list.rows;
        let near = rows.get(i + 1..)?.first().or_else(|| rows[..i].last());
        near.map(|r| r.sel.clone())
    }

    /// Adds an entry of the shown kind, below the selected one or at the end of the file with the
    /// last of its kind. A variable's or image's name is there to be typed over; a rule waits for
    /// what it is to find (see [`Self::write_new_rule`]).
    pub(crate) fn add_to_list(&mut self) {
        let kind = match self.list.kind {
            RuleKind::Rules => {
                self.start_new_rule(NewEntry::Modify);
                return;
            }
            RuleKind::Variables => NewEntry::Variable,
            RuleKind::Images => NewEntry::Image,
        };
        if self.insert_in_list(kind, None, |root| entry_template(kind, root)) {
            self.columns.details = true;
            self.columns.to_fields = true;
        }
    }

    pub(crate) fn start_new_rule(&mut self, kind: NewEntry) {
        // Else its row would be selected while something is typed here.
        self.list.refused = None;
        self.here.new_rule = Some(NewRule {
            kind,
            find: String::new(),
            focus: true,
            refused: None,
        });
        self.columns.details = true;
        self.status_note = None;
    }

    /// Writes the rule that was started, now that what it finds is typed into the field `typed`.
    /// Whether it did.
    pub(crate) fn write_new_rule(&mut self, typed: egui::Id) -> bool {
        let Some(NewRule { kind, find, .. }) = &self.here.new_rule else {
            return false;
        };
        let (kind, find) = (*kind, find.clone());
        let text = |root: &Root| rule_template(kind, &find, root);
        let done = self.insert_in_list(kind, Some(typed), text);
        if let Some(rule) = &mut self.here.new_rule {
            let why = self
                .status_note
                .clone()
                .or_else(|| self.status_error.clone());
            rule.refused = why.filter(|_| !done);
        }
        done
    }

    /// Inserts a new entry and selects it; `false`, with the reason in the status line, when that
    /// can't be.
    fn insert_in_list(
        &mut self,
        kind: NewEntry,
        typed: Option<egui::Id>,
        text: impl FnOnce(&Root) -> String,
    ) -> bool {
        let after = self.here.selection.clone();
        let file = match (&after, self.list.rows.last(), &self.ws) {
            (Some(sel), ..) => sel.file.clone(),
            (None, Some(row), _) => row.sel.file.clone(),
            (None, None, Some(ws)) => ws.root().join("shell.nss"),
            _ => return false,
        };
        self.status_note = self.errors_note(&file);
        if self.status_note.is_some() {
            return false;
        }
        let at = after.map(|s| s.range.start());
        let mut edit = EditKind::Other;
        if let Some(field) = typed {
            self.typing_into(&file, field);
            edit = EditKind::Typing;
        }
        self.insert_new(&file, at, (kind, Placement::After, edit), text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Also when it is more than a note.
    #[test]
    fn the_form_of_a_new_rule_says_why_it_is_not_written() {
        let td = tempfile::tempdir().unwrap();
        std::fs::write(td.path().join("shell.nss"), "").unwrap();
        let mut app = App::new(Some(td.path().to_path_buf()), None);
        app.finish_work();
        app.tab = Tab::Rules;
        app.here.selection = Some(Selection {
            file: td.path().join("gone.nss"),
            range: TextRange::default(),
        });
        app.start_new_rule(NewEntry::Modify);
        app.here.new_rule.as_mut().unwrap().find = "x".into();
        assert!(!app.write_new_rule(egui::Id::unique("find")));
        let refused = app.here.new_rule.unwrap().refused.unwrap();
        assert!(refused.starts_with("Could not add the entry"), "{refused}");
    }
}
