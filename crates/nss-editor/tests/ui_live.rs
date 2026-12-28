//! What a screen reader says by itself: notes and errors of the status bar, and what Apply came to.

mod common;

use common::*;
use eframe::egui::Key;
use eframe::egui::accesskit::Live;
use egui_kittest::kittest::Queryable;

#[test]
fn a_note_and_an_error_are_said_once() {
    let (td, mut h) = project(&[("shell.nss", b"item(title='a')\n")]);
    assert_eq!(live(&h), []);
    // An error: a project that isn't there.
    open_project(&mut h, &td.path().join("none"));
    let error = live(&h);
    assert_eq!(error.len(), 1, "{error:?}");
    assert_eq!(error[0].1, Live::Assertive);
    assert!(error[0].2.contains("Could not open"), "{error:?}");
    for _ in 0..3 {
        h.step();
        assert_eq!(live(&h), error);
    }
    // A note comes below it, and another error above: what was said stays the same message.
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, Key::Num1);
    h.run();
    open_more(&mut h, &["File", "Open active project"]);
    let both = live(&h);
    assert_eq!(both.len(), 2, "{both:?}");
    assert_eq!(both[0], error[0]);
    assert_eq!(both[1].1, Live::Polite);
    assert!(both[1].2.contains("No Shell install"), "{both:?}");
    // The error went, the note is still the same.
    h.get_by_label("Dismiss the error").click();
    h.run();
    assert_eq!(live(&h), both[1..]);
}
