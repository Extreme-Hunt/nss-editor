//! While the user waits (see `app::busy`): nothing behind can be used, and what takes longer than a
//! moment says what it is, how far it is, and can be cancelled.

use std::time::Duration;

use eframe::egui::{self, Color32, Frame, Key, Modal};

use crate::app::App;
use crate::app::busy::What;
use crate::ui::direction::shown;
use crate::ui::{dialog, shown_path};

/// How long it can take before it is worth a word: a dialog for a moment only flickers.
const A_MOMENT: Duration = Duration::from_millis(300);
/// How often the number of files is brought up to date.
const COUNT_EVERY: Duration = Duration::from_millis(100);

pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    let Some(busy) = &app.busy else { return };
    let about = busy.about();
    let waited = busy.since.elapsed();
    let keeps_open = busy.keeps_open;
    if about.is_some() && waited < A_MOMENT && !keeps_open {
        ctx.request_repaint_after(A_MOMENT - waited);
    }
    let Some(about) = about.filter(|_| waited >= A_MOMENT || keeps_open) else {
        // Takes the input, out of sight.
        Modal::new(egui::Id::unique("busy_shield"))
            .backdrop_color(Color32::TRANSPARENT)
            .frame(Frame::NONE)
            .show(ctx, |_| {});
        return;
    };
    ctx.request_repaint_after(COUNT_EVERY);
    // The dialog takes the key.
    let escape = ctx.input(|i| i.key_pressed(Key::Escape));
    let (cancel, dismissed) = dialog::show(ctx, "busy", about.heading, 480.0, |ui| {
        ui.set_min_width(ui.available_width());
        dialog::scroll(ui, |ui| {
            match &about.what {
                What::Dialog => {
                    ui.label(
                        "Windows has not opened its file dialog yet. A drive or network folder \
                         that doesn't answer can hold it up. You can wait, or cancel and try again.",
                    );
                }
                What::Opening(path) => {
                    ui.label(shown(ui, egui::RichText::new(shown_path(path)).monospace()));
                }
                What::Copying(to, files) => {
                    ui.label(shown(ui, egui::RichText::new(shown_path(to)).monospace()));
                    ui.label(match files {
                        Some((done, all)) => format!("{done} of {all} files"),
                        None => "Counting the files…".into(),
                    });
                }
            }
            if keeps_open {
                ui.label("The window can close once this is done or cancelled.");
            }
        });
        dialog::footer(ui, |ui| {
            let cancel = ui.button("Cancel");
            dialog::focus_safe(ui, &cancel);
            cancel.clicked()
        })
    });
    // Not by a click beside it: that would throw away what a long copy did.
    if cancel || (dismissed && escape) {
        app.cancel_busy();
    }
}
