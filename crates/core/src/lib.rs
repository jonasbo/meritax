//! Belgian capital gains tax engine. No I/O: a [`Portfolio`] goes in, a [`Report`] comes out.

mod engine;
mod growth;
mod ledger;
mod model;
mod plan;
mod report;
mod splits;
mod validate;
mod valuation;
mod yearly;

pub use engine::{EngineError, calculate, what_if};
pub use growth::{DayValue, Performance, Prices, growth, performance};
pub use model::*;
pub use plan::*;
pub use report::*;
pub use splits::SplitFactor;
