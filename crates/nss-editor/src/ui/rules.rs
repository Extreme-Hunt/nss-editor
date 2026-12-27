//! The Rules tab: what is behind the menu, of three kinds, and the list of the chosen one. The
//! Theme and Settings tabs have a list of the same look. A row is dragged to another place in the
//! text; the upper half of the row under it means "before it", the lower half "after it".

use eframe::egui::{
    self, Align, Color32, Label, Layout, Rect, RichText, Sense, Stroke, StrokeKind, UiBuilder,
    Vec2, pos2, vec2,
};
use nss_preview::{Dragged, SourceRef};

use super::columns::{back_button, named};
use super::image_picker::{NEW_IMAGES_PER_FRAME, Painted, paint_budgeted};
use super::over::{self, HEADING, INSET, Item, MARGIN, Rows};
use super::style::{palette, subheading};
use super::top_bar::{button_width, flat};
use super::{DropMark, drag_payload, drop_feedback, row_menu, row_menu_entries};
use crate::app::App;
use crate::app::lists::{ListOf, RuleKind};
use crate::drop::{DragFrom, SlotPlace};

const KINDS: &str = "Behind the menu";
/// The share of the room that the kinds get, and its bounds.
const KINDS_SHARE: f32 = 0.36;
const KINDS_WIDTH: egui::Rangef = egui::Rangef {
    min: 212.0,
    max: 320.0,
};

/// The image of a row.
const IMAGE: f32 = 24.0;

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    if app.columns.narrow {
        match app.list.in_list {
            true => show_list(app, ui),
            false => show_kinds(app, ui),
        }
        return;
    }
    let area = ui.max_rect();
    let width = KINDS_WIDTH.clamp((area.width() * KINDS_SHARE).floor());
    let (kinds, list) = area.split_left_right_at_x(area.left() + width);
    // Not over the line beside it.
    let kinds = kinds.with_max_x(kinds.right() - 1.0);
    let line = Stroke::new(1.0, palette(ui.visuals()).hairline);
    ui.painter()
        .vline(kinds.right() + 0.5, area.y_range(), line);
    let place = |rect| UiBuilder::new().max_rect(rect);
    let mut left = ui.new_child(place(kinds).id_salt("kinds"));
    left.shrink_clip_rect(kinds);
    show_kinds(app, &mut left);
    let mut right = ui.new_child(place(list).id_salt("list"));
    right.shrink_clip_rect(list);
    show_list(app, &mut right);
}

fn show_kinds(app: &mut App, ui: &mut egui::Ui) {
    heading(ui, KINDS, |_| {}, |_| {});
    let counts = app.rule_counts();
    let kinds = RuleKind::ALL.iter().zip(counts);
    let items: Vec<Item> = kinds
        .map(|(kind, count)| Item {
            title: kind.name(),
            name: kind.name().to_string(),
            description: format!("{}, {count}", kind.about()),
            about: Some(kind.about()),
            aside: Some(count.to_string()),
            ..Item::default()
        })
        .collect();
    let chosen = RuleKind::ALL.iter().position(|k| *k == app.list.kind);
    let out = over::list(
        ui,
        KINDS,
        &items,
        chosen,
        std::mem::take(&mut app.list.to_kinds),
    );
    if let Some(kind) = out.chosen.map(|i| RuleKind::ALL[i]) {
        app.show_rule_kind(kind);
    }
    if out.click || out.enter {
        app.list.in_list = true;
        if app.columns.narrow {
            app.back_to_row(ui.ctx());
        }
        ui.ctx().request_repaint();
    }
}

/// A heading, with what `before` and `after` put at its ends.
fn heading(
    ui: &mut egui::Ui,
    text: &str,
    before: impl FnOnce(&mut egui::Ui),
    after: impl FnOnce(&mut egui::Ui),
) {
    let (_, area) = ui.allocate_space(vec2(ui.available_width(), HEADING));
    let place = area.shrink2(vec2(INSET, 0.0));
    let layout = Layout::left_to_right(Align::Center);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(place).layout(layout));
    before(&mut ui);
    let add = button_width(&ui, "Add");
    ui.add_space(MARGIN);
    let room = (ui.available_width() - add).max(0.0);
    let start = ui.cursor().left();
    ui.scope(|ui| {
        ui.set_max_width(room);
        ui.add(Label::new(subheading(text)).truncate());
    });
    ui.add_space((start + room - ui.cursor().left()).max(0.0));
    after(&mut ui);
}

/// What an empty list is for.
fn hint(of: ListOf) -> &'static str {
    match of {
        ListOf::Kind(RuleKind::Rules) => {
            "A rule hides, moves, renames or changes entries of Windows and other programs. Add makes one."
        }
        ListOf::Kind(RuleKind::Variables) => {
            "A variable is a value with a name, to use in more than one place. Add makes one."
        }
        ListOf::Kind(RuleKind::Images) => {
            "An image is an icon with a name, which entries can use. Add makes one."
        }
        ListOf::Theme => "The files set nothing of the theme: all is as Shell has it.",
        ListOf::Settings => "The files change no setting: all is as Shell has it.",
    }
}

/// What was asked for in a frame; done after the list was drawn.
enum Act {
    Menu(super::RowAction),
    Drag,
}

pub(crate) fn show_list(app: &mut App, ui: &mut egui::Ui) {
    let Some(of) = app.list_of_tab() else { return };
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let has_kinds = matches!(of, ListOf::Kind(_));
    let (mut back, mut add) = (false, false);
    let narrow = has_kinds && app.columns.narrow;
    heading(
        ui,
        of.name(),
        |ui| {
            if narrow {
                ui.scope(|ui| {
                    ui.set_max_width(ui.available_width() * 0.45);
                    back = back_button(ui, KINDS).clicked();
                });
            }
        },
        |ui| {
            if has_kinds {
                let button = named(ui.add(flat("Add")), format!("Add to {}", of.name()));
                add = button.clicked();
            }
        },
    );
    rows(app, ui, of);
    if back {
        (app.list.in_list, app.list.to_kinds) = (false, true);
    }
    if add {
        app.add_to_list();
    }
    if back || add {
        ui.ctx().request_repaint();
    }
}

fn rows(app: &mut App, ui: &mut egui::Ui, of: ListOf) {
    let count = app.list.rows.len();
    if count == 0 {
        let place = ui.available_rect_before_wrap();
        let place = place.shrink2(vec2(INSET + MARGIN, 0.0));
        let text = RichText::new(hint(of)).color(palette(ui.visuals()).muted);
        ui.new_child(UiBuilder::new().max_rect(place))
            .add(Label::new(text).wrap());
        return;
    }
    let chosen = app.list.selected.filter(|_| app.here.new_rule.is_none());
    let list = Rows {
        name: of.name(),
        count,
        tall: matches!(of, ListOf::Kind(_)),
        stop: app.list.stop().min(count - 1),
        reveal: app.list.reveal.take(),
    };
    let payload = drag_payload(ui.ctx());
    let area = ui.available_rect_before_wrap();
    let pointer = payload.as_ref().and_then(|_| ui.ctx().pointer_latest_pos());
    let pointer = pointer.filter(|p| area.contains(*p));
    let mut slot = None;
    let (mut opened, mut act) = (None, None);
    let mut budget = NEW_IMAGES_PER_FRAME;
    let out = over::rows(ui, &list, |ui, place| {
        let (i, rect) = (place.index, place.rect);
        let text = app.list_text(i);
        let name = text.title.clone();
        let hint = text.hint.as_deref();
        let said = [text.about.as_deref(), hint];
        let item = Item {
            title: &text.title,
            name,
            description: said.into_iter().flatten().collect::<Vec<_>>().join("\n"),
            about: text.about.as_deref(),
            picture: if text.image.is_some() { IMAGE } else { 0.0 },
            hint,
            ..Item::default()
        };
        let r = over::row(
            ui,
            &place,
            &item,
            chosen == Some(i),
            Sense::CLICK | Sense::DRAG,
        );
        if let Some(image) = &text.image {
            let left = rect.left() + INSET + MARGIN;
            let corner = pos2(left, rect.center().y - IMAGE / 2.0);
            let at = Rect::from_min_size(corner, Vec2::splat(IMAGE));
            let back = if chosen == Some(i) {
                palette(ui.visuals()).soft_accent
            } else {
                palette(ui.visuals()).background
            };
            if !paint_image(app, ui, i, image, at, back, &mut budget) {
                placeholder(ui, at);
                let name = format!("{} (no preview)", text.title);
                ui.ctx()
                    .accesskit_node_builder(r.id, |n| n.set_label(name.as_str()));
            }
        }
        let menu = row_menu(ui, &r, |ui, focus| row_menu_entries(ui, false, focus));
        if menu.opened {
            opened = Some(i);
        }
        if let Some(action) = menu.action {
            act = Some((i, Act::Menu(action)));
        }
        if r.drag_started() {
            act = Some((i, Act::Drag));
        }
        if let Some(p) = pointer {
            let below = p.y >= rect.bottom() && i + 1 == count;
            let y = match p.y >= rect.center().y {
                true => (SlotPlace::After, rect.bottom()),
                false => (SlotPlace::Before, rect.top()),
            };
            if below || rect.y_range().contains(p.y) {
                slot = Some((
                    i,
                    y.0,
                    DropMark::Line {
                        x: rect.x_range(),
                        y: y.1,
                    },
                ));
            }
        }
        r
    });
    if budget == 0 {
        // Images are still waiting for their turn.
        ui.ctx().request_repaint();
    }
    if let Some(i) = out.chosen.or(opened)
        && (chosen != Some(i) || opened.is_some())
    {
        app.select_row_of_list(i);
        ui.ctx().request_repaint();
    }
    if out.click || out.enter {
        app.columns.details = app.here.selection.is_some();
        app.columns.to_fields = out.enter && app.columns.details;
        ui.ctx().request_repaint();
    }
    if let Some((i, act)) = act {
        let sel = app.list.rows[i].sel.clone();
        match act {
            Act::Menu(action) => app.run_row_action(ui.ctx(), sel, action),
            Act::Drag => {
                let (file, range) = (sel.file, sel.range);
                let dragged = Dragged::Entry(SourceRef { file, range });
                app.start_drag(ui.ctx(), dragged, DragFrom::Text);
            }
        }
    }
    if let (Some(payload), Some((i, place, mark))) = (payload, slot) {
        let sel = app.list.rows[i].sel.clone();
        if let Some(target) = app.text_slot(&sel, place) {
            drop_feedback(app, ui, &payload, target, mark);
        }
    }
}

/// Paints the image `name` of row `i`; `false` when it can't be drawn.
fn paint_image(
    app: &mut App,
    ui: &egui::Ui,
    i: usize,
    name: &str,
    at: Rect,
    back: Color32,
    budget: &mut usize,
) -> bool {
    let sel = &app.list.rows[i].sel;
    let icon = app
        .preview
        .icon(app.system.as_ref(), &sel.file, sel.range, Some(name));
    let Some(icon) = icon else { return true };
    let colors = [back, palette(ui.visuals()).text];
    !matches!(
        paint_budgeted(app, ui, at, &icon, colors, budget),
        Painted::Failed
    )
}

/// A crossed box where an image cannot be drawn.
fn placeholder(ui: &egui::Ui, rect: Rect) {
    let stroke = Stroke::new(1.0, palette(ui.visuals()).muted);
    let (p, r) = (ui.painter(), rect.shrink(2.0));
    p.rect_stroke(r, 2.0, stroke, StrokeKind::Inside);
    let cross = r.shrink(4.0);
    p.line_segment([cross.left_top(), cross.right_bottom()], stroke);
    p.line_segment([cross.right_top(), cross.left_bottom()], stroke);
}
