//! Output of the engine. Everything here is derived and never stored.

use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::model::*;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Open positions only, one per account and instrument.
    pub positions: Vec<PositionCost>,
    /// Every sale from 2026 on, in FIFO order.
    pub sales: Vec<SaleResult>,
    /// One per person and income year, from 2026 to the requested year.
    pub years: Vec<PersonYear>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionCost {
    pub account_id: AccountId,
    pub instrument_id: InstrumentId,
    pub quantity: Decimal,
    /// Tax cost of the remaining units, excluding fees. `None` if a 2025 close is missing.
    pub tax_cost_eur: Option<Decimal>,
    /// What the remaining units originally cost, excluding fees. `None` if unknown for any unit.
    pub purchase_cost_eur: Option<Decimal>,
    /// True if a foreign-currency cost came from the net amount because the rate is missing.
    pub estimated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaleResult {
    pub trade_id: TradeId,
    pub account_id: AccountId,
    pub instrument_id: InstrumentId,
    pub date: NaiveDate,
    pub quantity: Decimal,
    /// Excluding fees.
    pub proceeds_eur: Decimal,
    pub matches: Vec<LotMatch>,
    /// Sum of the matches. `None` for funds holding bonds.
    pub gain_eur: Option<Decimal>,
    pub tax_withheld_eur: Decimal,
    pub estimated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostBasis {
    /// Bought in 2026 or later: the actual price.
    Purchase,
    /// Bought before 2026: the closing price of 31 December 2025.
    Close2025,
    /// Bought before 2026: the higher average purchase price, for sales up to the end of 2030.
    HistoricalAverage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LotMatch {
    /// `None` for an opening position.
    pub acquired: Option<NaiveDate>,
    pub quantity: Decimal,
    pub proceeds_eur: Decimal,
    pub cost_eur: Decimal,
    /// Not always proceeds minus cost: a historical average never creates a loss.
    pub gain_eur: Decimal,
    pub basis: CostBasis,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonYear {
    pub person_id: PersonId,
    pub year: i32,
    /// This person's share of all gains, before losses.
    pub gains_eur: Decimal,
    /// This person's share of all losses, as a positive number.
    pub losses_eur: Decimal,
    /// Additional exemption available this year, after the cap.
    pub carry_available: Decimal,
    /// Used first.
    pub carry_used: Decimal,
    pub exemption: Decimal,
    pub exemption_used: Decimal,
    pub taxable_eur: Decimal,
    /// Rounded to cents.
    pub tax_eur: Decimal,
    pub withheld_eur: Decimal,
    /// Tax minus withheld. Negative means a refund.
    pub balance_eur: Decimal,
    /// The year has no parameters of its own, so the latest earlier year's were used.
    pub provisional: bool,
    /// The year has sales this app cannot tax (funds holding bonds).
    pub incomplete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhatIf {
    pub sale: SaleResult,
    /// Total tax over all owners for the sale's year, without the sale.
    pub tax_before_eur: Decimal,
    pub tax_after_eur: Decimal,
    /// The owners' results for that year, including the sale.
    pub years_after: Vec<PersonYear>,
}
