//! Belgian capital gains tax engine. No I/O: a [`Portfolio`] goes in, a [`Report`] comes out.

mod engine;
mod ledger;
mod model;
mod report;
mod validate;
mod valuation;
mod yearly;

pub use engine::{EngineError, calculate, what_if};
pub use model::*;
pub use report::*;
