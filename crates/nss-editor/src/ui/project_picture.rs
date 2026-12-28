//! The menu of a project that isn't open, to look at only. It is read in the background once the
//! project has been chosen for a moment, from nothing but the project's own files: nothing is
//! written, run or asked of the machine, and only what `shell.nss` imports is read, however large
//! its folder is.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use eframe::egui::{Context, FontFamily};
use nss_eval::{NoSystem, Value, builtin_scenarios};
use nss_model::project::{Project, SourceFile};
use nss_preview::{
    MenuNode, MenuTree, NodeKind, Panel, PreviewEnv, ResolvedTheme, THEME_BUDGET,
    build_menu_with_budget, resolve_theme_with_budget,
};

use crate::projects::same_folder;

/// How long a project has to be chosen before it is read: going through the list reads none.
const REST: Duration = Duration::from_millis(120);

/// What was read, without the parts of a [`MenuTree`] that can't go to another thread.
struct Read {
    menu: Vec<MenuNode>,
    /// The values of the project's own images that the menu uses.
    images: HashMap<String, Value>,
    theme: ResolvedTheme,
    note: Option<String>,
    is_open: bool,
}

/// The menu to draw.
pub(crate) struct ProjectMenu {
    pub tree: MenuTree,
    pub images: HashMap<String, Value>,
    pub theme: ResolvedTheme,
    /// What of the project could not be read.
    pub note: Option<String>,
    /// It is the project that is open.
    pub is_open: bool,
    /// The menu as it was last laid out, and with which font.
    pub drawn: RefCell<Option<(FontFamily, Option<Panel>)>>,
}

#[derive(Default)]
enum State {
    #[default]
    Waiting,
    Reading(Receiver<Result<Read, String>>),
    There(Box<ProjectMenu>),
    /// Why the project can't be opened either, as a sentence.
    Unreadable(String),
    Failed,
}

/// The menu of one project at a time.
#[derive(Default)]
pub(crate) struct ProjectPicture {
    of: PathBuf,
    since: Option<Instant>,
    /// Set for the thread when its result isn't wanted any more.
    stop: Arc<AtomicBool>,
    state: State,
}

impl ProjectPicture {
    /// The menu of `project`, or why there is none; `None` while it is being read.
    /// `open`: the folder of the open project; `budget`: the most time to spend on evaluating it.
    pub(crate) fn of(
        &mut self,
        project: &Path,
        open: Option<&Path>,
        budget: Option<Duration>,
        ctx: &Context,
    ) -> Option<Result<&ProjectMenu, &str>> {
        if self.of != project || self.since.is_none() {
            self.forget();
            self.of = project.to_path_buf();
            self.since = Some(Instant::now());
        }
        let rested = self.since.map_or(REST, |since| since.elapsed());
        match &self.state {
            State::Waiting if rested >= REST => self.read(open, budget, ctx),
            State::Waiting => ctx.request_repaint_after(REST - rested),
            State::Reading(result) => match result.try_recv() {
                Ok(Ok(read)) => {
                    self.state = State::There(Box::new(ProjectMenu {
                        tree: MenuTree::with_root(read.menu),
                        images: read.images,
                        theme: read.theme,
                        note: read.note,
                        is_open: read.is_open,
                        drawn: RefCell::default(),
                    }));
                }
                Ok(Err(why)) => self.state = State::Unreadable(why),
                Err(TryRecvError::Disconnected) => self.state = State::Failed,
                Err(TryRecvError::Empty) => {}
            },
            State::There(_) | State::Unreadable(_) | State::Failed => {}
        }
        match &self.state {
            State::There(menu) => Some(Ok(menu)),
            State::Unreadable(why) => Some(Err(why)),
            State::Failed => Some(Err("The menu could not be built.")),
            State::Waiting | State::Reading(_) => None,
        }
    }

    /// Why the project can't be opened, when that is known.
    pub(crate) fn unreadable(&self) -> Option<&str> {
        match &self.state {
            State::Unreadable(why) => Some(why),
            _ => None,
        }
    }

    /// Reads it again the next time it is asked for.
    pub(crate) fn forget(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        *self = ProjectPicture::default();
    }

    fn read(&mut self, open: Option<&Path>, budget: Option<Duration>, ctx: &Context) {
        let (send, result) = channel();
        let (root, stop, ctx) = (self.of.clone(), self.stop.clone(), ctx.clone());
        let open = open.map(Path::to_path_buf);
        let read = move || {
            let read = AssertUnwindSafe(|| read(&root, open.as_deref(), &stop, budget));
            if let Ok(Some(read)) = catch_unwind(read) {
                let _ = send.send(read);
            }
            // Without a result it has failed, unless nobody waits for one.
            drop(send);
            ctx.request_repaint();
        };
        let thread = std::thread::Builder::new().name("project picture".into());
        self.state = match thread.spawn(read) {
            Ok(_) => State::Reading(result),
            Err(_) => State::Failed,
        };
    }
}

impl Drop for ProjectPicture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The menu of the project in `root` for a right-click on the app's example of a file; `None` when
/// `stop` was set.
fn read(
    root: &Path,
    open: Option<&Path>,
    stop: &AtomicBool,
    budget: Option<Duration>,
) -> Option<Result<Read, String>> {
    let stopped = || stop.load(Ordering::Relaxed);
    let project = match Project::open_reached(root, &stopped) {
        Ok(project) => project?,
        Err(e) => return Some(Err(why_not(root, &e))),
    };
    let scenario = builtin_scenarios().into_iter().next()?;
    let theme_budget = budget.map(|_| THEME_BUDGET);
    let theme = resolve_theme_with_budget(&project, &scenario, &NoSystem, theme_budget);
    let env = PreviewEnv {
        scenario: &scenario,
        system: &NoSystem,
        theme_dark: theme.dark,
        image_colors: theme.image_colors,
    };
    if stopped() {
        return None;
    }
    let tree = build_menu_with_budget(&project, &env, budget);
    let mut images = HashMap::new();
    let mut image = |name: &str| tree.image_decl(name, &env);
    add_images(&tree.root, &mut image, &stopped, &mut images);
    let names = project.errors.iter().filter_map(|(p, _)| p.file_name());
    let names: Vec<_> = names.map(|n| n.to_string_lossy()).collect();
    let note = (!names.is_empty()).then(|| format!("Without {}: can't be read", names.join(", ")));
    Some(Ok(Read {
        images,
        menu: tree.root,
        theme,
        note,
        is_open: open.is_some_and(|open| same_folder(open, root)),
    }))
}

/// Why the project in `root` can't be opened, as a sentence.
pub(crate) fn why_unreadable(root: &Path) -> Option<String> {
    let e = SourceFile::load_in(root, &root.join("shell.nss")).err()?;
    Some(why_not(root, &e))
}

fn why_not(root: &Path, e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound if root.is_dir() => "There is no shell.nss in this folder.".into(),
        io::ErrorKind::NotFound => "This folder can't be found.".into(),
        _ => format!("shell.nss can't be read: {e}"),
    }
}

/// The values of the images that the entries in sight name, and of those that these name.
fn add_images(
    menu: &[MenuNode],
    value_of: &mut dyn FnMut(&str) -> Option<Value>,
    stop: &dyn Fn() -> bool,
    out: &mut HashMap<String, Value>,
) {
    for node in menu {
        if stop() {
            return;
        }
        let mut image = node.image.clone();
        while let Some(Value::Icon(icon)) = &image {
            let name = icon.name.to_lowercase();
            if out.contains_key(&name) {
                break;
            }
            image = value_of(&name);
            if let Some(value) = &image {
                out.insert(name, value.clone());
            }
        }
        if node.kind == NodeKind::Menu && node.expanded {
            add_images(&node.children, value_of, stop, out);
        }
    }
}
