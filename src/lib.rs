// Library crate: the whole program lives here. `main.rs` is only the entry point,
// so each module is compiled once and dead code is judged against its real callers.

pub mod app;
pub mod cli;
pub mod config;
pub mod data;
pub mod diagnostics;
pub mod discovery;
pub mod help_pane;
pub mod key_bar;
pub mod shell_history;
pub mod terminal_watch;
pub mod theme;
pub mod tool_details;
pub mod ui;

mod database;
mod metadata;
#[cfg(all(test, unix))]
mod startup_guard;
#[cfg(test)]
mod test_home;
mod user_dirs;

// Expose fuzzy_match for doctests and integration tests
pub use app::fuzzy_match;
