//! The Reload Shell prompt and `shell.log`. The prompt records the log's length when it opens;
//! "Check shell.log" (and, after "Restart Explorer", a check 3 s after it started) reads the
//! lines Shell wrote since then into the problems list.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::app::App;
use crate::install::new_log_lines;
use crate::ui::over::main_button;
use crate::ui::{apply, dialog};

/// How long after Explorer's restart started the log is checked.
pub(crate) const RESTART_CHECK_DELAY: Duration = Duration::from_secs(3);

/// What the session knows about `shell.log` and Reload.
#[derive(Default)]
pub(crate) struct ShellLog {
    /// The log and its length when the Reload prompt last opened.
    mark: Option<(PathBuf, u64)>,
    /// The lines found by the last check, shown in the problems list.
    pub lines: Vec<String>,
    /// The Restart Explorer request running on its thread.
    restarting: Option<Receiver<io::Result<()>>>,
    /// When to check the log after a restart.
    check_at: Option<Instant>,
    /// The install's links were changed, and the prompt has not been open since.
    pub owed: bool,
    /// "Don't ask again after saving", ticked this session.
    pub dont_ask_after_save: bool,
}

impl ShellLog {
    /// Whether "Check shell.log" has a length to read from.
    pub(crate) fn can_check(&self) -> bool {
        self.mark.is_some()
    }

    /// Forgets the recorded log (the install changed): "Check shell.log" needs the prompt
    /// again, and a scheduled check is dropped.
    pub(crate) fn forget_mark(&mut self) {
        self.mark = None;
        self.check_at = None;
    }
}

/// Opens the prompt (when there is an install), recording the log's length now: a missing
/// log has length 0.
pub(crate) fn open(app: &mut App) {
    app.shell_log.owed = false;
    let Some(install) = app.install.as_ref() else {
        return;
    };
    let log = install.dir.join("shell.log");
    let len = std::fs::metadata(&log).map_or(0, |m| m.len());
    app.shell_log.mark = Some((log, len));
    app.dialogs.reload = true;
}

/// Opens the prompt when the install changed and nobody was asked yet: where a page or dialog that
/// changes it, or leads to one, ends.
pub(crate) fn open_if_owed(app: &mut App) {
    if app.shell_log.owed {
        open(app);
    }
}

/// Reads the lines written since the mark into the problems list (replacing the last
/// check's), and says how many in the status bar.
pub(crate) fn check(app: &mut App) {
    let Some((log, len)) = app.shell_log.mark.clone() else {
        return;
    };
    match new_log_lines(&log, len) {
        Ok(lines) => {
            app.status_note = Some(match lines.len() {
                0 => "shell.log: no new lines".to_string(),
                1 => "shell.log: 1 new line".to_string(),
                n => format!("shell.log: {n} new lines"),
            });
            app.shell_log.lines = lines;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            app.shell_log.lines.clear();
            app.status_note = Some(format!("There is no {}", log.display()));
        }
        Err(e) => {
            app.shell_log.lines.clear();
            app.status_error = Some(format!("Could not read {}: {e}", log.display()));
        }
    }
}

/// Each frame: the outcome of a running restart, and the check it scheduled.
pub(crate) fn tick(app: &mut App, ctx: &egui::Context) {
    if let Some(rx) = &app.shell_log.restarting {
        match rx.try_recv() {
            Ok(result) => {
                app.shell_log.restarting = None;
                match result {
                    Ok(()) => {
                        app.shell_log.check_at = Some(Instant::now() + RESTART_CHECK_DELAY);
                        app.status_note =
                            Some("Restarting Explorer; shell.log is checked in 3 seconds".into());
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                        app.status_note = Some("Restart Explorer cancelled".into());
                    }
                    Err(e) => app.status_error = Some(format!("Could not restart Explorer: {e}")),
                }
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            Err(TryRecvError::Disconnected) => {
                app.shell_log.restarting = None;
                app.status_error = Some("Could not restart Explorer: the thread stopped".into());
            }
        }
    }
    if let Some(at) = app.shell_log.check_at {
        let now = Instant::now();
        if now >= at {
            app.shell_log.check_at = None;
            check(app);
        } else {
            ctx.request_repaint_after(at - now);
        }
    }
}

/// Whether Explorer may be restarted through this install's `shell.exe`: only the install the
/// relink helper applies to. A program from any other folder (hand-picked, or named by a
/// per-user registration) is never run elevated.
fn can_restart(app: &App) -> bool {
    app.install_is_detected()
}

/// Starts `<install>\shell.exe -restart` through the elevator, on a thread (UAC asks).
fn restart_explorer(app: &mut App, ctx: &egui::Context) {
    if !can_restart(app) {
        return;
    }
    let Some(install) = app.install.as_ref() else {
        return;
    };
    let shell_exe = install.dir.join("shell.exe");
    let (tx, rx) = mpsc::channel();
    let elevator = Arc::clone(&app.elevator);
    let owner = app.owner_window;
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(elevator.restart_explorer(&shell_exe, owner));
        ctx.request_repaint();
    });
    app.shell_log.check_at = None;
    app.shell_log.restarting = Some(rx);
}

enum Choice {
    Myself,
    Restart,
    Check,
}

fn buttons(app: &App, ui: &mut egui::Ui) -> Option<Choice> {
    let myself = main_button(ui, "I'll Ctrl+right-click myself", None);
    dialog::focus_safe(ui, &myself);
    let running = app.shell_log.restarting.is_some();
    let restart = ui
        .add_enabled(
            !running && can_restart(app),
            egui::Button::new("Restart Explorer"),
        )
        .on_hover_text("Runs shell.exe -restart as administrator")
        .on_disabled_hover_text(if running {
            "Explorer is being restarted"
        } else {
            apply::NOT_DETECTED
        });
    let check = ui
        .button("Check shell.log")
        .on_hover_text("Shows the lines Shell wrote since this prompt opened");
    match () {
        () if myself.clicked() => Some(Choice::Myself),
        () if restart.clicked() => Some(Choice::Restart),
        () if check.clicked() => Some(Choice::Check),
        () => None,
    }
}

pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    if !app.dialogs.reload {
        return;
    }
    let mut dont_ask = app.shell_log.dont_ask_after_save;
    let (choice, dismissed) = dialog::show(ctx, "reload_shell", "Reload Shell", 480.0, |ui| {
        dialog::scroll(ui, |ui| {
            ui.label(
                "Shell reads the config when it loads. Ctrl+right-click to reload it, or restart \
                 Explorer.",
            );
            ui.checkbox(&mut dont_ask, "Don't ask again after saving (this session)");
        });
        dialog::footer(ui, |ui| buttons(app, ui))
    });
    app.shell_log.dont_ask_after_save = dont_ask;
    match choice {
        // Only closes the prompt.
        Some(Choice::Myself) => app.dialogs.reload = false,
        Some(Choice::Restart) => {
            app.dialogs.reload = false;
            restart_explorer(app, ctx);
        }
        Some(Choice::Check) => {
            app.dialogs.reload = false;
            check(app);
        }
        None if dismissed => app.dialogs.reload = false,
        None => {}
    }
}
