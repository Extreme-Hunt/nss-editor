//! Windows' own windows to choose a file or a folder. They block the thread they are opened on, so
//! that is never the window's (see `app::busy`).
//!
//! `IFileDialog` is called here, not through a crate that hides it: one that could not be opened is
//! told from one the user cancelled, whether it is in sight is known, and one that comes too late is
//! closed.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use crate::work::Progress;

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
    /// window, when known: it takes no input meanwhile. Says through `progress` when the user can
    /// see the question, and takes it back once nobody waits for the answer.
    fn ask(
        &self,
        question: Question,
        owner: Option<isize>,
        progress: &Arc<Progress>,
    ) -> io::Result<Option<PathBuf>>;
}

/// Windows' own.
pub struct RealAsk;

impl AskPath for RealAsk {
    #[cfg(windows)]
    fn ask(
        &self,
        question: Question,
        owner: Option<isize>,
        progress: &Arc<Progress>,
    ) -> io::Result<Option<PathBuf>> {
        dialog::ask(question, owner, progress)
    }

    #[cfg(not(windows))]
    fn ask(&self, _: Question, _: Option<isize>, _: &Arc<Progress>) -> io::Result<Option<PathBuf>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Lets the window `owner` take input again: Windows takes that from it for as long as it opens a
/// dialog, however long that is.
pub(crate) fn let_go(owner: Option<isize>) {
    #[cfg(windows)]
    if let Some(owner) = owner {
        // SAFETY: no memory is passed; Windows checks the handle.
        unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(owner as _, 1);
        }
    }
    #[cfg(not(windows))]
    let _ = owner;
}

#[cfg(windows)]
mod dialog {
    use std::cell::RefCell;
    use std::ffi::OsString;
    use std::io;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::sync::Arc;

    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::Foundation::HWND as Owner;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::System::Ole::IOleWindow;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog,
        SIGDN_FILESYSPATH,
    };
    use windows::core::{HSTRING, Interface, PCWSTR, Result};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowThreadProcessId, IsWindowVisible, KillTimer, SetTimer,
    };

    use super::Question;
    use crate::work::Progress;

    /// How often it is looked whether the dialog is in sight and still wanted, in milliseconds.
    const LOOK_EVERY: u32 = 100;

    pub(super) fn ask(
        question: Question,
        owner: Option<isize>,
        progress: &Arc<Progress>,
    ) -> io::Result<Option<PathBuf>> {
        let _com = Com::start()?;
        // An error can hold a COM object: it is turned into one of ours while COM still runs.
        Ok(choose(question, owner, progress)?)
    }

    /// COM has to run on this thread.
    fn choose(
        question: Question,
        owner: Option<isize>,
        progress: &Arc<Progress>,
    ) -> Result<Option<PathBuf>> {
        let class = match question {
            Question::Save { .. } => FileSaveDialog,
            Question::Folder | Question::File { .. } => FileOpenDialog,
        };
        // SAFETY: the caller has COM run on this thread until everything made here is dropped, a
        // returned error included. The strings outlive the calls they are passed to, which copy them.
        unsafe {
            let dialog: IFileDialog = CoCreateInstance(&class, None, CLSCTX_INPROC_SERVER)?;
            let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM;
            match question {
                Question::Folder => options |= FOS_PICKFOLDERS,
                Question::File { name, types } => set_types(&dialog, name, types)?,
                Question::Save { name, types, file } => {
                    set_types(&dialog, name, types)?;
                    dialog.SetFileName(&HSTRING::from(file))?;
                }
            }
            dialog.SetOptions(options)?;
            if progress.go_on().is_err() {
                return Ok(None);
            }
            let watched = Watched::start(&dialog, progress);
            let shown = dialog.Show(owner.map(|owner| Owner(owner as _)));
            drop(watched);
            match shown {
                Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
                shown => shown?,
            }
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = OsString::from_wide(name.as_wide());
            CoTaskMemFree(Some(name.as_ptr().cast()));
            Ok(Some(path.into()))
        }
    }

    /// Shows only files of `types`; the first is added to a name that is typed without one.
    fn set_types(dialog: &IFileDialog, name: &str, types: &[&str]) -> Result<()> {
        let patterns: Vec<_> = types.iter().map(|t| format!("*.{t}")).collect();
        let (name, patterns) = (HSTRING::from(name), HSTRING::from(patterns.join(";")));
        let shown = COMDLG_FILTERSPEC {
            pszName: PCWSTR(name.as_ptr()),
            pszSpec: PCWSTR(patterns.as_ptr()),
        };
        // SAFETY: the strings outlive the calls, which copy them.
        unsafe {
            dialog.SetFileTypes(&[shown])?;
            match types.first() {
                Some(first) => dialog.SetDefaultExtension(&HSTRING::from(*first)),
                None => Ok(()),
            }
        }
    }

    /// COM on this thread, until it is dropped.
    struct Com;

    impl Com {
        fn start() -> Result<Com> {
            // SAFETY: no memory is passed; each success is followed by one `CoUninitialize`.
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                .ok()?;
            Ok(Com)
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: on the thread of the `CoInitializeEx` that succeeded.
            unsafe { CoUninitialize() }
        }
    }

    // The dialog that is open on this thread: a timer's function is passed nothing of ours.
    thread_local! {
        static OPEN: RefCell<Option<(IFileDialog, Arc<Progress>)>> = RefCell::default();
    }

    /// A timer that has [`look`] called while the dialog runs, which handles this thread's messages.
    struct Watched(usize);

    impl Watched {
        fn start(dialog: &IFileDialog, progress: &Arc<Progress>) -> Watched {
            OPEN.set(Some((dialog.clone(), progress.clone())));
            // SAFETY: a timer of this thread, without a window; `look` is a function of the program.
            Watched(unsafe { SetTimer(std::ptr::null_mut(), 0, LOOK_EVERY, Some(look)) })
        }
    }

    impl Drop for Watched {
        fn drop(&mut self) {
            // SAFETY: no memory is passed; the timer is this thread's.
            unsafe { KillTimer(std::ptr::null_mut(), self.0) };
            OPEN.take();
        }
    }

    /// Whether `window` is a visible one of this thread: until the dialog has its own, it gives that of
    /// its owner.
    pub(super) fn is_in_sight(window: HWND) -> bool {
        // SAFETY: no memory is passed; Windows checks the handle.
        unsafe {
            IsWindowVisible(window) != 0
                && GetWindowThreadProcessId(window, std::ptr::null_mut()) == GetCurrentThreadId()
        }
    }

    /// Says whether the dialog is in sight, and closes one whose answer nobody waits for any more.
    unsafe extern "system" fn look(_: HWND, _: u32, _: usize, _: u32) {
        // Not borrowed below: closing it can have messages handled, and so this called again.
        let Some((dialog, progress)) = OPEN.with_borrow(Clone::clone) else {
            return;
        };
        // SAFETY: on the thread the dialog was made on, while `ask` still holds it.
        unsafe {
            if progress.go_on().is_err() {
                let _ = dialog.Close(ERROR_CANCELLED.to_hresult());
                return;
            }
            let window = dialog.cast::<IOleWindow>().and_then(|d| d.GetWindow());
            progress.set_in_sight(window.is_ok_and(|w| is_in_sight(w.0)));
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// As the app's window is before the dialog is there.
    #[test]
    fn a_window_of_another_thread_is_not_the_dialog() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetDesktopWindow, IsWindowVisible};
        // SAFETY: neither is passed any memory.
        let (desktop, is_visible) = unsafe {
            let desktop = GetDesktopWindow();
            (desktop, IsWindowVisible(desktop) != 0)
        };
        assert!(is_visible && !dialog::is_in_sight(desktop));
    }

    #[test]
    fn a_question_nobody_waits_for_is_not_asked() {
        let progress = Arc::new(Progress::default());
        progress.stop();
        for question in [
            Question::Folder,
            Question::File {
                name: "Images",
                types: &["png", "ico"],
            },
            Question::Save {
                name: "Zip archive",
                types: &["zip"],
                file: "project.zip",
            },
        ] {
            assert_eq!(RealAsk.ask(question, None, &progress).unwrap(), None);
        }
        assert!(!progress.is_in_sight());
    }
}
