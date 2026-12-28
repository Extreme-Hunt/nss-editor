pub mod app;
pub mod ask;
pub mod config;
pub mod config_file;
pub mod crash;
#[cfg(windows)]
pub mod dll_search;
pub mod document;
mod drop;
pub mod fonts;
mod format_cmd;
pub mod highlight;
pub mod icons;
pub mod import_places;
pub mod install;
pub(crate) mod preview_cache;
pub mod preview_state;
pub mod projects;
#[cfg(windows)]
pub mod real_system;
pub mod recovery;
mod search;
pub mod shell_font;
pub mod start;
mod svg;
#[cfg(windows)]
pub mod svg_process;
mod ui;
pub mod watcher;
#[cfg(windows)]
pub mod winicon;
pub mod work;
pub mod workspace;
