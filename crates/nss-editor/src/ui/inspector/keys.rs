//! The theme and settings forms: every key of the section's catalog, grouped, each with its
//! mode, its widget, its effective value, the line that sets it and the lines it overrides.
//!
//! Where a key comes from is the preview build's answer (`key_values`), so it can lag the text
//! by a refresh. An edit therefore re-finds the winning assignment in the live text of its file
//! (at the same start with the same key; in a file not imported inside a section, else the
//! file's last assignment of the key) and is refused when it is not there. A key set nowhere
//! is added to the target file, never to a file imported inside a section.

use std::collections::HashMap;
use std::collections::hash_map::Entry as MapEntry;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, Button, ComboBox, Layout, UiBuilder};
use nss_model::ast::{Assign, AstNode, Section};
use nss_model::form::{BoolStyle, FieldState, Literal, Stop, Widget, key_edits, value_state};
use nss_model::keys::{KeyField, canonical_key, key_fields};
use nss_model::locate::entry_starting_at;
use nss_model::section_edit::{KeySite, key_sites};
use nss_model::{Entry, Root};
use nss_preview::{KeySource, KeyValue};
use nss_syntax::{SyntaxKind, SyntaxNode};
use rowan::TextSize;

use super::fields::{Mode, Shown, needs_own_line, value_id, value_label};
use super::widgets::{self, Numbers};
use super::{FieldKey, draft_written, keep_draft, read_only_value};
use crate::app::{App, Selection};
use crate::document::EditKind;
use crate::drop::FILE_CHANGED;
use crate::preview_state::same_file;
use crate::workspace::Workspace;

/// How deep partial imports are followed back to the section they sit in.
const MAX_PARTIAL_DEPTH: usize = 16;

/// The section (`theme` or `settings`) a theme or settings entry of `file` belongs to: the keys
/// of its enclosing sections, after those of the section a partial import of the file sits in.
pub(super) fn section_of(app: &mut App, file: &Path, entry: &Entry) -> Option<&'static str> {
    let node = match entry {
        Entry::Section(s) => s.syntax().clone(),
        Entry::Assign(a) => a.syntax().clone(),
        _ => return None,
    };
    let mut path = partial_prefix(app.ws.as_mut()?, file, 0)?;
    path.extend(local_path(&node)?);
    let first = path.first()?;
    ["theme", "settings"]
        .into_iter()
        .find(|s| first.eq_ignore_ascii_case(s))
}

/// The key path of a section or assignment from its file's top level: the enclosing sections'
/// keys, then its own. `None` when it sits in anything but sections (a menu body).
fn local_path(node: &SyntaxNode) -> Option<Vec<String>> {
    let own = Section::cast(node.clone())
        .map(|s| s.key())
        .or_else(|| Assign::cast(node.clone()).map(|a| a.key()))?;
    let mut path = enclosing_sections(node)?;
    path.extend(own);
    Some(path)
}

/// The keys of the sections around `node`, outermost first; `None` when something else (a menu
/// body) encloses it.
fn enclosing_sections(node: &SyntaxNode) -> Option<Vec<String>> {
    let mut keys = Vec::new();
    for anc in node.ancestors().skip(1) {
        match anc.kind() {
            SyntaxKind::BLOCK => {}
            SyntaxKind::SECTION => keys.push(Section::cast(anc)?.key()),
            SyntaxKind::ROOT => break,
            _ => return None,
        }
    }
    keys.reverse();
    Some(keys.concat())
}

/// The section path `file`'s top level sits under: empty for a file imported at the top level
/// (or not at all), the enclosing sections' keys for a partial import (`theme{ import '…' }`).
/// `None` when a partial import of it sits in a menu body. From the last refresh's text.
fn partial_prefix(ws: &mut Workspace, file: &Path, depth: usize) -> Option<Vec<String>> {
    let edge = ws
        .project()
        .imports
        .iter()
        .find(|e| e.partial && same_file(&e.to, file))
        .cloned();
    let Some(edge) = edge else {
        return Some(Vec::new());
    };
    if depth >= MAX_PARTIAL_DEPTH {
        return None;
    }
    let root = ws.parsed(&edge.from)?;
    let import = root
        .syntax()
        .descendants()
        .find(|n| n.kind() == SyntaxKind::IMPORT && n.text_range() == edge.range)?;
    let mut prefix = partial_prefix(ws, &edge.from, depth + 1)?;
    prefix.extend(enclosing_sections(&import)?);
    Some(prefix)
}

/// The assignment of `key` that starts at `start` in `root` (a file whose top level sits under
/// `prefix`), as a key site of `section`; `None` when what starts there is not that key.
fn refind(
    root: &Root,
    section: &str,
    prefix: &[String],
    start: TextSize,
    key: &str,
) -> Option<KeySite> {
    let Entry::Assign(assign) = entry_starting_at(root, start)? else {
        return None;
    };
    let mut path = prefix.to_vec();
    path.extend(local_path(assign.syntax())?);
    if !path.first()?.eq_ignore_ascii_case(section) {
        return None;
    }
    let path = &path[1..];
    let canonical = canonical_key(path);
    (canonical == key).then(|| KeySite {
        canonical,
        written: path.join("."),
        value: assign.value(),
        assign,
    })
}

/// The last assignment of `key` in `root`: one added since the preview last read the project.
fn added_site(root: &Root, section: &str, key: &str) -> Option<KeySite> {
    key_sites(root, section)
        .into_iter()
        .rfind(|s| s.canonical == key)
}

/// The key's assignment in the live text of a file whose top level sits under `prefix`: the
/// winner at `start` when it is still there, else (an edit earlier in a non-partial file moved
/// it) the file's last assignment of the key, which `last` gives. With no winner known, one
/// added since the last build. `None`: not found (an edit then says `FILE_CHANGED`).
fn live_site(
    root: &Root,
    section: &str,
    prefix: &[String],
    start: Option<TextSize>,
    key: &str,
    last: impl FnOnce() -> Option<KeySite>,
) -> Option<KeySite> {
    let found = start.and_then(|start| refind(root, section, prefix, start, key));
    match found {
        Some(site) => Some(site),
        None if prefix.is_empty() => last(),
        None => None,
    }
}

/// What the rows of one frame share about one file: the section path its top level sits under,
/// and (per document version) its live parse and the last assignment of each key in it.
struct FileRead {
    prefix: Option<Vec<String>>,
    version: Option<u64>,
    root: Option<Root>,
    /// The last assignment of each key (canonical), built when a row first needs it.
    last: Option<HashMap<String, KeySite>>,
}

impl FileRead {
    /// The file's last assignment of `key` in `section`.
    fn last_site(&mut self, section: &str, key: &str) -> Option<KeySite> {
        let root = self.root.as_ref()?;
        let last = self.last.get_or_insert_with(|| {
            key_sites(root, section)
                .into_iter()
                .map(|s| (s.canonical.clone(), s))
                .collect()
        });
        last.get(key).cloned()
    }
}

/// One frame's [`FileRead`]s, so that no row walks a whole file.
#[derive(Default)]
struct FrameFiles(HashMap<PathBuf, FileRead>);

impl FrameFiles {
    fn read(&mut self, app: &mut App, file: &Path) -> &mut FileRead {
        let version = app
            .ws
            .as_ref()
            .and_then(|ws| ws.doc(file))
            .map(|d| d.version());
        let live = |app: &mut App| {
            app.ws
                .as_mut()
                .and_then(|ws| ws.doc_mut(file))
                .map(|d| d.parsed().root.clone())
        };
        match self.0.entry(file.to_path_buf()) {
            MapEntry::Occupied(o) => {
                let read = o.into_mut();
                if read.version != version {
                    // The file was edited this frame: read it again.
                    read.version = version;
                    read.root = live(app);
                    read.last = None;
                }
                read
            }
            MapEntry::Vacant(v) => {
                let prefix = app.ws.as_mut().and_then(|ws| partial_prefix(ws, file, 0));
                v.insert(FileRead {
                    prefix,
                    version,
                    root: live(app),
                    last: None,
                })
            }
        }
    }
}

/// What one key row edits: the winning assignment (re-found in the live text), or the target
/// file a new key goes to.
struct Row {
    /// The file an edit changes: the winner's, else the target.
    file: PathBuf,
    /// Where the winning assignment starts, per the preview's build.
    winner: Option<TextSize>,
    /// The section path `file`'s top level sits under (`None`: in a menu body).
    prefix: Option<Vec<String>>,
    /// The live parse of `file`.
    root: Option<Root>,
    /// The assignment in the live text: the winner re-found, or one just added.
    site: Option<KeySite>,
}

impl Row {
    fn new(
        app: &mut App,
        section: &str,
        field: &KeyField,
        kv: Option<&KeyValue>,
        target: &Path,
        files: &mut FrameFiles,
    ) -> Row {
        let winner = kv.and_then(|kv| kv.sources.last());
        let file = winner.map_or_else(|| target.to_path_buf(), |w| w.file.clone());
        let read = files.read(app, &file);
        let prefix = read.prefix.clone();
        let root = read.root.clone();
        let start = winner.map(|w| w.site_start);
        let site = root
            .as_ref()
            .zip(prefix.as_ref())
            .and_then(|(root, prefix)| {
                live_site(root, section, prefix, start, field.key, || {
                    read.last_site(section, field.key)
                })
            });
        Row {
            file,
            winner: winner.map(|w| w.site_start),
            prefix,
            root,
            site,
        }
    }

    fn key(&self, field: &KeyField) -> FieldKey {
        FieldKey {
            file: self.file.clone(),
            start: TextSize::default(),
            name: field.key,
        }
    }

    /// The key's state in the live text; `None` while the winner is not where the preview
    /// says (the text changed since it was read).
    fn state(&self, field: &KeyField) -> Option<FieldState> {
        match &self.site {
            Some(site) if site.value.is_none() => Some(FieldState::Expr(String::new())),
            Some(site) => Some(value_state(
                self.root.as_ref()?,
                site.value.as_ref(),
                &field.widget,
                field.default_word,
            )),
            None if self.winner.is_some() => None,
            None => Some(FieldState::Unset),
        }
    }
}

/// The form of `section`. `selected` is the selected assignment (file, start), if any: its row
/// is highlighted, and its group opened and scrolled to once.
pub(super) fn form(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    selected: Option<(PathBuf, TextSize)>,
) {
    ui.heading(section);
    let Some(keys) = app.preview.keys(section).cloned() else {
        ui.weak("Reading the project…");
        return;
    };
    let target = app
        .key_targets
        .get(section)
        .cloned()
        .unwrap_or_else(|| keys.target.clone());
    target_picker(app, ui, section, &target);
    ui.separator();
    let highlight = selected.and_then(|(file, start)| {
        keys.values
            .values()
            .find(|kv| {
                kv.sources
                    .iter()
                    .any(|s| s.site_start == start && same_file(&s.file, &file))
            })
            .map(|kv| kv.canonical.clone())
    });
    // Once per selected key, and only once the build knows the assignment (one just added is
    // revealed when the build catches up). Remembered by key, not by place: an edit above the
    // assignment moves it, and must not scroll back to it.
    let reveal = highlight.is_some() && app.inspector.key_revealed != highlight;
    if reveal {
        app.inspector.key_revealed.clone_from(&highlight);
    }
    let fields = key_fields(section);
    let mut files = FrameFiles::default();
    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for group in groups(fields) {
                let in_group = |f: &&KeyField| f.group == group;
                let any_set = fields
                    .iter()
                    .filter(in_group)
                    .any(|f| keys.values.contains_key(f.key));
                let open_now = reveal
                    && fields
                        .iter()
                        .filter(in_group)
                        .any(|f| highlight.as_deref() == Some(f.key));
                let label = format!("{group} group");
                ui.scope_builder(UiBuilder::new().accessibility_label(label), |ui| {
                    egui::CollapsingHeader::new(group)
                        .id_salt(("inspector_key_group", section, group))
                        .default_open(any_set)
                        .open(open_now.then_some(true))
                        .show(ui, |ui| {
                            for field in fields.iter().filter(in_group) {
                                let lit = highlight.as_deref() == Some(field.key);
                                let kv = keys.values.get(field.key);
                                let row = Row::new(app, section, field, kv, &target, &mut files);
                                let response = key_row(app, ui, section, field, kv, &row, lit);
                                if lit && reveal {
                                    response.scroll_to_me(Some(Align::Center));
                                }
                            }
                        });
                });
            }
        });
}

/// The catalog's groups, in display order.
fn groups(fields: &[KeyField]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for f in fields {
        if !out.contains(&f.group) {
            out.push(f.group);
        }
    }
    out
}

/// "New keys go to: [file ▾]": the reachable files not imported inside a section.
fn target_picker(app: &mut App, ui: &mut egui::Ui, section: &'static str, target: &Path) {
    let Some(ws) = app.ws.as_mut() else { return };
    let root = ws.root().to_path_buf();
    let files: Vec<PathBuf> = ws
        .files()
        .filter(|f| ws.is_reachable(f))
        .map(Path::to_path_buf)
        .collect();
    let files: Vec<PathBuf> = files
        .into_iter()
        .filter(|f| partial_prefix(ws, f, 0).is_some_and(|p| p.is_empty()))
        .collect();
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.label("New keys go to:");
        ui.name_inputs("new keys target", |ui| {
            ComboBox::from_id_salt(("inspector_key_target", section))
                .selected_text(relative(&root, target))
                .show_ui(ui, |ui| {
                    for f in &files {
                        if ui
                            .selectable_label(same_file(f, target), relative(&root, f))
                            .clicked()
                        {
                            picked = Some(f.clone());
                        }
                    }
                });
        });
    });
    if let Some(f) = picked {
        app.key_targets.insert(section, f);
    }
}

/// `file` relative to the project root, with `/` separators.
fn relative(root: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(root).unwrap_or(file);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// One key: its label, mode, widget and effective value, then where it is set.
fn key_row(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    field: &'static KeyField,
    kv: Option<&KeyValue>,
    row: &Row,
    highlighted: bool,
) -> egui::Response {
    let key = row.key(field);
    keep_draft(app, ui, &key, value_id(&key));
    let state = row.state(field);
    let prefer_expr = app.inspector.expr_mode.contains(&key);
    let mode = state.as_ref().map(|s| {
        app.inspector
            .drafts
            .get(&key)
            .map_or_else(|| mode_of(s, prefer_expr), |d| d.mode)
    });
    let shown = kv.map(|kv| {
        let current = kv
            .sources
            .last()
            .is_some_and(|w| app.row_is_current(&w.file, true));
        if current {
            Shown::Value(kv.value.clone())
        } else {
            Shown::Pending
        }
    });
    let mut frame = egui::Frame::new().inner_margin(2.0);
    if highlighted {
        frame = frame.fill(ui.visuals().selection.bg_fill.gamma_multiply(0.35));
    }
    let inner = ui.scope_builder(UiBuilder::new().accessibility_label(field.key), |ui| {
        frame
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(field.label);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        value_label(ui, shown);
                    });
                });
                // A slider with its box, or anything next to the extra "default" button, is too wide
                // to stay beside the mode buttons.
                let wide = field.default_word || matches!(field.widget, Widget::Number { .. });
                let own_line = mode
                    .is_some_and(|m| needs_own_line(m, field.widget) || (m == Mode::Value && wide));
                let go_on = ui
                    .horizontal_wrapped(|ui| {
                        let (Some(state), Some(mode)) = (&state, mode) else {
                            ui.weak("…")
                                .on_hover_text("waiting for the preview to catch up with the text");
                            return false;
                        };
                        if let Some(to) = mode_selector(ui, field, mode, state) {
                            switch(app, section, field, row, to, state);
                            return false;
                        }
                        if !own_line {
                            key_value(app, ui, section, field, row, mode, state);
                        }
                        true
                    })
                    .inner;
                if let (true, true, Some(state), Some(mode)) = (go_on, own_line, &state, mode) {
                    ui.horizontal_wrapped(|ui| {
                        key_value(app, ui, section, field, row, mode, state);
                    });
                }
                if let Some(kv) = kv {
                    sources_line(app, ui, &kv.sources);
                }
            })
            .response
    });
    ui.add_space(2.0);
    inner.inner
}

fn mode_of(state: &FieldState, prefer_expr: bool) -> Mode {
    match state {
        FieldState::Expr(_) | FieldState::Block(_) | FieldState::Bare => Mode::Expr,
        _ if prefer_expr => Mode::Expr,
        FieldState::Unset => Mode::Unset,
        FieldState::Literal(Literal::Default(_)) => Mode::Default,
        FieldState::Literal(_) => Mode::Value,
    }
}

/// `unset` / `default` / `value` / `ƒx`; the mode clicked, if it is another one.
fn mode_selector(
    ui: &mut egui::Ui,
    field: &KeyField,
    mode: Mode,
    state: &FieldState,
) -> Option<Mode> {
    let mut to = None;
    let mut option = |ui: &mut egui::Ui, m: Mode, text: &str, why_not: Option<&str>| {
        let r = ui.add_enabled(why_not.is_none(), Button::selectable(mode == m, text));
        let r = match why_not {
            Some(why) => r.on_disabled_hover_text(why),
            None => r,
        };
        if r.clicked() && mode != m {
            to = Some(m);
        }
    };
    option(ui, Mode::Unset, "unset", None);
    if field.default_word {
        option(ui, Mode::Default, "default", None);
    }
    if !matches!(field.widget, Widget::ExprOnly) {
        let why = (mode == Mode::Expr && matches!(state, FieldState::Expr(_)))
            .then_some("this expression can't be shown as a value");
        option(ui, Mode::Value, "value", why);
    }
    option(ui, Mode::Expr, "ƒx", None);
    to
}

/// Switches a key's mode: `unset` and `default` write at once, `value` writes the widget's
/// default unless the key already holds a value, `ƒx` writes nothing until edited.
fn switch(
    app: &mut App,
    section: &'static str,
    field: &'static KeyField,
    row: &Row,
    to: Mode,
    state: &FieldState,
) {
    let key = row.key(field);
    app.inspector.drafts.remove(&key);
    if to == Mode::Expr {
        app.inspector.expr_mode.insert(key);
        return;
    }
    app.inspector.expr_mode.remove(&key);
    let new = match to {
        Mode::Unset => FieldState::Unset,
        Mode::Default => FieldState::Literal(Literal::Default("default".into())),
        Mode::Value => match state {
            FieldState::Literal(l) if !matches!(l, Literal::Default(_)) => return,
            _ => match default_literal(field) {
                Some(lit) => FieldState::Literal(lit),
                None => return,
            },
        },
        _ => return,
    };
    commit(app, section, field, row, EditKind::Other, |_| Some(new));
}

/// What switching a key to `value` writes.
fn default_literal(field: &KeyField) -> Option<Literal> {
    const BLACK: &str = "#000000";
    Some(match field.widget {
        Widget::Text | Widget::Image => Literal::Text(String::new()),
        Widget::Number { min, .. } => Literal::Number(min.unwrap_or(0.0).max(0.0)),
        Widget::Bool => Literal::Bool(true, BoolStyle::Word),
        Widget::Choice(members) | Widget::ChoiceOrInt(members) => Literal::Choice(
            (*members.first()?).to_string(),
            nss_model::form::ChoiceStyle::Ident,
        ),
        Widget::Color => Literal::Color(BLACK.into()),
        Widget::Sides => Literal::Sides(vec![0.0]),
        Widget::ColorList(n) => Literal::Colors(vec![BLACK.into(); usize::from(n)]),
        Widget::Gradient => Literal::Stops(vec![
            Stop {
                offset: 0.0,
                color: BLACK.into(),
                opacity: None,
            },
            Stop {
                offset: 1.0,
                color: "#ffffff".into(),
                opacity: None,
            },
        ]),
        Widget::TypeList | Widget::ExprOnly => return None,
    })
}

/// The key's value in `mode`: its widget, and for an image the picker.
fn key_value(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    field: &'static KeyField,
    row: &Row,
    mode: Mode,
    state: &FieldState,
) {
    let key = row.key(field);
    match mode {
        Mode::Value => {
            let change =
                widgets::value_widget(app, ui, field.key, field.widget, &key, state, Numbers::Live);
            if let Some(c) = change {
                commit(app, section, field, row, c.kind, c.new);
            }
        }
        Mode::Expr => expr_field(app, ui, section, field, row, state),
        _ => {}
    }
    if field.widget == Widget::Image {
        let current = row
            .site
            .as_ref()
            .and_then(|s| s.value.as_ref())
            .map(|v| v.text().to_string())
            .unwrap_or_default();
        if let Some(choice) = widgets::image_picker(app, ui, &key, &current) {
            let change = widgets::picked(current, choice);
            commit(app, section, field, row, change.kind, change.new);
        }
    }
}

/// The ƒx field of a key: committed on every change, except while empty.
fn expr_field(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    field: &'static KeyField,
    row: &Row,
    state: &FieldState,
) {
    let value = row.site.as_ref().and_then(|s| s.value.clone());
    let current = match state {
        FieldState::Expr(t) => t.clone(),
        _ => value
            .as_ref()
            .map(|v| v.text().to_string())
            .unwrap_or_default(),
    };
    if current.contains('\n') {
        // A multi-line expression is edited in the text.
        if let Some(v) = &value {
            read_only_value(app, ui, &row.file, &current, v.text_range());
        }
        return;
    }
    let key = row.key(field);
    let label = format!("{} value", field.key);
    let after = if field.widget == Widget::Image {
        widgets::AFTER_IMAGE
    } else {
        0.0
    };
    if let Some(text) = widgets::expr_edit(app, ui, &key, &label, current, after)
        && !text.trim().is_empty()
    {
        // What is typed as ƒx stays ƒx, even when it reads back as a literal.
        app.inspector.expr_mode.insert(key);
        commit(app, section, field, row, EditKind::Typing, |_| {
            Some(FieldState::Expr(text))
        });
    }
}

/// Makes the key hold what `new` plans on the live parse of the row's file: the winning
/// assignment, re-found there (see `live_site`), is rewritten in place; with none the key is
/// added. A winner that can't be found is left alone (`FILE_CHANGED`).
fn commit(
    app: &mut App,
    section: &'static str,
    field: &'static KeyField,
    row: &Row,
    kind: EditKind,
    new: impl FnOnce(&Root) -> Option<FieldState>,
) {
    let Some(prefix) = row.prefix.clone() else {
        app.status_note = Some(FILE_CHANGED.into());
        return;
    };
    if row.winner.is_none() && !prefix.is_empty() {
        app.status_error = Some(format!(
            "Could not add {}: new keys can't go into a file imported inside a section; \
             choose another file under \"New keys go to\"",
            field.key
        ));
        return;
    }
    let key = row.key(field);
    if kind == EditKind::Typing {
        app.typing_into(&row.file, value_id(&key));
    }
    let winner = row.winner;
    let mut moved = false;
    let result = app.edit_file(&row.file, kind, |root| {
        let site = live_site(root, section, &prefix, winner, field.key, || {
            added_site(root, section, field.key)
        });
        if winner.is_some() && site.is_none() {
            moved = true;
            return Vec::new();
        }
        match new(root) {
            Some(new) => key_edits(root, section, field, site.as_ref(), &new),
            None => Vec::new(),
        }
    });
    if moved {
        app.status_note = Some(FILE_CHANGED.into());
        return;
    }
    match result {
        Ok(()) => draft_written(app, &key),
        Err(e) => app.status_error = Some(format!("Could not change {}: {e}", field.key)),
    }
}

/// "imports/theme.nss:7", and when it overrides others, "overrides themes/…:5": each a link
/// that selects its assignment.
fn sources_line(app: &mut App, ui: &mut egui::Ui, sources: &[KeySource]) {
    let Some((winner, overridden)) = sources.split_last() else {
        return;
    };
    ui.horizontal_wrapped(|ui| {
        // A link moves to the next line whole, never split across two.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        source_link(app, ui, winner);
        if !overridden.is_empty() {
            ui.weak("overrides");
            for s in overridden.iter().rev() {
                source_link(app, ui, s);
            }
        }
    });
}

fn source_link(app: &mut App, ui: &mut egui::Ui, source: &KeySource) {
    let Some(ws) = app.ws.as_ref() else { return };
    let line = ws
        .refreshed_text(&source.file)
        .and_then(|t| t.get(..usize::from(source.site_start)))
        .map(|before| before.matches('\n').count() + 1);
    let mut text = relative(ws.root(), &source.file);
    if let Some(line) = line {
        text = format!("{text}:{line}");
    }
    if ui.link(text).clicked() {
        app.click_row(
            Selection {
                file: source.file.clone(),
                range: source.range,
            },
            true,
        );
    }
}
