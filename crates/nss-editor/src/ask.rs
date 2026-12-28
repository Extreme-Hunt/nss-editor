//! Windows' own windows to choose a file or a folder. They block the thread they are opened on, so
//! that is never the window's (see `app::busy`).

use std::path::PathBuf;

/// What to choose. `types` are extensions, `name` what they are together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    Folder,
    File {
        name: &'static str,
        types: &'static [&'static str],
    },
    /// Where to write a file, `file` when nothing else is typed.
    Save {
        name: &'static str,
        types: &'static [&'static str],
        file: &'static str,
    },
}

/// The app's seam: tests pass one that answers without a window.
pub trait AskPath: Send + Sync {
    /// The answer, `None` when the user cancels. `owner` is the raw handle (HWND) of the app's
    /// window, when known: it takes no input meanwhile.
    fn ask(&self, question: Question, owner: Option<isize>) -> Option<PathBuf>;
}

/// Windows' own.
pub struct RealAsk;

impl AskPath for RealAsk {
    fn ask(&self, question: Question, owner: Option<isize>) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new();
        #[cfg(windows)]
        if let Some(owner) = owner.and_then(std::num::NonZeroIsize::new) {
            dialog = dialog.set_parent(&Owner(owner));
        }
        #[cfg(not(windows))]
        let _ = owner;
        match question {
            Question::Folder => dialog.pick_folder(),
            Question::File { name, types } => dialog.add_filter(name, types).pick_file(),
            Question::Save { name, types, file } => dialog
                .add_filter(name, types)
                .set_file_name(file)
                .save_file(),
        }
    }
}

/// A window by its HWND, as rfd wants it.
#[cfg(windows)]
struct Owner(std::num::NonZeroIsize);

#[cfg(windows)]
mod owner {
    use super::Owner;
    use raw_window_handle::{
        DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
        Win32WindowHandle, WindowHandle,
    };

    impl HasWindowHandle for Owner {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let window = RawWindowHandle::Win32(Win32WindowHandle::new(self.0));
            // SAFETY: only the number is passed on. Windows checks it, so one of a window that is
            // gone means a dialog without an owner or none at all.
            Ok(unsafe { WindowHandle::borrow_raw(window) })
        }
    }

    impl HasDisplayHandle for Owner {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::windows())
        }
    }
}
