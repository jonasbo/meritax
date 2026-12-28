//! Belgian capital gains tax engine. No I/O: a [`Portfolio`] goes in, a [`Report`] comes out.

mod engine;
mod growth;
mod ledger;
mod mix;
mod model;
mod plan;
mod projection;
mod report;
mod splits;
mod validate;
mod valuation;
mod yearly;

pub use engine::{EngineError, calculate, what_if};
pub use growth::{
    DayValue, Performance, PositionDays, Prices, growth, performance, position_growth,
};
pub use mix::{Candidate, DepositPlan, Order, deposit_for_target, deposit_plan};
pub use model::*;
pub use plan::*;
pub use projection::{AccountStart, MAX_PLAN_YEARS, ProjectedYear, SavingsPlan, project};
pub use report::*;
pub use splits::SplitFactor;
