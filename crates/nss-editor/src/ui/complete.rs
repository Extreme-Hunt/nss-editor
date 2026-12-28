//! The completion list at the caret, in the code editor and the inspector's ƒx fields.
//!
//! The keyboard focus stays in the text field. While the list is up it takes Up, Down, Enter,
//! Tab and Esc before the field sees them; otherwise it takes none. What is offered is
//! `nss_model::complete`'s; it is asked again only when the text or the caret changes.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui::accesskit::{self, Role};
use eframe::egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat, TextWrapping};
use eframe::egui::text_edit::TextEditOutput;
use eframe::egui::{
    self, Area, Event, EventFilter, FontId, Id, Key, LayerId, Modifiers, Order, Rect, ScrollArea,
    Sense, SurrenderFocusOn, TextStyle, WidgetInfo, pos2, vec2,
};
use nss_model::complete::{Candidate, Completion, Names, Owner, complete, complete_value};
use nss_model::edit::TextEdit;
use nss_model::{AstNode, ImageDecl, VarDecl};
use rowan::{TextRange, TextSize};

use crate::app::App;
use crate::document::EditKind;
use crate::highlight::{byte_to_char, char_to_byte};
use crate::ui::direction::by_direction;

/// The list's width, and the most rows it shows at once.
const WIDTH: f32 = 340.0;
const ROWS: usize = 9;
/// How many letters of a word open the list.
const LETTERS: usize = 2;
/// Space between the list and the caret's line, and the window's edges.
const GAP: f32 = 2.0;
const EDGE: f32 = 4.0;

#[derive(Default)]
pub(crate) struct Completer {
    list: Option<List>,
    /// Ctrl+Space was pressed in this field.
    asked: Option<Id>,
    /// The caret it was asked at is being scrolled into view.
    revealing: bool,
    /// The word (field, start) whose list was closed with Esc: it stays closed for it.
    dismissed: Option<(Id, usize)>,
    /// What clicks do to the focus, while a click on the list must not take it away.
    surrender: Option<SurrenderFocusOn>,
    /// A field accepted something: what is typed next is another undo step.
    end_typing: bool,
    /// The variables and images each file declares, at a version of its document.
    declared: HashMap<PathBuf, (u64, Vec<String>, Vec<String>)>,
}

/// The list, for the text and caret it was made for.
struct List {
    field: Id,
    text: String,
    caret: usize,
    completion: Completion,
    selected: usize,
    /// How many passes drew it. The first may be invisible: egui measures it then.
    drawn: usize,
    /// The frame that drew it last.
    frame: u64,
    /// Bring the selected row into view.
    reveal: bool,
    clicked: Option<usize>,
}

impl List {
    /// The user has had it before their eyes.
    fn seen(&self) -> bool {
        self.drawn > 1
    }

    fn layer(&self) -> LayerId {
        LayerId::new(Order::Foreground, self.field.with("completion"))
    }

    fn insert(&self, i: usize) -> Option<&str> {
        self.completion.candidates.get(i).map(|c| c.insert.as_str())
    }
}

/// Takes the presses of `key` without modifiers; how many there were.
fn presses(i: &mut egui::InputState, key: Key) -> usize {
    let before = i.events.len();
    i.events.retain(|e| {
        !matches!(e, Event::Key { key: k, modifiers, pressed: true, .. }
            if *k == key && modifiers.is_none())
    });
    before - i.events.len()
}

impl Completer {
    /// Whether the list is up.
    pub(crate) fn is_open(&self, ctx: &egui::Context) -> bool {
        // Its field may be gone.
        let now = ctx.cumulative_frame_nr();
        self.list.as_ref().is_some_and(|l| l.frame + 1 >= now)
    }

    /// Call right before `field`, which shows `text`, is drawn: takes the list's keys. What to
    /// replace, and by what, when a candidate was accepted.
    fn before(&mut self, ui: &egui::Ui, field: Id, text: &str) -> Option<(Range<usize>, String)> {
        if ui.memory(|m| m.has_focus(field)) {
            let ctrl_space = Modifiers::CTRL;
            if ui.input_mut(|i| i.consume_key(ctrl_space, Key::Space)) {
                self.asked = Some(field);
            }
        }
        let list = self.list.as_mut().filter(|l| l.field == field)?;
        if list.text != text {
            self.list = None;
            return None;
        }
        let on_list = ui
            .ctx()
            .pointer_interact_pos()
            .and_then(|pos| ui.ctx().layer_id_at(pos))
            == Some(list.layer());
        if on_list {
            self.surrender = Some(ui.ctx().options_mut(|o| {
                let on = &mut o.input_options.surrender_focus_on;
                std::mem::replace(on, SurrenderFocusOn::Never)
            }));
        }
        if ui.input_mut(|i| presses(i, Key::Escape)) > 0 {
            self.dismissed = Some((field, list.completion.range.start));
            self.list = None;
            return None;
        }
        let mut accepted = list.clicked.take();
        // Something typed in this very frame comes first; the list is not about it yet.
        let typing = ui.input(|i| {
            let typed = |e: &Event| matches!(e, Event::Text(_) | Event::Paste(_));
            i.events.iter().any(typed)
        });
        if list.seen() && !typing {
            let n = list.completion.candidates.len();
            let (down, up) =
                ui.input_mut(|i| (presses(i, Key::ArrowDown), presses(i, Key::ArrowUp)));
            if down != up {
                list.selected = (list.selected + down + n - up % n) % n;
                list.reveal = true;
            }
            // The word is written out already: Enter is a line break, as without a list.
            let written = list.insert(list.selected) == text.get(list.completion.range.clone());
            let enter = !written && ui.input_mut(|i| presses(i, Key::Enter)) > 0;
            if written && ui.input(|i| i.key_pressed(Key::Enter)) {
                self.list = None;
                return None;
            }
            if enter || ui.input_mut(|i| presses(i, Key::Tab)) > 0 {
                accepted = Some(list.selected);
            }
        }
        let insert = list.insert(accepted?)?.to_string();
        let range = list.completion.range.clone();
        self.list = None;
        Some((range, insert))
    }

    /// The variables and images that `active` and the files Shell loads declare.
    fn names(&mut self, app: &mut App, active: Option<&Path>) -> (Vec<String>, Vec<String>) {
        let (mut variables, mut images) = (Vec::new(), Vec::new());
        let Some(ws) = app.ws.as_mut() else {
            return (variables, images);
        };
        let files: Vec<PathBuf> = ws
            .files()
            .filter(|f| Some(*f) == active || ws.is_reachable(f))
            .map(Path::to_path_buf)
            .collect();
        self.declared.retain(|f, _| files.contains(f));
        for file in files {
            let Some(doc) = ws.doc_mut(&file) else {
                continue;
            };
            let version = doc.version();
            if self.declared.get(&file).is_none_or(|(v, ..)| *v != version) {
                let (mut vars, mut names) = (Vec::new(), Vec::new());
                for node in doc.parsed().root.syntax().descendants() {
                    if let Some(v) = VarDecl::cast(node.clone()) {
                        vars.push(v.name());
                    } else if let Some(i) = ImageDecl::cast(node) {
                        names.extend(i.names());
                    }
                }
                self.declared.insert(file.clone(), (version, vars, names));
            }
            if let Some((_, vars, names)) = self.declared.get(&file) {
                variables.extend(vars.iter().cloned());
                images.extend(names.iter().cloned());
            }
        }
        for names in [&mut variables, &mut images] {
            names.sort_by_key(|n| n.to_lowercase());
            names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        }
        (variables, images)
    }
}

/// A text field as it was just drawn.
struct Field<'a> {
    id: Id,
    /// The file it writes to.
    file: &'a Path,
    /// `None`: it is the file's own text.
    owner: Option<Owner<'a>>,
    text: &'a str,
    /// The caret as a byte offset, while the field has the focus and nothing is selected.
    caret: Option<usize>,
    /// The user changed the text in this frame.
    changed: bool,
    output: &'a TextEditOutput,
    /// What is visible of it.
    clip: Rect,
}

impl Field<'_> {
    /// Where the byte `at` of the text is on the screen.
    fn rect_at(&self, at: usize) -> Rect {
        let cursor = CCursor::new(byte_to_char(self.text, at));
        let rect = self.output.galley.pos_from_cursor(cursor);
        rect.translate(self.output.galley_pos.to_vec2())
    }

    /// Whether what was typed in this frame opens the list.
    fn opens(&self, ui: &egui::Ui) -> bool {
        let Some(before) = self.caret.map(|c| &self.text[..c]) else {
            return false;
        };
        let last = before.chars().next_back();
        let typed = self.changed
            && ui.input(|i| {
                let ends_here =
                    |e: &Event| matches!(e, Event::Text(t) if t.chars().next_back() == last);
                last.is_some() && i.events.iter().any(ends_here)
            });
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        typed
            && (matches!(last, Some('.' | '$' | '@'))
                || before.chars().rev().take_while(|c| word(*c)).count() >= LETTERS)
    }
}

/// Before the editor of `path` is drawn: accepts what was chosen in its list, as one undo step.
pub(crate) fn accept_in_editor(app: &mut App, ui: &egui::Ui, path: &Path, id: Id, now: Instant) {
    let Some(doc) = app.ws.as_ref().and_then(|ws| ws.doc(path)) else {
        return;
    };
    let Some((range, insert)) = app.complete.before(ui, id, doc.text()) else {
        return;
    };
    let [Ok(start), Ok(end)] = [range.start, range.end].map(TextSize::try_from) else {
        return;
    };
    let caret = range.start + insert.len();
    let edit = TextEdit {
        range: TextRange::new(start, end),
        insert,
    };
    match app.apply_planned(path, &[edit], EditKind::Other, now) {
        Ok(()) => app.cursor_fix = Some((path.to_path_buf(), caret)),
        Err(e) => app.status_error = Some(e.to_string()),
    }
}

/// After the editor of `path` was drawn as `output`: opens, updates and shows its list.
/// `caret` is the selection while the editor has the focus.
pub(crate) fn show_in_editor(
    app: &mut App,
    ui: &egui::Ui,
    path: &Path,
    output: &TextEditOutput,
    caret: Option<CCursorRange>,
    clip: Rect,
) {
    let Some(doc) = app.ws.as_ref().and_then(|ws| ws.doc(path)) else {
        return;
    };
    // Copied only while there is something to look at.
    let id = output.response.id;
    let busy = output.response.changed() || app.complete.concerns(id);
    let text = if busy {
        doc.text().to_string()
    } else {
        String::new()
    };
    show(
        app,
        ui,
        Field {
            id,
            file: path,
            owner: None,
            caret: caret
                .filter(|r| busy && r.is_empty())
                .map(|r| char_to_byte(&text, r.primary.index.0)),
            text: &text,
            changed: output.response.changed(),
            output,
            clip,
        },
    );
}

/// Before the ƒx field `id` with the draft `text` is drawn: puts in what was chosen in its
/// list; whether something was. The caller writes the text like one that was typed.
pub(crate) fn accept_in_field(app: &mut App, ui: &egui::Ui, id: Id, text: &mut String) -> bool {
    if ui.memory(|m| m.has_focus(id)) && std::mem::take(&mut app.complete.end_typing) {
        app.end_typing();
    }
    let Some((range, insert)) = app.complete.before(ui, id, text) else {
        return false;
    };
    let caret = range.start + insert.len();
    text.replace_range(range, &insert);
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let cursor = CCursor::new(byte_to_char(text, caret));
    state.cursor.set_char_range(Some(CCursorRange::one(cursor)));
    state.store(ui.ctx(), id);
    // Its own undo step: not one with what was typed before, nor with what comes.
    app.end_typing();
    app.complete.end_typing = true;
    true
}

/// After a ƒx field of `owner`'s value in `file` was drawn as `output`: opens, updates and
/// shows its list.
pub(crate) fn show_in_field(
    app: &mut App,
    ui: &egui::Ui,
    file: &Path,
    owner: Owner,
    output: &TextEditOutput,
    text: &str,
) {
    show(
        app,
        ui,
        Field {
            id: output.response.id,
            file,
            owner: Some(owner),
            text,
            caret: output
                .cursor_range
                .filter(CCursorRange::is_empty)
                .map(|r| char_to_byte(text, r.primary.index.0)),
            changed: output.response.changed(),
            output,
            clip: ui.clip_rect(),
        },
    );
}

impl Completer {
    /// Whether there is anything to do for `field` when it did not change.
    pub(crate) fn concerns(&self, field: Id) -> bool {
        self.asked == Some(field)
            || self.surrender.is_some()
            || self.list.as_ref().is_some_and(|l| l.field == field)
    }
}

fn show(app: &mut App, ui: &egui::Ui, field: Field) {
    // Out of the app meanwhile, whose documents it reads.
    let mut completer = std::mem::take(&mut app.complete);
    if let Some(on) = completer.surrender.take() {
        ui.ctx()
            .options_mut(|o| o.input_options.surrender_focus_on = on);
    }
    if !completer.reveals(app, ui, &field) {
        completer.update(app, ui, &field);
        completer.draw(ui, &field);
    }
    app.complete = completer;
}

impl Completer {
    /// The list is wanted in the editor, but its caret is out of sight (asked for after
    /// scrolling away, or a panel grew over it): scrolls there first. Whether that is still
    /// going on; anything the user does ends the wait.
    fn reveals(&mut self, app: &mut App, ui: &egui::Ui, field: &Field) -> bool {
        let asked = self.asked == Some(field.id);
        let open = self.list.as_ref().is_some_and(|l| l.field == field.id);
        let hidden = |at: usize| {
            let y = field.rect_at(at).center().y;
            !field.clip.y_range().contains(y)
        };
        let caret = field
            .caret
            .filter(|at| field.owner.is_none() && (asked || open) && hidden(*at));
        let acts = |e: &Event| {
            matches!(
                e,
                Event::Key { pressed: true, .. }
                    | Event::Text(_)
                    | Event::MouseWheel { .. }
                    | Event::PointerButton { .. }
            )
        };
        // Scrolling away is the user's way out of the list.
        let (acts, scrolls) = ui.input(|i| {
            let scrolls = i.smooth_scroll_delta() != egui::Vec2::ZERO || i.pointer.any_down();
            (i.events.iter().any(acts), scrolls)
        });
        let ends = if self.revealing {
            acts
        } else {
            !asked && scrolls
        };
        let Some(caret) = caret.filter(|_| !ends) else {
            self.revealing = false;
            return false;
        };
        if !self.revealing {
            self.revealing = true;
            app.pending_cursor = Some((field.file.to_path_buf(), caret));
            ui.ctx().request_repaint();
        }
        if let Some(list) = &mut self.list {
            list.drawn = 0;
        }
        true
    }

    /// Opens, updates or closes the list after `field` was drawn.
    fn update(&mut self, app: &mut App, ui: &egui::Ui, field: &Field) {
        let asked = self.asked.take_if(|id| *id == field.id).is_some();
        let old = self.list.take_if(|l| l.field == field.id);
        let focused = ui.memory(|m| m.has_focus(field.id));
        let Some(caret) = field.caret.filter(|_| focused) else {
            return;
        };
        // Another word may start where the dismissed one did.
        if field.changed {
            let goes_on = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
            self.dismissed.take_if(|(id, start)| {
                let word = field.text.get(*start..caret);
                *id == field.id && word.is_none_or(|w| w.is_empty() || !w.chars().all(goes_on))
            });
        }
        let opens = asked || field.opens(ui);
        if !opens {
            match &old {
                None => return,
                Some(l) if l.text == field.text && l.caret == caret => {
                    self.list = old;
                    return;
                }
                // Changed by something else than typing.
                Some(l) if l.text != field.text && !field.changed => return,
                Some(_) => {}
            }
        }
        let (variables, images) = self.names(app, Some(field.file));
        let names = Names {
            variables: &variables,
            images: &images,
            builtins: nss_eval::builtin_names(),
        };
        let found = match field.owner {
            None => complete(field.text, caret, &names),
            Some(owner) => complete_value(owner, field.text, caret, &names),
        };
        let Some(completion) = found else { return };
        let start = completion.range.start;
        if !opens {
            // The caret left the word, or nothing of it is left.
            let same = old
                .as_ref()
                .is_some_and(|l| l.completion.range.start == start);
            if !same || caret == start {
                return;
            }
        }
        if !asked {
            if self.dismissed == Some((field.id, start)) {
                return;
            }
            // Nothing to add to what is written.
            if let [only] = completion.candidates.as_slice()
                && only.insert == field.text[completion.range.clone()]
            {
                return;
            }
        }
        self.dismissed = None;
        self.list = Some(List {
            field: field.id,
            text: field.text.to_string(),
            caret,
            completion,
            selected: 0,
            drawn: old.map_or(0, |l| l.drawn),
            frame: 0,
            reveal: true,
            clicked: None,
        });
    }

    fn draw(&mut self, ui: &egui::Ui, field: &Field) {
        let Some(list) = self.list.as_mut().filter(|l| l.field == field.id) else {
            return;
        };
        let line = field.rect_at(list.caret);
        // Out of sight, the list would point at nothing.
        if !field.clip.y_range().contains(line.center().y) {
            self.list = None;
            return;
        }
        let ctx = ui.ctx();
        let frame = egui::Frame::popup(ui.style());
        let margin = frame.total_margin().sum();
        let font = TextStyle::Monospace.resolve(ui.style());
        let row = ui.fonts_mut(|f| f.row_height(&font)) + 4.0;
        let screen = ctx.content_rect().shrink(EDGE);
        let wanted = row * list.completion.candidates.len().min(ROWS) as f32 + margin.y;
        // Below the line, or above it where there is more room.
        let (above, below) = (line.min.y - screen.min.y, screen.max.y - line.max.y);
        let up = below < wanted + GAP && above > below;
        let height = wanted
            .min(if up { above } else { below } - GAP)
            .max(row + margin.y);
        let width = (WIDTH + margin.x).min(screen.width());
        let x = field.rect_at(list.completion.range.start).min.x;
        let pos = pos2(
            x.min(screen.max.x - width).max(screen.min.x),
            if up {
                line.min.y - GAP - height
            } else {
                line.max.y + GAP
            },
        );
        let area = Area::new(list.layer().id)
            .order(Order::Foreground)
            .fixed_pos(pos)
            .constrain(false)
            .fade_in(false)
            .default_size(vec2(width, height))
            .accessible_name("Completions")
            .role(Role::ListBox);
        let mut active = None;
        let mut list_id = field.id;
        let shown = area.show(ctx, |ui| {
            list_id = ui.unique_id();
            frame.show(ui, |ui| {
                ui.set_width(width - margin.x);
                ui.spacing_mut().item_spacing.y = 0.0;
                ScrollArea::vertical()
                    .id_salt("completions")
                    .max_height(height - margin.y)
                    .min_scrolled_height(height - margin.y)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (i, c) in list.completion.candidates.iter().enumerate() {
                            let selected = i == list.selected;
                            let r = candidate_row(ui, c, selected, row, &font);
                            if selected {
                                active = Some(r.id);
                                if std::mem::take(&mut list.reveal) {
                                    ui.scroll_to_rect(r.rect, None);
                                }
                            }
                            if r.clicked() {
                                list.clicked = Some(i);
                            }
                        }
                    });
            });
        });
        ctx.accesskit_node_builder(list_id, |n| {
            let r = shown.response.rect;
            n.set_bounds(accesskit::Rect {
                x0: r.min.x.into(),
                y0: r.min.y.into(),
                x1: r.max.x.into(),
                y1: r.max.y.into(),
            });
        });
        // The field stays focused; assistive technology follows the selected row.
        if let Some(active) = active {
            ctx.accesskit_node_builder(field.id, |n| {
                n.set_active_descendant(active.accesskit_id());
            });
        }
        // Esc closes the list and leaves the focus where it is.
        let filter = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        };
        ctx.memory_mut(|m| m.set_focus_lock_filter(field.id, filter));
        list.drawn += 1;
        list.frame = ctx.cumulative_frame_nr();
        if !list.seen() || list.clicked.is_some() {
            ctx.request_repaint();
        }
    }
}

/// One row: what is written, and what it is at the right. It never takes the focus.
fn candidate_row(
    ui: &mut egui::Ui,
    c: &Candidate,
    selected: bool,
    height: f32,
    font: &FontId,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::CLICK);
    response.widget_info(|| {
        let name = match c.detail.as_str() {
            "" => c.label.clone(),
            detail => format!("{}, {detail}", c.label),
        };
        WidgetInfo::selected(Role::ListBoxOption, true, selected, name)
    });
    // egui says it as "pressed", which is for buttons.
    ui.ctx().accesskit_node_builder(response.id, |n| {
        n.clear_toggled();
        n.set_selected(selected);
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let v = ui.visuals();
    let (fill, text, weak) = if selected {
        let on = v.selection.stroke.color;
        (Some(v.selection.bg_fill), on, on)
    } else {
        let hover = response.hovered().then_some(v.widgets.hovered.weak_bg_fill);
        (hover, v.text_color(), v.weak_text_color())
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, 2.0, fill);
    }
    if selected {
        // The fill alone is too faint to see.
        let line = ui.visuals().widgets.inactive.bg_stroke;
        ui.painter()
            .rect_stroke(rect, 2.0, line, egui::StrokeKind::Inside);
    }
    let layout = |text: &str, font: FontId, color, max_width: f32| {
        let format = TextFormat {
            font_id: font,
            color,
            ..Default::default()
        };
        let mut job = LayoutJob::single_section(text.to_string(), format);
        job.wrap = TextWrapping::truncate_at_width(max_width);
        ui.fonts_mut(|f| f.layout_job(by_direction(job)))
    };
    let inner = rect.shrink2(vec2(6.0, 0.0));
    let label = layout(&c.label, font.clone(), text, inner.width());
    let room = inner.width() - label.size().x - 12.0;
    let y = |g: &egui::Galley| rect.center().y - g.size().y / 2.0;
    if room > 24.0 && !c.detail.is_empty() {
        let small = TextStyle::Small.resolve(ui.style());
        let detail = layout(&c.detail, small, weak, room);
        let at = pos2(inner.max.x - detail.size().x, y(&detail));
        ui.painter().galley(at, detail, weak);
    }
    let at = pos2(inner.min.x, y(&label));
    ui.painter().galley(at, label, text);
    response
}
