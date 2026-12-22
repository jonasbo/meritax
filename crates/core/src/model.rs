//! Input to the engine: what the user recorded.

use chrono::NaiveDate;
use rust_decimal::Decimal;

pub type PersonId = i64;
pub type AccountId = i64;
pub type InstrumentId = i64;
pub type TradeId = i64;
pub type OpeningId = i64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub id: PersonId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: AccountId,
    pub name: String,
    pub broker: String,
    /// Shares must add up to exactly 1.
    pub owners: Vec<OwnerShare>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerShare {
    pub person_id: PersonId,
    /// 1 for a sole owner, 0.5 each for a couple.
    pub share: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instrument {
    pub id: InstrumentId,
    pub isin: String,
    pub ticker: Option<String>,
    pub name: String,
    pub category: String,
    /// Yearly cost in percent, e.g. 0.12.
    pub ter_pct: Option<Decimal>,
    /// Funds holding bonds can fall under a separate tax, so their sales are not taxed here.
    pub holds_bonds: bool,
    /// Closing price of 31 December 2025, the cost of units bought before 2026.
    pub close_2025: Option<Close2025>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Close2025 {
    pub price_eur: Decimal,
    /// Can be 30 December for exchanges closed on the 31st.
    pub date: NaiveDate,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Currency {
    Eur,
    Usd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trade {
    pub id: TradeId,
    pub account_id: AccountId,
    pub instrument_id: InstrumentId,
    pub order_date: Option<NaiveDate>,
    /// Execution date. Decides FIFO order and tax year.
    pub trade_date: NaiveDate,
    pub side: Side,
    pub quantity: Decimal,
    /// Per unit, in `currency`.
    pub price: Decimal,
    pub currency: Currency,
    /// Units of `currency` per 1 EUR on the trade date. Not needed for EUR trades.
    pub fx_rate: Option<Decimal>,
    /// Broker fees and stock exchange tax. Recorded, never part of the gain. `None` = unknown.
    pub fees_eur: Option<Decimal>,
    /// Cash paid (buy) or received (sell), fees included.
    pub net_eur: Option<Decimal>,
    /// Capital gains tax the bank withheld on this sale.
    pub tax_withheld_eur: Option<Decimal>,
    pub reference: Option<String>,
}

/// Units held before 2026 whose purchase dates are unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningPosition {
    pub id: OpeningId,
    pub account_id: AccountId,
    pub instrument_id: InstrumentId,
    pub quantity: Decimal,
    /// Original average purchase price per unit, excluding fees.
    pub average_price_eur: Option<Decimal>,
}

/// A share split: every `old_units` became `new_units`, before trading started on `date`.
/// A reverse split has fewer new units than old ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    pub instrument_id: InstrumentId,
    pub date: NaiveDate,
    pub new_units: Decimal,
    pub old_units: Decimal,
}

/// Tax parameters per income year.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxYear {
    pub year: i32,
    /// 0.10 for 10%.
    pub rate: Decimal,
    /// Basic exemption per person.
    pub exemption: Decimal,
    /// Additional exemption that can be built up for this year.
    pub carry_slice: Decimal,
    /// Most additional exemption usable in this year.
    pub carry_cap: Decimal,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Portfolio {
    pub persons: Vec<Person>,
    pub accounts: Vec<Account>,
    pub instruments: Vec<Instrument>,
    pub trades: Vec<Trade>,
    pub openings: Vec<OpeningPosition>,
    /// Trades, opening positions and 2025 closes are in the units of their own day.
    pub splits: Vec<Split>,
    pub tax_years: Vec<TaxYear>,
}
