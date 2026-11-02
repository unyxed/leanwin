//! The terminal UI: app state, screens, widgets, theme and input.
//!
//! Why it exists: this is what the owner actually uses. It never touches the disk itself; it
//! only talks to `lw-engine`, through the [`Backend`] trait, on worker threads. The app is
//! Elm-style: [`App::update`] applies a [`Msg`] and returns the [`Cmd`]s to start,
//! [`views::draw`] only reads the state. That makes every flow testable without a terminal.

// The drawing code does display arithmetic (bars, percentages) on sizes that are far below the
// range where f64 loses precision, and its draw functions are long because a screen is long.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines
)]

pub mod app;
pub mod backend;
pub mod exec;
pub mod fmt;
pub mod model;
pub mod real;
mod strings;
mod system_view;
mod term;
pub mod theme;
pub mod views;

#[cfg(test)]
mod analyzer_tests;
#[cfg(test)]
mod snapshot_tests;

pub use app::{App, Cmd, Msg, Reply, Screen};
pub use backend::{Backend, RunJob, SettingsChange};
pub use exec::Driver;
pub use real::RealBackend;
pub use theme::{ColorMode, Theme};

/// Opens the interface on this PC and returns when the user quits.
pub fn run_this_pc() -> Result<(), String> {
    let backend: std::sync::Arc<dyn Backend> = std::sync::Arc::new(RealBackend::this_pc()?);
    term::run(&backend).map_err(|e| format!("The terminal stopped working: {e}"))
}
