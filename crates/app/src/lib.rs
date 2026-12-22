//! The meritax desktop interface. A library so that the screenshot example can drive it.

// Slint's generated code is not ours to lint.
#[allow(clippy::all)]
mod ui {
    slint::include_modules!();
}

pub mod admin;
pub mod badge;
pub mod bank;
pub mod controller;
pub mod csv;
pub mod errors;
pub mod form;
pub mod format;
pub mod platform;
pub mod update;
pub mod view;

pub use ui::*;
