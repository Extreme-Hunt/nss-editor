//! The Shell install the app knows: how it is found, and what follows when it changes.

use std::path::PathBuf;
use std::sync::Arc;

use crate::config::Settings;
use crate::fonts::ShellFont;
use crate::install::{Elevate, Install, Live, active_project, live};
use crate::projects::same_folder;
use crate::recovery::{Recovery, remove_old_plans};
use crate::ui;
use crate::workspace::Workspace;

use super::App;

impl App {
    /// Sets the detected Shell install (the caller detects it; see `install::detect`).
    pub fn with_install(mut self, install: Option<Install>) -> App {
        self.install = install;
        self.load_shell_font();
        self.refresh_install_detected();
        self.refresh_active();
        self
    }

    /// Sets the folder for the link history, relink plans, backups and the recovery copy. Unsaved
    /// changes an earlier session left there are offered, and what nobody needs of it is deleted.
    pub fn with_data_dir(mut self, dir: PathBuf) -> App {
        let recovery = Recovery::new(&dir);
        recovery.tidy();
        remove_old_plans(&dir);
        let (left, unreadable) = recovery.left_behind();
        unreadable.into_iter().for_each(|why| self.add_error(why));
        self.dialogs.recover = left.into_iter().next();
        self.recovery = Some(recovery);
        self.data_dir = Some(dir);
        self
    }

    /// Sets what runs relink plans as administrator (tests pass a fake that never elevates).
    pub fn with_elevator(mut self, elevator: Box<dyn Elevate>) -> App {
        self.elevator = Arc::from(elevator);
        self
    }

    /// Sets how the install is found again after the user changes the Install folder setting
    /// (`main` passes `install::detect` with the registry; tests a fake).
    pub fn with_detector(
        mut self,
        detector: impl Fn(&Settings) -> Option<Install> + 'static,
    ) -> App {
        self.detector = Box::new(detector);
        self
    }

    /// Sets how the install the elevated helper applies to is found (`main` passes
    /// `install::detect_for_helper`, which reads nothing the user can write; tests a fake).
    pub fn with_helper_detector(mut self, detector: impl Fn() -> Option<Install> + 'static) -> App {
        self.helper_detector = Box::new(detector);
        self.refresh_install_detected();
        self
    }

    /// Whether the install is the one the elevated helper finds (registered for all users, or in
    /// the default folder), the only one it applies to: Apply, Switch back and Restart Explorer
    /// need it. A hand-picked folder, or one a per-user registration names, counts when it is
    /// that same folder.
    pub(crate) fn install_is_detected(&self) -> bool {
        self.install_detected
    }

    /// Recomputes [`install_is_detected`](Self::install_is_detected). This reads the
    /// registry, so it runs when the install or detector changes, not every frame.
    pub(super) fn refresh_install_detected(&mut self) {
        self.install_detected = self
            .install
            .as_ref()
            .is_some_and(|i| (self.helper_detector)().is_some_and(|d| same_folder(&d.dir, &i.dir)));
    }

    /// Reads Shell's glyph font from the install's `shell.dll` (read as data, never loaded);
    /// without an install or the font, glyphs use the Segoe icon fonts.
    pub(super) fn load_shell_font(&mut self) {
        self.shell_font = self
            .install
            .as_ref()
            .and_then(|i| ShellFont::load(&i.dir.join("shell.dll")))
            .map(Arc::new);
    }

    /// Replaces the detected Shell install (e.g. after the user picks another).
    pub fn set_install(&mut self, install: Option<Install>) {
        self.install = install;
        self.load_shell_font();
        // The recorded length was of the old install's shell.log.
        self.shell_log.forget_mark();
        self.refresh_install_detected();
        self.refresh_active();
        ui::apply::install_changed(self);
    }

    /// Reads the install's state again: the registry's `config` override (through the
    /// detector, for this install's folder) and whether Shell loads the open project (one link
    /// read). Shell or another program may have changed either since; More calls
    /// this as it opens.
    pub(crate) fn refresh_install_state(&mut self) {
        if let Some(install) = &mut self.install {
            let settings = Settings {
                install_dir: Some(install.dir.clone()),
                ..Settings::default()
            };
            if let Some(found) = (self.detector)(&settings)
                && same_folder(&found.dir, &install.dir)
            {
                install.config_override = found.config_override;
            }
        }
        self.refresh_active();
    }

    /// Recomputes which project Shell loads and whether it is the open one. This reads the
    /// install's links, so it runs when the install or the project's files change, after an Apply
    /// and when the window gets the focus (something else may have changed the links), not every
    /// frame.
    pub fn refresh_active(&mut self) {
        self.live = live(self.install.as_ref(), self.ws.as_ref().map(Workspace::root));
        self.active_project = self.install.as_ref().and_then(active_project);
    }

    /// How the open project relates to what Shell loads.
    pub fn live(&self) -> &Live {
        &self.live
    }

    pub(crate) fn is_live(&self) -> bool {
        matches!(self.live, Live::Yes { .. })
    }

    /// The detected Shell install, when there is one.
    pub fn install(&self) -> Option<&Install> {
        self.install.as_ref()
    }
}
