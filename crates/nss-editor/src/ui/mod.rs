//! The app's panels. Each module draws one region from `&mut App`.

pub(crate) mod apply;
pub(crate) mod backdrop;
pub(crate) mod busy;
pub(crate) mod columns;
pub(crate) mod complete;
pub(crate) mod conflict;
pub(crate) mod dialog;
pub(crate) mod direction;
pub(crate) mod editor;
pub(crate) mod files_tab;
pub(crate) mod find;
pub(crate) mod gutter;
pub(crate) mod image_picker;
pub(crate) mod inspector;
pub(crate) mod install_folder;
pub(crate) mod keys_tab;
pub(crate) mod more_menu;
pub(crate) mod number;
pub(crate) mod over;
pub(crate) mod preview;
pub(crate) mod problems;
pub(crate) mod project_picture;
pub(crate) mod property_search;
pub(crate) mod recover;
pub(crate) mod reload;
pub(crate) mod rules;
pub(crate) mod scenario_bar;
pub(crate) mod situation;
pub(crate) mod start;
pub(crate) mod status;
pub(crate) mod style;
pub(crate) mod switch_back;
pub(crate) mod tabs;
pub(crate) mod text_tab;
pub(crate) mod top_bar;
pub(crate) mod unsaved;

use std::path::Path;

use eframe::egui::containers::menu::MenuButton;
use eframe::egui::{self, Key, Modifiers};

use nss_model::Entry;
use nss_model::outline::entry_label;
use nss_model::project::relative;
use nss_model::templates::NewEntry;
use nss_preview::DropTarget;
use nss_preview::columns::RowKey;

use crate::app::clipboard::{EntryAction, EntryBlocks};
use crate::app::lists::RuleKind;
use crate::app::{App, Placement, Selection, Tab};
use crate::drop::{DragPayload, FILE_CHANGED};

/// What a row's right-click menu can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowAction {
    Add(NewEntry, Placement),
    Entry(EntryAction),
    Delete,
}

/// The kinds of entry the Add menus offer, with their labels.
const ADD_KINDS: [(NewEntry, &str); 7] = [
    (NewEntry::Item, "Entry"),
    (NewEntry::Menu, "Submenu"),
    (NewEntry::Separator, "Separator"),
    (NewEntry::Modify, "Modify rule"),
    (NewEntry::Remove, "Remove rule"),
    (NewEntry::Variable, "Variable"),
    (NewEntry::Image, "Image"),
];

/// The entry kinds as buttons; the one clicked.
fn add_kind_buttons(ui: &mut egui::Ui) -> Option<NewEntry> {
    let mut chosen = None;
    for (kind, label) in ADD_KINDS {
        if ui.button(label).clicked() {
            ui.close();
            chosen = Some(kind);
        }
    }
    chosen
}

/// The "Add ▾" button of a header; the kind chosen.
pub(crate) fn add_menu(ui: &mut egui::Ui, enabled: bool) -> Option<NewEntry> {
    ui.add_enabled_ui(enabled, |ui| {
        let button = MenuButton::new("Add ▾").config(style::menu_config());
        button.ui(ui, add_kind_buttons).1?.inner
    })
    .inner
}

/// [`add_menu`] that adds where the selection says (see `App::add_entry`).
pub(crate) fn add_button(app: &mut App, ui: &mut egui::Ui) {
    if let Some(kind) = add_menu(ui, app.ws.is_some()) {
        app.add_entry(kind);
    }
}

/// The entry actions as menu entries; the one chosen. One that is not possible now is disabled,
/// with the reason as its tooltip. `noun` follows the verbs where no row says what they act on.
pub(crate) fn entry_action_buttons(
    ui: &mut egui::Ui,
    blocks: &EntryBlocks,
    noun: &str,
) -> Option<EntryAction> {
    let mut chosen = None;
    for (action, name, keys) in EntryAction::ALL {
        let moves = matches!(action, EntryAction::MoveUp | EntryAction::MoveDown);
        if action == EntryAction::MoveUp {
            ui.separator();
        }
        let name = if moves {
            name.to_string()
        } else {
            format!("{name}{noun}")
        };
        let why = blocks.why_not(action);
        let button = egui::Button::new(name).shortcut_text(keys);
        let response = ui
            .add_enabled(why.is_none(), button)
            .on_disabled_hover_text(why.unwrap_or_default());
        if response.clicked() {
            ui.close();
            chosen = Some(action);
        }
    }
    chosen
}

/// What a right-click menu is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MenuOf {
    Entry(RowKey),
    /// A row of the Files tab, by an id of its file.
    File(egui::Id),
}

/// The right-click menu of a row that was opened last. It is kept by what it is of, not by the
/// widget: another row can have that one after a build.
#[derive(Debug, Clone, Default)]
struct RowMenus {
    /// While it is open.
    of: Option<MenuOf>,
    /// How many were opened: each is a popup of its own.
    opened: u64,
    by_keyboard: bool,
}

impl RowMenus {
    fn id() -> egui::Id {
        egui::Id::unique("row-menus")
    }

    fn get(ctx: &egui::Context) -> RowMenus {
        ctx.data(|d| d.get_temp(Self::id())).unwrap_or_default()
    }

    fn set(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(Self::id(), self));
    }
}

/// Whether the right-click menu of `of` is open.
pub(crate) fn has_open_menu(ctx: &egui::Context, of: &MenuOf) -> bool {
    RowMenus::get(ctx).of.as_ref() == Some(of)
}

/// Call after a build: the open menu stays with its entry, as `moved` has it now, and closes when
/// that is gone.
pub(crate) fn follow_row_menu(ctx: &egui::Context, moved: impl FnOnce(RowKey) -> Option<RowKey>) {
    let mut menus = RowMenus::get(ctx);
    if let Some(MenuOf::Entry(key)) = menus.of {
        menus.of = moved(key).map(MenuOf::Entry);
        menus.set(ctx);
    }
}

/// The right-click menu of a row that stands for `of`, with what `entries` puts in it; that
/// gets whether its first one is to have the focus.
///
/// A right-click opens it, and so do Shift+F10 and the Menu key on the focused row: then its
/// first entry has the focus, and the row gets it back afterwards.
pub(crate) fn row_menu<A>(
    ui: &egui::Ui,
    row: &egui::Response,
    of: MenuOf,
    entries: impl FnOnce(&mut egui::Ui, bool) -> Option<A>,
) -> RowMenu<A> {
    let ctx = ui.ctx();
    let mut menus = RowMenus::get(ctx);
    let mut out = RowMenu {
        opened: row.secondary_clicked(),
        action: None,
    };
    let key = row.has_focus()
        && ui.input_mut(|i| {
            i.consume_key(Modifiers::SHIFT, Key::F10) || i.consume_key(Modifiers::NONE, Key::Menu)
        });
    if key {
        out.opened = true;
    }
    if out.opened {
        menus = RowMenus {
            of: Some(of),
            opened: menus.opened + 1,
            by_keyboard: key,
        };
        menus.clone().set(ctx);
    } else if menus.of.as_ref() != Some(&of) {
        return out;
    }
    let popup_id = RowMenus::id().with(menus.opened);
    let popup = if menus.by_keyboard {
        // Under the row: there may be no pointer to open at.
        egui::Popup::menu(row).open_memory(key.then_some(egui::SetOpenCommand::Bool(true)))
    } else {
        egui::Popup::context_menu(row)
    };
    let popup = popup.id(popup_id).style(style::menu);
    popup.show(|ui| out.action = entries(ui, key));
    if !egui::Popup::is_id_open(ctx, popup_id) {
        if menus.by_keyboard {
            // The key that chose in the menu is not for the row.
            for key in [Key::Enter, Key::Space] {
                ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
            }
            row.request_focus();
        }
        menus.of = None;
        menus.set(ctx);
    }
    out
}

/// What a frame of a row's menu did.
pub(crate) struct RowMenu<A> {
    /// It was opened: its row becomes the selection.
    pub opened: bool,
    pub action: Option<A>,
}

/// The menu of an entry of the user's: Add after, Add inside (menus only), the entry actions and
/// Delete.
pub(crate) fn row_menu_entries(ui: &mut egui::Ui, is_menu: bool, focus: bool) -> Option<RowAction> {
    let mut action = None;
    let after = ui.menu_button("Add after", add_kind_buttons);
    if focus {
        after.response.request_focus();
    }
    if let Some(kind) = after.inner.flatten() {
        action = Some(RowAction::Add(kind, Placement::After));
    }
    if is_menu
        && let Some(kind) = ui
            .menu_button("Add inside", add_kind_buttons)
            .inner
            .flatten()
    {
        action = Some(RowAction::Add(kind, Placement::Inside));
    }
    ui.separator();
    if let Some(entry) = entry_action_buttons(ui, &EntryBlocks::shared(ui.ctx()), "") {
        action = Some(RowAction::Entry(entry));
    }
    ui.separator();
    let delete = egui::Button::new("Delete").shortcut_text("Del");
    if ui.add(delete).clicked() {
        ui.close();
        action = Some(RowAction::Delete);
    }
    action
}

impl App {
    /// Whether a row of `file` (with `preview` one of the preview tree) still
    /// describes the live text: the document is what the last refresh (and the preview build)
    /// saw, so the row's range points at the entry it shows.
    pub(crate) fn row_is_current(&self, file: &std::path::Path, preview: bool) -> bool {
        let Some(ws) = self.ws.as_ref() else {
            return false;
        };
        let same_text = ws
            .doc(file)
            .zip(ws.refreshed_text(file))
            .is_some_and(|(doc, refreshed)| doc.text() == refreshed);
        same_text && (!preview || self.preview.built_for == ws.generation())
    }

    /// Why nothing can be done with a row of `file`, if so: its range could point at another entry.
    /// With `preview` it is of the last build, which shows a file with errors as it last was.
    pub(crate) fn row_refusal(&self, file: &std::path::Path, preview: bool) -> Option<String> {
        self.errors_note(file)
            .filter(|_| preview)
            .or_else(|| (!self.row_is_current(file, preview)).then(|| FILE_CHANGED.into()))
    }

    /// Why the entries of `file` can't be changed but in the text: it got errors, and what is shown
    /// is its last good version. One that had errors when it was opened has no such version; its
    /// rows and form come from the text as it is, so an edit hits the right entry and is let through.
    pub(crate) fn errors_note(&self, file: &std::path::Path) -> Option<String> {
        use nss_model::project::key_of;
        let ws = self.ws.as_ref()?;
        let stale = ws.stale_files();
        stale.iter().find(|f| key_of(f) == key_of(file))?;
        Some(format!(
            "{} has errors; the menu shows its last good version",
            relative(ws.root(), file)
        ))
    }

    /// A click on a row (or a right-click, for its menu) selects its entry and moves the text caret
    /// there, without focusing the editor, so Del deletes the entry. A row that no longer matches
    /// the text does nothing but say so (see [`Self::row_refusal`]). Whether it did.
    pub(crate) fn click_row(&mut self, sel: Selection, preview: bool) -> bool {
        self.status_note = self.row_refusal(&sel.file, preview);
        let current = self.status_note.is_none();
        if current {
            self.select(sel);
        }
        current
    }

    /// Runs a row menu's `action` on the entry `sel` stands for: selects it first when it isn't
    /// the selection. A row that no longer matches the text (see [`Self::row_refusal`]) does
    /// nothing but say so.
    pub(crate) fn run_row_action(
        &mut self,
        ctx: &egui::Context,
        sel: Selection,
        action: RowAction,
    ) {
        if let Some(why) = self.row_refusal(&sel.file, true) {
            self.status_note = Some(why);
            return;
        }
        if self.here.selection.as_ref() != Some(&sel) {
            self.select(sel);
        }
        match action {
            RowAction::Add(kind @ (NewEntry::Modify | NewEntry::Remove), _)
                if self.tab() == Tab::Rules =>
            {
                self.start_new_rule(kind);
            }
            RowAction::Add(kind, placement) => self.add_entry_at(kind, placement),
            RowAction::Entry(action) => self.run_entry_action(ctx, action),
            RowAction::Delete => self.delete_selected(),
        }
    }
}

/// The name of `entry` of `file`: a rule is called what it does, another entry what the menu shows.
/// `built` is the same one in the text the preview was built from (`None` while that is not the
/// current text).
pub(crate) fn shown_name(
    app: &mut App,
    file: &Path,
    entry: &Entry,
    built: Option<&Entry>,
) -> String {
    if RuleKind::of(entry) == Some(RuleKind::Rules) {
        return app
            .says(file, built.unwrap_or(entry), built.is_some())
            .title;
    }
    let title = built.and_then(|e| {
        let range = e.syntax().text_range();
        app.preview
            .title(app.system.as_ref(), file, range, || Some(e.clone()))
    });
    title.map_or_else(|| entry_label(entry), |t| t.text)
}

/// Where a drop slot is drawn, in screen coordinates.
pub(crate) enum DropMark {
    /// An insertion line between rows.
    Line { x: egui::Rangef, y: f32 },
    /// Into this row (a menu, at the end).
    Into(egui::Rect),
}

/// The drag payload, while one of ours is carried.
pub(crate) fn drag_payload(ctx: &egui::Context) -> Option<std::sync::Arc<DragPayload>> {
    egui::DragAndDrop::payload::<DragPayload>(ctx)
}

/// While `payload` is held over the slot `target`: the insertion mark and a tooltip saying what
/// the drop will do (a refusal in red); on release, the drop.
pub(crate) fn drop_feedback(
    app: &mut App,
    ui: &egui::Ui,
    payload: &DragPayload,
    target: DropTarget,
    mark: DropMark,
) {
    let ctx = ui.ctx();
    let hint = app.drop_hint(payload, &target);
    let color = if hint.refused {
        ui.visuals().error_fg_color
    } else {
        ui.visuals().selection.stroke.color
    };
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("nss-drop-mark"),
    ));
    // On an edge that contrasts with it: the preview's colours are the user's own theme.
    let edge = egui::Stroke::new(4.0, ui.visuals().panel_fill);
    let line = egui::Stroke::new(2.0, color);
    match mark {
        DropMark::Line { x, y } => {
            painter.hline(x, y, edge);
            painter.hline(x, y, line);
        }
        DropMark::Into(r) => {
            let outside = egui::StrokeKind::Outside;
            painter.rect_stroke(r.shrink(1.0), 2.0, edge, outside);
            painter.rect_stroke(r, 2.0, line, outside);
        }
    }
    egui::Tooltip::always_open(
        ctx.clone(),
        ui.layer_id(),
        egui::Id::unique("nss-drop-hint"),
        egui::PopupAnchor::Pointer,
    )
    .show(|ui| {
        if hint.refused {
            let text = egui::RichText::new(&hint.text).color(color);
            ui.label(direction::shown(ui, text));
        } else {
            ui.label(direction::shown(ui, &hint.text));
        }
    });
    if ctx.input(|i| i.pointer.any_released())
        && let Some(payload) = egui::DragAndDrop::take_payload::<DragPayload>(ctx)
    {
        app.apply_drop(&payload, &target);
    }
}

/// Marks a widget that draws itself as focused.
/// Two colours, so it shows on any background (the preview's is the user's own theme).
pub(crate) fn focus_ring(ui: &egui::Ui, response: &egui::Response) {
    if response.has_focus() {
        let (v, r, inside) = (ui.visuals(), response.rect, egui::StrokeKind::Inside);
        let ring = egui::Stroke::new(2.0, v.selection.stroke.color);
        let gap = egui::Stroke::new(1.0, v.extreme_bg_color);
        ui.painter().rect_stroke(r, 3.0, ring, inside);
        ui.painter().rect_stroke(r.shrink(2.0), 1.0, gap, inside);
    }
}

/// A link, underlined, with the ring the other widgets have when it is focused. One that is longer
/// than a line is cut off.
pub(crate) fn link(ui: &mut egui::Ui, text: egui::RichText) -> egui::Response {
    let line = ui.max_rect().width();
    let link = direction::cut_at(ui, text.underline(), line, |ui, text| ui.link(text));
    link_ring(ui, &link);
    link
}

/// The ring is outside a link, whose place is no larger than its text.
pub(crate) fn link_ring(ui: &egui::Ui, link: &egui::Response) {
    let around = link.clone().with_new_rect(link.rect.expand(2.0));
    focus_ring(ui, &around);
}

/// The button that shows `color` and opens egui's picker. egui's own button shows no focus, and
/// neither does what is in the menu it opens.
pub(crate) fn color_button(
    ui: &mut egui::Ui,
    color: &mut egui::Color32,
    alpha: egui::color_picker::Alpha,
) -> egui::Response {
    let size = ui.spacing().interact_size;
    let (rect, mut button) = ui.allocate_exact_size(size, egui::Sense::click());
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    button.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::ColorWell, ui.is_enabled(), "Color");
        info.current_text_value = Some(format!("#{r:02x}{g:02x}{b:02x}{a:02x}"));
        info
    });
    if ui.is_rect_visible(rect) {
        let line = ui.style().interact(&button).bg_stroke;
        egui::color_picker::show_color_at(ui.painter(), *color, rect);
        let inside = egui::StrokeKind::Inside;
        ui.painter().rect_stroke(rect, 3.0, line, inside);
        focus_ring(ui, &button);
    }
    egui::Popup::menu(&button)
        .style(style::menu)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.spacing_mut().slider_width = 275.0;
            style::outline_marks(ui.style_mut());
            if egui::color_picker::color_picker_color32(ui, color, alpha) {
                button.mark_changed();
            }
        });
    button
}

/// The label `add` makes is a message a screen reader says by itself, once for each text: `name`
/// keeps it the same one, wherever it moves to.
pub(crate) fn announced(
    ui: &mut egui::Ui,
    name: &str,
    how: egui::accesskit::Live,
    add: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    let place = egui::UiBuilder::new().scope_id(egui::Id::unique(("announced", name)));
    let label = ui.scope_builder(place, add).inner;
    ui.ctx()
        .accesskit_node_builder(label.id, |n| n.set_live(how));
    label
}

/// A list to choose from in a box: `list` draws the choices. egui closes it only for a click with
/// the pointer; a choice by key, or by assistive technology, closes it here. The focus then goes
/// back to the box.
pub(crate) fn drop_down(
    ui: &mut egui::Ui,
    combo: egui::ComboBox,
    list: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let shown = combo.show_ui(ui, |ui| {
        list(ui);
        let is_chosen = is_chosen_by_key(ui);
        if is_chosen {
            ui.close();
        }
        is_chosen || escape
    });
    if shown.inner == Some(true) {
        shown.response.request_focus();
    }
    shown.response
}

/// A choice in a [`drop_down`]. The list is as wide as its longest, so one that is wider than the
/// window is cut off.
pub(crate) fn option(ui: &mut egui::Ui, is_chosen: bool, name: &str) -> egui::Response {
    let s = ui.spacing();
    let around = s.menu_margin.sum().x + 2.0 * s.button_padding.x + s.scroll.allocated_width();
    let room = ui.ctx().content_rect().width() - around;
    direction::cut_at(ui, name, room, |ui, name| {
        ui.selectable_label(is_chosen, name)
    })
}

/// Whether something on the layer of `ui` is pressed with a key, or by assistive technology.
fn is_chosen_by_key(ui: &egui::Ui) -> bool {
    use egui::{Event, Key};
    let is_asked = ui.input(|i| {
        let mut events = i.events.iter();
        i.key_pressed(Key::Enter)
            || i.key_pressed(Key::Space)
            || events.any(|e| matches!(e, Event::AccessKitActionRequest(_)))
    });
    if !is_asked {
        return false;
    }
    let widgets: Vec<egui::Id> = ui.ctx().viewport(|v| {
        let of_layer = v.this_pass.widgets.get_layer(ui.layer_id());
        of_layer.map(|w| w.id).collect()
    });
    let mut widgets = widgets.into_iter();
    widgets.any(|id| ui.ctx().read_response(id).is_some_and(|r| r.clicked()))
}

/// Why something could not be done, on the page it was asked on.
pub(crate) fn page_error(ui: &mut egui::Ui, name: &str, why: &str) -> egui::Response {
    announced(ui, name, egui::accesskit::Live::Assertive, |ui| {
        ui.label(direction::shown(
            ui,
            egui::RichText::new(why).color(ui.visuals().error_fg_color),
        ))
    })
}

/// A whole path as the user reads it: one kind of separator (`root.join("imports/x.nss")` has two).
/// A file of the project is named by [`relative`].
pub(crate) fn shown_path(path: &Path) -> String {
    let shown = path.display().to_string();
    if cfg!(windows) {
        shown.replace('/', "\\")
    } else {
        shown
    }
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The text shown for a file in the tree and on its tab: the file name, plus
/// ` ●` while it has unsaved changes.
pub(crate) fn file_label(app: &App, path: &Path) -> String {
    let name = file_name(path);
    let dirty = app
        .ws
        .as_ref()
        .and_then(|ws| ws.doc(path))
        .is_some_and(|d| d.is_dirty());
    if dirty { format!("{name} ●") } else { name }
}
