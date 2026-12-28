//! The gradient-stop editor of `background.gradient.stop`: a bar painted with the stops, a
//! handle per stop (drag it or use Left and Right to move its offset, click to select it), and for the selected stop its
//! colour, its opacity and Remove; Add inserts a stop at 50 %.
//!
//! Drawing never edits: a change is asked for only by a gesture. A handle drag commits as typing
//! (one undo step per drag), adding and removing as other edits. The selected stop is remembered
//! in egui's memory, not in the document.

use eframe::egui::{
    self, Button, Checkbox, Color32, EventFilter, Key, Modifiers, Pos2, Rect, Sense, Shape, Slider,
    SliderClamping, Stroke, Vec2, WidgetInfo,
};
use nss_eval::Rgba;
use nss_model::form::{Literal, Stop};
use nss_model::literal::parse_color;
use nss_preview::{Gradient, GradientShape};

use super::FieldKey;
use super::fields::value_id;
use super::rows::focus_editor;
use super::widgets::{Change, color_field};
use crate::app::App;
use crate::document::EditKind;
use crate::ui::focus_ring;
use crate::ui::number::NumberField;
use crate::ui::preview::gradient_mesh;
use crate::ui::style::{add_slider, palette};

const BAR_HEIGHT: f32 = 22.0;
const HANDLE: Vec2 = Vec2::new(12.0, 14.0);
/// How large a handle is to the pointer, where the next one leaves it the room.
const TARGET: f32 = 24.0;
/// Where Add puts a stop, as a fraction of the bar.
const NEW_STOP_AT: f64 = 0.5;

/// The editor for `stops`; the change a gesture asked for. `key` identifies the field (the
/// selected stop is remembered per field).
pub(super) fn editor(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    stops: &[Stop],
) -> Option<Change> {
    let selected_id = value_id(key).with("gradient selected stop");
    let selected = ui
        .data(|d| d.get_temp::<usize>(selected_id))
        .unwrap_or(0)
        .min(stops.len().saturating_sub(1));
    let mut change = None;
    let mut select = selected;
    ui.vertical(|ui| {
        let width = ui.available_width().clamp(160.0, 280.0);
        // The bar is inset so a handle at either end lies wholly inside the form, clear of the
        // floating scroll bar on the right.
        let left = HANDLE.x / 2.0;
        let right = HANDLE.x / 2.0 + ui.spacing().scroll.bar_width;
        let (outer, _) = ui.allocate_exact_size(Vec2::new(width, BAR_HEIGHT), Sense::hover());
        let bar = Rect::from_min_max(
            Pos2::new(outer.min.x + left, outer.min.y),
            Pos2::new(outer.max.x - right, outer.max.y),
        );
        paint_bar(ui, bar, stops);
        let (strip, _) = ui.allocate_exact_size(Vec2::new(width, HANDLE.y), Sense::hover());
        if let Some(c) = handles(app, ui, key, bar, strip, stops, &mut select) {
            change = Some(c);
        }
        let Some(stop) = stops.get(select) else {
            return;
        };
        if let Some(c) = selected_stop(app, ui, key, stops, select, stop) {
            change = Some(c);
        }
        ui.horizontal(|ui| {
            if ui.button("Add stop").clicked() {
                app.end_typing();
                let (index, new) = with_added(stops);
                select = index;
                change = Some(stops_change(EditKind::Other, new));
            }
            let removable = stops.len() > 1;
            if ui
                .add_enabled(removable, Button::new("Remove stop"))
                .clicked()
            {
                app.end_typing();
                let mut new = stops.to_vec();
                new.remove(select);
                select = select.min(new.len() - 1);
                change = Some(stops_change(EditKind::Other, new));
            }
        });
    });
    if select != selected {
        ui.data_mut(|d| d.insert_temp(selected_id, select));
    }
    change
}

fn stops_change(kind: EditKind, stops: Vec<Stop>) -> Change {
    Change::to(kind, Literal::Stops(stops))
}

/// A stop's position along the bar, 0 to 1: an offset above 1 is a percentage.
fn position(offset: f64) -> f64 {
    let p = if offset > 1.0 { offset / 100.0 } else { offset };
    p.clamp(0.0, 1.0)
}

/// The offset to write for `stop` moved to `pos` (0 to 1): in the unit it is written in
/// (percent above 1, else a fraction), to two decimals.
fn offset_at(stop: &Stop, pos: f64) -> f64 {
    let percent = (pos * 100.0).round();
    if stop.offset > 1.0 && percent > 1.0 {
        percent
    } else {
        percent / 100.0
    }
}

/// The colour of a stop as painted: its token with the opacity (percent) applied to its alpha.
fn stop_rgba(stop: &Stop) -> Rgba {
    let [r, g, b, a] = parse_color(&stop.color).unwrap_or([0, 0, 0, 255]);
    let pct = stop.opacity.map_or(100, |o| o.clamp(0.0, 100.0) as u32);
    Rgba {
        r,
        g,
        b,
        a: (u32::from(a) * pct / 100) as u8,
    }
}

fn paint_bar(ui: &egui::Ui, bar: Rect, stops: &[Stop]) {
    let painter = ui.painter_at(bar);
    // A checkerboard shows through translucent stops.
    const CELL: f32 = 6.0;
    let mut y = 0;
    while bar.min.y + y as f32 * CELL < bar.max.y {
        let mut x = 0;
        while bar.min.x + x as f32 * CELL < bar.max.x {
            let gray = if (x + y) % 2 == 0 { 200 } else { 150 };
            let cell = Rect::from_min_size(
                bar.min + Vec2::new(x as f32 * CELL, y as f32 * CELL),
                Vec2::splat(CELL),
            );
            painter.rect_filled(cell, 0.0, Color32::from_gray(gray));
            x += 1;
        }
        y += 1;
    }
    let mut sorted: Vec<(f32, Rgba)> = stops
        .iter()
        .map(|s| (position(s.offset) as f32, stop_rgba(s)))
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let gradient = Gradient {
        shape: GradientShape::Linear {
            x1: 0.0,
            x2: 1.0,
            y1: 0.0,
            y2: 0.0,
        },
        stops: sorted,
    };
    painter.add(Shape::mesh(gradient_mesh(bar, &gradient)));
    painter.rect_stroke(
        bar,
        0.0,
        ui.visuals().widgets.noninteractive.fg_stroke,
        egui::StrokeKind::Inside,
    );
}

/// The handles below the bar: clicking selects, dragging moves the stop (typing).
fn handles(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    bar: Rect,
    strip: Rect,
    stops: &[Stop],
    select: &mut usize,
) -> Option<Change> {
    let mut change = None;
    let x_of = |stop: &Stop| bar.min.x + position(stop.offset) as f32 * bar.width();
    for (i, stop) in stops.iter().enumerate() {
        let x = x_of(stop);
        let rect = Rect::from_center_size(Pos2::new(x, strip.center().y), HANDLE);
        let id = value_id(key).with(("gradient handle", i));
        let mut response = ui.interact(
            target(rect, stops.iter().map(x_of)),
            id,
            Sense::click_and_drag(),
        );
        let name = format!("gradient stop {}", i + 1);
        let percent = position(stop.offset) * 100.0;
        focus_editor(app, ui, key, &response);
        response.widget_info(|| WidgetInfo::slider(true, percent, &name));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_selected(i == *select);
        });
        if response.drag_started() || response.clicked() || response.gained_focus() {
            app.end_typing();
            *select = i;
        }
        // Left and Right move the focused stop by 1 %.
        if response.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    EventFilter {
                        horizontal_arrows: true,
                        ..EventFilter::default()
                    },
                );
            });
            let (left, right) = ui.input_mut(|i| {
                (
                    i.count_and_consume_key(Modifiers::NONE, Key::ArrowLeft),
                    i.count_and_consume_key(Modifiers::NONE, Key::ArrowRight),
                )
            });
            let steps = right as f64 - left as f64;
            let offset = offset_at(stop, ((percent + steps) / 100.0).clamp(0.0, 1.0));
            if steps != 0.0 && offset != stop.offset {
                let mut new = stops.to_vec();
                new[i].offset = offset;
                change = Some(stops_change(EditKind::Typing, new));
            }
        }
        if response.dragged()
            && let Some(p) = response.interact_pointer_pos()
        {
            // It moves with the pointer from where it was taken.
            let grip = id.with("grip");
            if response.drag_started() {
                let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
                ui.data_mut(|d| d.insert_temp(grip, from.x - x));
            }
            let grip = ui.data(|d| d.get_temp::<f32>(grip)).unwrap_or(0.0);
            let pos = f64::from(((p.x - grip - bar.min.x) / bar.width().max(1.0)).clamp(0.0, 1.0));
            let offset = offset_at(stop, pos);
            if offset != stop.offset {
                let mut new = stops.to_vec();
                new[i].offset = offset;
                change = Some(stops_change(EditKind::Typing, new));
            }
        }
        let rgba = stop_rgba(stop);
        let fill = Color32::from_rgb(rgba.r, rgba.g, rgba.b);
        let (painter, inside) = (ui.painter(), egui::StrokeKind::Inside);
        painter.rect_filled(rect, 2.0, fill);
        if i == *select {
            // With a gap: the stop may have the ring's own colour.
            let p = palette(ui.visuals());
            painter.rect_stroke(rect, 2.0, Stroke::new(2.0, p.accent), inside);
            painter.rect_stroke(rect.shrink(2.0), 1.0, Stroke::new(1.0, p.field), inside);
        } else {
            painter.rect_stroke(rect, 2.0, ui.visuals().widgets.inactive.bg_stroke, inside);
        }
        response.rect = rect;
        focus_ring(ui, &response);
    }
    change
}

/// Where the pointer takes the handle drawn at `rect`: up to the middle between it and the ones
/// beside it, `all` by their places, and up into the bar rather than down to the next row.
fn target(rect: Rect, all: impl Iterator<Item = f32>) -> Rect {
    let x = rect.center().x;
    let (mut left, mut right) = (TARGET / 2.0, TARGET / 2.0);
    for other in all {
        let half = (other - x).abs() / 2.0;
        if other < x {
            left = left.min(half);
        } else if other > x {
            right = right.min(half);
        }
    }
    // What is drawn can always be taken.
    let (left, right) = (left.max(HANDLE.x / 2.0), right.max(HANDLE.x / 2.0));
    Rect::from_min_max(
        Pos2::new(x - left, rect.max.y - TARGET),
        Pos2::new(x + right, rect.max.y),
    )
}

/// The selected stop: its colour, its opacity (a box to set it, then 0 to 100).
fn selected_stop(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    stops: &[Stop],
    i: usize,
    stop: &Stop,
) -> Option<Change> {
    let mut change = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("Stop {}", i + 1));
        if let Some(c) = color_field(app, ui, key, "gradient stop color", &stop.color) {
            let mut new = stops.to_vec();
            new[i].color = c;
            change = Some(stops_change(EditKind::Typing, new));
        }
        ui.label("Opacity");
        let mut has_opacity = stop.opacity.is_some();
        let toggled = ui
            .name_inputs("gradient stop opacity set", |ui| {
                ui.add(Checkbox::without_text(&mut has_opacity))
            })
            .changed();
        if toggled {
            app.end_typing();
            let mut new = stops.to_vec();
            new[i].opacity = has_opacity.then_some(100.0);
            change = Some(stops_change(EditKind::Other, new));
        }
        if let Some(o) = stop.opacity {
            // Drawing leaves the value as written (50.5, 150): only a user's edit is clamped
            // to 0..=100 and rounded.
            let mut v = o;
            let name = "gradient stop opacity";
            let slid = ui.name_inputs(name, |ui| {
                let slider = Slider::new(&mut v, 0.0..=100.0)
                    .integer()
                    .clamping(SliderClamping::Edits)
                    .show_value(false);
                add_slider(ui, slider)
            });
            let typed = ui.name_inputs(format!("{name} number"), |ui| {
                let field = NumberField::new(&mut v, 0.1).whole(true).range(0.0..=100.0);
                ui.add(field.with(|f| f.clamp_existing_to_range(false)))
            });
            let response = slid | typed;
            if response.drag_started() || response.clicked() || response.gained_focus() {
                app.end_typing();
            }
            if response.changed() && v != o {
                let mut new = stops.to_vec();
                new[i].opacity = Some(v.round().clamp(0.0, 100.0));
                change = Some(stops_change(EditKind::Typing, new));
            }
        }
    });
    change
}

/// `stops` with one more at 50 %, coloured by interpolating its neighbours (or copying the only
/// one), written before the first stop beyond 50 % (else last); with its index.
fn with_added(stops: &[Stop]) -> (usize, Vec<Stop>) {
    let rgba = |s: &Stop| parse_color(&s.color).unwrap_or([0, 0, 0, 255]);
    let below = stops
        .iter()
        .enumerate()
        .filter(|(_, s)| position(s.offset) <= NEW_STOP_AT)
        .max_by(|a, b| position(a.1.offset).total_cmp(&position(b.1.offset)));
    let above = stops
        .iter()
        .filter(|s| position(s.offset) >= NEW_STOP_AT)
        .min_by(|a, b| position(a.offset).total_cmp(&position(b.offset)));
    let color = match (below.map(|(_, s)| s), above) {
        (Some(lo), Some(hi)) => {
            let (p, q) = (position(lo.offset), position(hi.offset));
            let t = if q > p {
                (NEW_STOP_AT - p) / (q - p)
            } else {
                0.0
            };
            let (a, b) = (rgba(lo), rgba(hi));
            let mix = |i: usize| {
                (f64::from(a[i]) + (f64::from(b[i]) - f64::from(a[i])) * t).round() as u8
            };
            [mix(0), mix(1), mix(2), mix(3)]
        }
        (Some(s), None) | (None, Some(s)) => rgba(s),
        (None, None) => [0, 0, 0, 255],
    };
    let color = if color[3] == 255 {
        format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
    } else {
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            color[0], color[1], color[2], color[3]
        )
    };
    let percent = stops.iter().any(|s| s.offset > 1.0);
    let index = stops
        .iter()
        .position(|s| position(s.offset) > NEW_STOP_AT)
        .unwrap_or(stops.len());
    let mut new = stops.to_vec();
    new.insert(
        index,
        Stop {
            offset: if percent {
                NEW_STOP_AT * 100.0
            } else {
                NEW_STOP_AT
            },
            color,
            opacity: None,
        },
    );
    (index, new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(offset: f64, color: &str) -> Stop {
        Stop {
            offset,
            color: color.into(),
            opacity: None,
        }
    }

    #[test]
    fn added_stop_interpolates_its_neighbours() {
        let (i, new) = with_added(&[stop(0.0, "#000000"), stop(1.0, "#ffffff")]);
        assert_eq!(i, 1);
        assert_eq!(new.len(), 3);
        assert_eq!(new[1].offset, 0.5);
        assert_eq!(new[1].color, "#808080");
    }

    #[test]
    fn added_stop_beside_one_neighbour_copies_it() {
        let (i, new) = with_added(&[stop(0.0, "#102030"), stop(0.25, "#405060")]);
        assert_eq!((i, new[2].color.as_str()), (2, "#405060"));
        let (i, new) = with_added(&[stop(0.75, "#102030")]);
        assert_eq!(
            (i, new[0].offset, new[0].color.as_str()),
            (0, 0.5, "#102030")
        );
        let (i, new) = with_added(&[stop(0.8, "#102030"), stop(1.0, "#405060")]);
        assert_eq!((i, new[0].offset), (0, 0.5));
        assert_eq!(new[0].color, "#102030");
    }

    #[test]
    fn offsets_keep_their_unit() {
        assert_eq!(offset_at(&stop(0.25, "#000"), 0.4), 0.4);
        assert_eq!(offset_at(&stop(50.0, "#000"), 0.4), 40.0);
        // 1 would read as 100 %.
        assert_eq!(offset_at(&stop(50.0, "#000"), 0.01), 0.01);
    }
}
