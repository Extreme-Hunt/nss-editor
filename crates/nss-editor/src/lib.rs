pub mod app;
pub mod document;
mod drop;
pub mod fonts;
pub mod highlight;
pub mod icons;
pub(crate) mod preview_cache;
pub mod preview_state;
#[cfg(windows)]
pub mod real_system;
pub mod recent;
mod ui;
pub mod watcher;
#[cfg(windows)]
pub mod winicon;
pub mod workspace;
