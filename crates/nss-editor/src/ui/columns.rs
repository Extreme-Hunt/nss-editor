//! The Menu tab: the right-click menu as a column, and each submenu that is open beside it, as
//! File Explorer's or a phone's settings do. A narrow window has room for the last one only.
//!
//! The rows are what the simulated menu shows, Windows' own entries included, and what it leaves
//! out, muted, at its place. A shown row is dragged as in the preview, any other as in the text.

use std::sync::Arc;

use eframe::egui::accesskit::{Action, Role};
use eframe::egui::text::LayoutJob;
use eframe::egui::{
    self, Align, Color32, EventFilter, FontId, FontSelection, Galley, Id, Key, Layout, Modifiers,
    Pos2, Rangef, Rect, ScrollArea, Sense, Shape, Stroke, TextStyle, UiBuilder, Vec2, WidgetInfo,
    pos2, vec2,
};
use nss_model::Entry;
use nss_model::locate::entry_starting_at;
use nss_model::templates::NewEntry;
use nss_preview::columns::{Row, RowKey};
use nss_preview::{Dragged, NodeKind, SourceRef};

use crate::app::{App, Selection, Tab};
use crate::drop::{DragFrom, DragPayload, SlotPlace, preview_slot, system_item};
use crate::preview_cache::node_at;
use crate::preview_state::ShownTitle;
use crate::ui::direction::{cut, fit, short, shown};
use crate::ui::inspector::WindowsAction;
use crate::ui::preview::paint_icon_on;
use crate::ui::style::{self, Palette, palette, subheading};
use crate::ui::top_bar::flat;
use crate::ui::{
    DropMark, MenuOf, drag_payload, drop_feedback, file_name, focus_ring, inspector, row_menu,
    row_menu_entries,
};

const MIN_WIDTH: f32 = 236.0;
const MAX_WIDTH: f32 = 300.0;
const HEADING: f32 = 52.0;
const ROW: f32 = 38.0;
const LINE: f32 = 11.0;
/// From the edge of a column to what is behind a row, and to its icon and marks.
const INSET: f32 = 8.0;
const MARGIN: f32 = 18.0;
const ICON: f32 = 16.0;
const GAP: f32 = 10.0;

pub(crate) const ROOT_NAME: &str = "Right-click menu";

/// The kinds a column's Add offers: what a menu shows.
pub(crate) const KINDS: [(NewEntry, &str); 3] = [
    (NewEntry::Item, "Entry"),
    (NewEntry::Menu, "Submenu"),
    (NewEntry::Separator, "Separator"),
];

/// The widget of the row `key` is, also after a build that moved it in its column.
pub(crate) fn row_id(key: &RowKey) -> Id {
    Id::unique(("nss-column-row", key))
}

/// What was asked for in a frame; done after the columns were drawn.
enum Act {
    /// `open`: also the column of a submenu; `details`: also in a narrow window; `title`: its
    /// title, or another field, gets the focus.
    Select {
        depth: usize,
        row: Row,
        open: bool,
        focus: bool,
        details: bool,
        title: bool,
    },
    Add {
        depth: usize,
        kind: NewEntry,
    },
    Back,
    Details,
    Menu(Selection, crate::ui::RowAction),
    Windows(RowKey, WindowsAction),
    /// The menu of this row needs to know what can be done to it.
    LookAt(RowKey),
    Drag(Dragged, DragFrom),
}

/// A drop slot under the pointer.
type Slot = (nss_preview::DropTarget, DropMark);

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let mut acts = Vec::new();
    let mut slot = None;
    let payload = drag_payload(ui.ctx());
    let narrow = app.columns.narrow;
    let last = app.column_path.len();
    let label = UiBuilder::new().accessibility_label("Columns");
    ui.scope_builder(label, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if narrow {
            let size = ui.available_size();
            let drag = payload.as_deref();
            slot = Column::new(app, last, size, drag).show(app, ui, &mut acts);
            return;
        }
        let strip = ScrollArea::horizontal().id_salt("columns");
        strip.auto_shrink(false).show(ui, |ui| {
            let room = ui.available_size();
            let width = (room.x / (last + 1) as f32).clamp(MIN_WIDTH, MAX_WIDTH);
            ui.horizontal_top(|ui| {
                for depth in 0..=last {
                    let size = vec2(width.floor(), room.y);
                    let column = Column::new(app, depth, size, payload.as_deref());
                    slot = column.show(app, ui, &mut acts).or(slot.take());
                }
            });
        });
    });
    app.columns.reveal_row = None;
    app.columns.reveal_column = false;
    for act in acts {
        run(app, ui.ctx(), act);
        ui.ctx().request_repaint();
    }
    if let (Some(payload), Some((target, mark))) = (payload, slot) {
        drop_feedback(app, ui, &payload, target, mark);
    }
}

/// The details in place of the column or of the preview, in a narrow window.
pub(crate) fn show_details(app: &mut App, ui: &mut egui::Ui) {
    let name = match app.tab() {
        Tab::Preview => Tab::Preview.name().to_string(),
        Tab::Rules => app.list.kind.name().to_string(),
        _ => menu_name(app, app.column_path.len()),
    };
    if back_button(ui, &name).clicked() {
        app.back_to_row(ui.ctx());
    }
    inspector::details(app, ui);
}

fn run(app: &mut App, ctx: &egui::Context, act: Act) {
    match act {
        Act::Select {
            depth,
            row,
            open,
            focus,
            details,
            title,
        } => {
            let list = app.column_path[..depth.min(app.column_path.len())].to_vec();
            // The keyboard goes on over rows that can't be selected, too.
            let selected = app.select_row(&list, &row, open);
            if details {
                app.columns.open_details(selected, title);
            } else {
                (app.columns.details, app.columns.to_fields) = (false, false);
            }
            if let Some(key) = row.key.as_ref().filter(|_| focus) {
                ctx.memory_mut(|m| m.request_focus(row_id(key)));
            }
        }
        Act::Add { depth, kind } => app.add_to_column(depth, kind),
        Act::Back => {
            let Some(depth) = app.column_path.len().checked_sub(1) else {
                return;
            };
            if let Some(row) = app.preview.row(&app.column_path[depth]).cloned() {
                run(app, ctx, Act::select(depth, row));
            }
        }
        Act::Details => {
            let row = app.column_path.last().and_then(|key| app.preview.row(key));
            if let Some(row) = row.cloned() {
                let details = Act::Select {
                    depth: app.column_path.len() - 1,
                    row,
                    open: true,
                    focus: false,
                    details: true,
                    title: false,
                };
                run(app, ctx, details);
            }
        }
        Act::Menu(sel, action) => app.run_row_action(ctx, sel, action),
        Act::Windows(key, action) => {
            // What Rename it and Move it ask is there.
            let asks = matches!(action, WindowsAction::Rename | WindowsAction::Move);
            app.columns.details |= asks;
            inspector::start_windows(app, &key, action);
        }
        Act::LookAt(key) => inspector::look_at(app, &key),
        Act::Drag(dragged, from) => app.start_drag(ctx, dragged, from),
    }
}

impl Act {
    /// Goes to `row` with the keyboard; no column opens for it in a narrow window.
    fn select(depth: usize, row: Row) -> Act {
        Act::Select {
            depth,
            row,
            open: false,
            focus: true,
            details: false,
            title: false,
        }
    }
}

/// The name of the menu whose column is number `depth`.
fn menu_name(app: &App, depth: usize) -> String {
    let menu = depth.checked_sub(1).and_then(|d| app.column_path.get(d));
    let row = menu.and_then(|key| app.preview.row(key));
    row.map_or_else(|| ROOT_NAME.to_string(), |r| r.title.clone())
}

pub(crate) fn named(button: egui::Response, name: String) -> egui::Response {
    button.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
    button
}

pub(crate) fn back_button(ui: &mut egui::Ui, menu: &str) -> egui::Response {
    let room = ui.available_width() - 2.0 * ui.spacing().button_padding.x;
    let button = flat(short(ui, format!("← {menu}"), room)).truncate();
    named(ui.add(button), format!("Back to {menu}"))
}

/// One column, while it is drawn.
struct Column<'a> {
    depth: usize,
    size: Vec2,
    /// The menu it is of, and its rows.
    path: Vec<RowKey>,
    name: String,
    rows: Arc<[Row]>,
    /// What is being dragged.
    drag: Option<&'a DragPayload>,
}

impl<'a> Column<'a> {
    fn new(app: &mut App, depth: usize, size: Vec2, drag: Option<&'a DragPayload>) -> Column<'a> {
        let path = app.column_path[..depth].to_vec();
        let rows = app.preview.column(&path).cloned();
        Column {
            depth,
            size,
            name: menu_name(app, depth),
            rows: rows.unwrap_or_else(|| Arc::from([])),
            path,
            drag,
        }
    }

    fn show(&self, app: &mut App, ui: &mut egui::Ui, acts: &mut Vec<Act>) -> Option<Slot> {
        let (rect, _) = ui.allocate_exact_size(self.size, Sense::hover());
        let look = palette(ui.visuals());
        let is_last = self.depth == app.column_path.len();
        if is_last && app.columns.reveal_column {
            ui.scroll_to_rect(rect, None);
        }
        if !app.columns.narrow {
            let line = Stroke::new(1.0, look.hairline);
            ui.painter().vline(rect.right() - 0.5, rect.y_range(), line);
        }
        let (heading, list) = rect.split_top_bottom_at_y(rect.top() + HEADING);
        let salt = ("column", self.depth);
        let place = UiBuilder::new().id_salt(salt).max_rect(heading);
        self.heading(app, &mut ui.new_child(place), acts);
        // Not over the line beside it.
        let list = Rect::from_min_max(list.min, list.max - vec2(1.0, 0.0));
        let place = UiBuilder::new()
            .id_salt((salt, "rows"))
            .max_rect(list)
            .accessibility_role(Role::ListBox)
            .accessibility_label(format!("Entries of {}", self.name));
        let mut inside = ui.new_child(place);
        // A scroll area cuts off only what it scrolls, and a drop is for the column it is in.
        inside.shrink_clip_rect(list);
        self.list(app, &mut inside, acts)
    }

    fn heading(&self, app: &mut App, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let area = ui.max_rect();
        let inner = area.shrink2(vec2(INSET, 0.0));
        let deeper = self.depth > 0 && app.columns.narrow;
        let mut left = ui.new_child(
            UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::left_to_right(Align::Center)),
        );
        if deeper {
            left.set_max_width(inner.width() * 0.35);
            if back_button(&mut left, &menu_name(app, self.depth - 1)).clicked() {
                acts.push(Act::Back);
            }
        }
        let start = left.min_rect().right() + if deeper { INSET } else { MARGIN - INSET };
        // The buttons come after the title for the keyboard, too; their width is known by then.
        let button = |ui: &mut egui::Ui, text: &str, name: String| named(ui.add(flat(text)), name);
        let width = |text: &str| {
            let font = TextStyle::Button.resolve(ui.style());
            let text = ui
                .painter()
                .layout_no_wrap(text.into(), font, Color32::WHITE);
            text.size().x + 2.0 * ui.spacing().button_padding.x
        };
        let buttons = width("Add") + if deeper { width("Details") } else { 0.0 };
        let end = (inner.right() - buttons.ceil()).max(start);
        let title = Rect::from_x_y_ranges(start..=end, inner.y_range());
        let title_place = UiBuilder::new()
            .max_rect(title)
            .layout(Layout::left_to_right(Align::Center));
        cut(&mut ui.new_child(title_place), subheading(&self.name));
        let place = Rect::from_x_y_ranges(end..=inner.right(), inner.y_range());
        let mut right = ui.new_child(
            UiBuilder::new()
                .max_rect(place)
                .layout(Layout::left_to_right(Align::Center)),
        );
        if deeper {
            let details = button(&mut right, "Details", format!("Details of {}", self.name));
            if std::mem::take(&mut app.columns.to_details_button) {
                details.request_focus();
            }
            if details.clicked() {
                acts.push(Act::Details);
            }
        }
        let add = button(&mut right, "Add", format!("Add to {}", self.name));
        if self.depth == app.column_path.len() && std::mem::take(&mut app.columns.to_add) {
            add.request_focus();
        }
        egui::Popup::menu(&add).style(style::menu).show(|ui| {
            for (kind, label) in KINDS {
                if ui.button(label).clicked() {
                    ui.close();
                    acts.push(Act::Add {
                        depth: self.depth,
                        kind,
                    });
                }
            }
        });
    }

    /// What an empty column says; also the first one, while it has only Windows' entries.
    fn hint(&self) -> Option<&'static str> {
        let own = |r: &Row| matches!(r.key, Some(RowKey::Own { .. }));
        if self.depth == 0 {
            let none = !self.rows.iter().any(own);
            none.then_some(
                "Nothing of yours is here yet. Add puts a new entry below the selected one, or at the end.",
            )
        } else {
            let empty = self.rows.is_empty();
            empty.then_some("This submenu is empty. Add puts something in it.")
        }
    }

    fn list(&self, app: &mut App, ui: &mut egui::Ui, acts: &mut Vec<Act>) -> Option<Slot> {
        let height = |r: &Row| match r.kind {
            NodeKind::Separator => LINE,
            _ => ROW,
        };
        let focused = ui.memory(|m| m.focused());
        // The row that Tab gets to: the current one, else the first.
        let current = app.current_row(self.depth).cloned();
        let has = |r: &Row, key: &Option<RowKey>| r.key.is_some() && r.key == *key;
        let keyed = |r: &Row| r.key.is_some();
        let stop = self.rows.iter().position(|r| has(r, &current));
        let stop = stop.or_else(|| self.rows.iter().position(keyed));
        // One per menu: another one opened in this place starts at its top.
        let area = ScrollArea::vertical().id_salt(self.path.last());
        area.auto_shrink(false)
            .show_viewport(ui, |ui, view| {
                let area = ui.max_rect();
                let mut y = area.top();
                if let Some(hint) = self.hint() {
                    let text = egui::RichText::new(hint).color(palette(ui.visuals()).muted);
                    let place = area.shrink2(vec2(MARGIN, 0.0));
                    let mut ui = ui.new_child(UiBuilder::new().max_rect(place));
                    y = ui.add(egui::Label::new(text).wrap()).rect.bottom() + GAP;
                }
                let mut slot = None;
                let first = y;
                for (i, r) in self.rows.iter().enumerate() {
                    let rect =
                        Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), height(r)));
                    y = rect.bottom();
                    let seen = rect.bottom() - area.top() >= view.top()
                        && rect.top() - area.top() <= view.bottom();
                    // What has the focus keeps it when it is scrolled away.
                    let has_focus = |r: &Row| r.key.as_ref().map(row_id) == focused;
                    if seen || Some(i) == stop || (focused.is_some() && has_focus(r)) {
                        self.row(app, ui, i, rect, Some(i) == stop, acts);
                    }
                    slot = self.slot_at(app, ui, r, rect).or(slot);
                }
                slot = slot.or_else(|| self.slot_below(app, ui, first, y));
                ui.set_height(y - area.top() + INSET);
                slot
            })
            .inner
    }

    /// Row `i` at `rect`. `stop`: Tab gets to it.
    fn row(
        &self,
        app: &mut App,
        ui: &mut egui::Ui,
        i: usize,
        rect: Rect,
        stop: bool,
        acts: &mut Vec<Act>,
    ) {
        let r = &self.rows[i];
        let look = palette(ui.visuals());
        let Some(key) = &r.key else {
            // A line that Shell draws.
            let line = Stroke::new(1.0, look.hairline);
            let x = rect.x_range().shrink(MARGIN);
            ui.painter().hline(x, rect.center().y, line);
            return;
        };
        let id = row_id(key);
        let back = rect.shrink2(vec2(INSET, 0.0));
        // Another program (a screen reader) may give any row the focus.
        if ui.input(|i| i.has_accesskit_action_request(id, Action::Focus)) {
            ui.memory_mut(|m| m.request_focus(id));
        }
        let mut sense = Sense::CLICK | Sense::DRAG;
        if stop || ui.memory(|m| m.has_focus(id)) {
            sense |= Sense::FOCUSABLE;
        }
        self.keys(app, ui, i, id, acts);
        let response = ui.interact(back, id, sense);

        let selected = app.selected_row() == Some(key);
        let on_path = app.column_path.get(self.depth) == Some(key);
        let windows = matches!(key, RowKey::Windows { .. });
        let written = self.hidden_title(app, r);
        let title = written.as_ref().map_or(&r.title, |t| &t.text);
        let mut name = title.clone();
        if windows {
            name.push_str(", Windows");
        }
        if r.conditional {
            name.push_str(", only sometimes");
        }
        if r.hidden.is_some() {
            name.push_str(", not shown here");
        }
        response.widget_info(|| WidgetInfo::labeled(Role::ListBoxOption, true, &name));
        ui.ctx().accesskit_node_builder(id, |n| {
            n.set_selected(selected);
            if r.kind == NodeKind::Menu {
                n.set_expanded(on_path);
            }
        });

        let (fill, text) = match () {
            () if selected => (Some(look.accent), look.on_accent),
            () if on_path => (Some(look.soft_accent), look.text),
            () if response.hovered() => (Some(look.hover), look.text),
            () => (None, look.text),
        };
        let text = match () {
            () if selected => text,
            () if r.hidden.is_some() => look.muted,
            () if windows => look.windows_entry,
            () => text,
        };
        if let Some(fill) = fill {
            ui.painter().rect_filled(back, 4.0, fill);
        }
        let paint = Paint {
            look,
            back: fill.unwrap_or(look.background),
            text,
            selected,
        };
        let cut = if r.kind == NodeKind::Separator {
            let color = match () {
                () if selected => text,
                () if windows && r.hidden.is_none() => look.hairline,
                () => look.control_line,
            };
            let line = Stroke::new(1.0, color);
            let ends = [
                pos2(rect.left() + MARGIN, rect.center().y),
                pos2(rect.right() - MARGIN, rect.center().y),
            ];
            if r.hidden.is_some() {
                ui.painter()
                    .extend(Shape::dashed_line(&ends, line, 4.0, 4.0));
            } else {
                ui.painter().line_segment(ends, line);
            }
            false
        } else {
            paint.row(app, ui, r, title, rect, windows)
        };
        focus_ring(ui, &response);
        if app.columns.reveal_row.as_ref() == Some(key) {
            // With the next row still in sight.
            ui.scroll_to_rect(rect.expand2(vec2(0.0, ROW)), None);
        }
        let response = match response.hovered() {
            true => self.tooltip(app, response, r, title, cut),
            false => response,
        };
        self.pointer(app, ui, r, &response, acts);
    }

    /// The title of a hidden entry of the user's: the build has it as written only.
    fn hidden_title(&self, app: &mut App, r: &Row) -> Option<ShownTitle> {
        r.hidden.as_ref()?;
        evaluated_title(app, r)
    }

    fn tooltip(
        &self,
        app: &mut App,
        response: egui::Response,
        r: &Row,
        title: &str,
        cut: bool,
    ) -> egui::Response {
        let mut lines = Vec::new();
        if cut {
            lines.push(title.to_string());
        }
        if let Some(t) =
            evaluated_title(app, r).filter(|t| t.written.trim_matches(['\'', '"']) != title)
        {
            lines.push(format!("Title: {}", t.written));
        }
        if let Some(why) = &r.hidden {
            lines.push(format!("Not shown here: {why}"));
        }
        if let Some(RowKey::Own { source, .. }) = &r.key {
            let why = app.preview.undetermined_reasons(&source.file, source.range);
            if !why.is_empty() && r.hidden.is_none() {
                lines.push(format!("Can't tell: {}", why.join("; ")));
            }
            lines.push(format!("In {}", file_name(&source.file)));
        }
        if lines.is_empty() {
            return response;
        }
        response.on_hover_ui(|ui| {
            for line in lines {
                ui.label(shown(ui, line));
            }
        })
    }

    /// The keys of the focused row `i`.
    fn keys(&self, app: &App, ui: &egui::Ui, i: usize, id: Id, acts: &mut Vec<Act>) {
        if !ui.memory(|m| m.has_focus(id)) {
            return;
        }
        let ours = EventFilter {
            tab: false,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, ours));
        let keys = [
            Key::ArrowUp,
            Key::ArrowDown,
            Key::Home,
            Key::End,
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::Enter,
        ];
        let pressed = |key: &Key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, *key));
        let Some(key) = keys.into_iter().find(|key| pressed(key)) else {
            return;
        };
        // egui would go to the nearest widget that way in the frame the row got the focus.
        ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        let row = &self.rows[i];
        let narrow = app.columns.narrow;
        let has_key = |r: &&Row| r.key.is_some();
        let select = |to: Option<&Row>| to.map(|r| Act::select(self.depth, r.clone()));
        let act = match key {
            Key::ArrowUp => select(self.rows[..i].iter().rev().find(has_key)),
            Key::ArrowDown => select(self.rows[i + 1..].iter().find(has_key)),
            Key::Home => select(self.rows.iter().find(has_key)),
            Key::End => select(self.rows.iter().rev().find(has_key)),
            Key::ArrowLeft => (self.depth > 0).then_some(Act::Back),
            Key::ArrowRight if row.kind == NodeKind::Menu => {
                let mut path = self.path.clone();
                path.extend(row.key.clone());
                acts.push(Act::Select {
                    depth: self.depth,
                    row: row.clone(),
                    open: true,
                    focus: true,
                    details: false,
                    title: false,
                });
                let rows = app.preview.rows_of(&path);
                let first = rows.and_then(|rows| rows.into_iter().find(|r| r.key.is_some()));
                first.map(|r| Act::select(self.depth + 1, r))
            }
            Key::Enter => Some(Act::Select {
                depth: self.depth,
                row: row.clone(),
                open: !narrow,
                focus: true,
                details: true,
                title: true,
            }),
            _ => None,
        };
        // Back is from the last column; this one may be before it.
        let act = match act {
            Some(Act::Back) => {
                let menu = app.preview.row(&self.path[self.depth - 1]).cloned();
                menu.map(|r| Act::select(self.depth - 1, r))
            }
            act => act,
        };
        acts.extend(act);
    }

    /// Clicks, the row's menu and the start of a drag.
    fn pointer(
        &self,
        app: &App,
        ui: &egui::Ui,
        r: &Row,
        response: &egui::Response,
        acts: &mut Vec<Act>,
    ) {
        let is_menu = r.kind == NodeKind::Menu;
        if response.clicked() {
            acts.push(Act::Select {
                depth: self.depth,
                row: r.clone(),
                open: true,
                focus: true,
                details: !is_menu,
                title: false,
            });
        }
        if response.drag_started()
            && let Some((dragged, shown)) = dragged(app, r)
        {
            acts.push(Act::Drag(dragged, shown));
        }
        let Some(key) = &r.key else { return };
        let (opened, action) = match key {
            RowKey::Own { source, .. } => {
                let menu = row_menu(ui, response, MenuOf::Entry(key.clone()), |ui, focus| {
                    row_menu_entries(ui, is_menu, focus)
                });
                let act = |action| Act::Menu(selection(source), action);
                (menu.opened, menu.action.map(act))
            }
            // No rule can change a line.
            RowKey::Windows { .. } if r.kind == NodeKind::Separator => return,
            RowKey::Windows { .. } => {
                let menu = row_menu(ui, response, MenuOf::Entry(key.clone()), |ui, focus| {
                    if inspector::needs_a_look(app, key) {
                        acts.push(Act::LookAt(key.clone()));
                    }
                    inspector::row_menu_entries(app, ui, key, r.hidden.is_some(), focus)
                });
                let act = |action| Act::Windows(key.clone(), action);
                (menu.opened, menu.action.map(act))
            }
        };
        if opened {
            acts.push(Act::Select {
                depth: self.depth,
                row: r.clone(),
                open: !app.columns.narrow,
                // Opened with a key, the menu has the focus.
                focus: response.secondary_clicked(),
                details: false,
                title: false,
            });
        }
        acts.extend(action);
    }

    /// The slot of the row `r` at `rect` that the dragged entry is over.
    fn slot_at(&self, app: &mut App, ui: &egui::Ui, r: &Row, rect: Rect) -> Option<Slot> {
        let payload = self.drag?;
        let at = ui.ctx().pointer_latest_pos()?;
        if !ui.clip_rect().contains(at) || at.y < rect.top() || at.y >= rect.bottom() {
            return None;
        }
        let part = (at.y - rect.top()) / rect.height();
        let place = match r.kind {
            NodeKind::Menu if part < 0.3 => SlotPlace::Before,
            NodeKind::Menu if part <= 0.8 => SlotPlace::Into,
            NodeKind::Menu => SlotPlace::After,
            _ if part < 0.5 => SlotPlace::Before,
            _ => SlotPlace::After,
        };
        let target = target(app, payload, r, place)?;
        let back = rect.shrink2(vec2(INSET, 0.0));
        let line = |y| DropMark::Line {
            x: back.x_range(),
            y,
        };
        let mark = match place {
            SlotPlace::Before => line(rect.top()),
            SlotPlace::After => line(rect.bottom()),
            SlotPlace::Into => DropMark::Into(back),
        };
        Some((target, mark))
    }

    /// The slot after the last row, for the room below it; of an empty menu its only one.
    fn slot_below(&self, app: &mut App, ui: &egui::Ui, first: f32, end: f32) -> Option<Slot> {
        let payload = self.drag?;
        let at = ui.ctx().pointer_latest_pos()?;
        if !ui.clip_rect().contains(at) || at.y < end {
            return None;
        }
        let x: Rangef = ui.max_rect().x_range().shrink(INSET);
        let (target, y) = match self.rows.last() {
            Some(last) => (target(app, payload, last, SlotPlace::After)?, end),
            None => {
                let menu = app.preview.row(self.path.last()?)?.clone();
                (target(app, payload, &menu, SlotPlace::Into)?, first)
            }
        };
        Some((target, DropMark::Line { x, y }))
    }
}

fn selection(source: &SourceRef) -> Selection {
    Selection {
        file: source.file.clone(),
        range: source.range,
    }
}

/// The title of the user's entry `r` as the menu evaluates it, and as written.
pub(crate) fn evaluated_title(app: &mut App, r: &Row) -> Option<ShownTitle> {
    let Some(RowKey::Own { source, .. }) = &r.key else {
        return None;
    };
    let App {
        ws,
        preview,
        system,
        ..
    } = app;
    let ws = ws.as_mut()?;
    if preview.outdated_files(ws)?.contains(&source.file) {
        return None;
    }
    let entry = || -> Option<Entry> {
        let root = ws.parsed(&source.file)?;
        entry_starting_at(&root, source.range.start())
    };
    preview.title(system.as_ref(), &source.file, source.range, entry)
}

/// What the row `r` carries when it is dragged, and how it moves.
fn dragged(app: &App, r: &Row) -> Option<(Dragged, DragFrom)> {
    let shown = match r.node {
        Some(_) => DragFrom::Preview,
        None => DragFrom::Text,
    };
    if let Some(RowKey::Own { source, .. }) = &r.key {
        return Some((Dragged::Entry(source.clone()), shown));
    }
    let path = r.node.clone()?;
    let node = node_at(app.preview.tree.as_ref()?, &path)?;
    Some((system_item(node, path), DragFrom::Preview))
}

/// The slot beside (or in) the row `r`: in the menu when both show, else in the text. The menu
/// says why it takes no hidden entry.
fn target(
    app: &mut App,
    payload: &DragPayload,
    r: &Row,
    place: SlotPlace,
) -> Option<nss_preview::DropTarget> {
    let hidden = matches!(payload.dragged, Dragged::Entry(_)) && payload.from == DragFrom::Text;
    match (&r.key, &r.node) {
        (Some(RowKey::Own { source, .. }), node) if hidden || node.is_none() => {
            app.text_slot(&selection(source), place)
        }
        (_, Some(node)) => preview_slot(app.preview.tree.as_ref()?, node, place),
        _ => None,
    }
}

/// The colours of a row.
struct Paint {
    look: &'static Palette,
    back: Color32,
    text: Color32,
    selected: bool,
}

impl Paint {
    /// Icon, title and marks; whether the title was cut off.
    fn row(
        &self,
        app: &mut App,
        ui: &egui::Ui,
        r: &Row,
        title: &str,
        rect: Rect,
        windows: bool,
    ) -> bool {
        let left = rect.left() + MARGIN;
        // Of the small letters: a line of text has more room above them than below.
        let middle = rect.center().y + 1.0;
        if let Some(node) = &r.node
            && let Some(icon) = app.preview.node_icon(app.system.as_ref(), node)
        {
            let at = pos2(left + ICON / 2.0, middle);
            let place = Rect::from_center_size(at, Vec2::splat(ICON));
            paint_icon_on(app, ui, place, &icon, self.back, self.text);
        }
        let mut right = rect.right() - MARGIN;
        let mut mark = || {
            right -= ICON;
            pos2(right + ICON / 2.0, middle)
        };
        if r.kind == NodeKind::Menu {
            self.chevron(ui, mark());
        }
        if r.conditional {
            let color = if self.selected {
                self.text
            } else {
                self.look.sometimes
            };
            half_circle(ui.painter(), mark(), color);
        }
        let word = match () {
            () if r.hidden.is_some() => Some("Not shown"),
            () if windows => Some("Windows"),
            () => None,
        };
        if let Some(word) = word {
            let small = TextStyle::Small.resolve(ui.style());
            let word = self.line(ui, word, small, f32::INFINITY);
            // The half circle fills its place, the chevron doesn't.
            right -= word.size().x + if r.conditional { GAP / 2.0 } else { 0.0 };
            let at = pos2(right, rect.center().y - word.size().y / 2.0);
            ui.painter().galley(at, word, self.text);
        }
        let start = left + ICON + GAP;
        let font = FontSelection::Default.resolve(ui.style());
        let title = self.line(ui, title, font, (right - GAP - start).max(0.0));
        let at = pos2(start, rect.center().y - title.size().y / 2.0);
        let cut = title.elided;
        ui.painter().galley(at, title, self.text);
        cut
    }

    fn line(&self, ui: &egui::Ui, text: &str, font: FontId, width: f32) -> Arc<Galley> {
        let job = LayoutJob::simple_singleline(text.to_string(), font, self.text);
        fit(ui.ctx(), job, width)
    }

    fn chevron(&self, ui: &egui::Ui, at: Pos2) {
        let points = [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)];
        let line = Stroke::new(1.5, self.text);
        ui.painter()
            .add(Shape::line(points.map(|p| at + p).to_vec(), line));
    }
}

/// The mark of what only shows sometimes.
pub(crate) fn half_circle(painter: &egui::Painter, at: Pos2, color: Color32) {
    const RADIUS: f32 = 5.5;
    let half = (0..=16).map(|i| {
        let angle = std::f32::consts::PI * (0.5 + i as f32 / 16.0);
        at + RADIUS * Vec2::angled(angle)
    });
    painter.add(Shape::convex_polygon(half.collect(), color, Stroke::NONE));
    painter.circle_stroke(at, RADIUS, Stroke::new(1.5, color));
}
