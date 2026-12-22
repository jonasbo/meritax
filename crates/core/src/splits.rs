//! Share splits: how units and prices from before a split compare to those after it.

use chrono::{Datelike, NaiveDate};
use rust_decimal::{Decimal, RoundingStrategy};

use crate::ledger::FIRST_TAX_YEAR;
use crate::validate::MAX_INPUT;
use crate::{InstrumentId, Portfolio};

/// Units after a reverse split are kept to as many decimals as the app shows, so that the
/// amount on screen can be sold exactly.
const UNIT_DECIMALS: u32 = 6;

/// The effect of the splits in some period: `old` units became `new` units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitFactor {
    new: Decimal,
    old: Decimal,
}

impl SplitFactor {
    pub const NONE: Self = Self {
        new: Decimal::ONE,
        old: Decimal::ONE,
    };

    pub fn is_none(&self) -> bool {
        self.new == self.old
    }

    /// Units after the splits, or `None` if that amount is impossibly small or large.
    pub fn units(&self, before: Decimal) -> Option<Decimal> {
        if self.is_none() {
            return Some(before);
        }
        let after = before
            .checked_mul(self.new)?
            .checked_div(self.old)?
            .round_dp_with_strategy(UNIT_DECIMALS, RoundingStrategy::MidpointAwayFromZero);
        (after > Decimal::ZERO && after <= MAX_INPUT).then_some(after)
    }

    /// The price per unit after the splits. Also right for units after the splits times a
    /// price from before.
    pub fn price(&self, before: Decimal) -> Decimal {
        if self.is_none() {
            return before;
        }
        before
            .checked_mul(self.old)
            .and_then(|p| p.checked_div(self.new))
            .unwrap_or(before)
    }
}

/// The day whose units the 2025 close and the opening positions are in.
pub(crate) fn end_of_2025() -> NaiveDate {
    NaiveDate::from_ymd_opt(FIRST_TAX_YEAR - 1, 12, 31).unwrap_or_default()
}

impl Portfolio {
    /// The splits after day `after`, through day `until` or else all later ones. A split
    /// happens before trading starts, so the units and prices of its own day are new ones.
    pub fn split_factor(
        &self,
        instrument_id: InstrumentId,
        after: NaiveDate,
        until: Option<NaiveDate>,
    ) -> SplitFactor {
        self.splits
            .iter()
            .filter(|s| s.instrument_id == instrument_id)
            .filter(|s| s.date > after && until.is_none_or(|u| s.date <= u))
            .fold(SplitFactor::NONE, |f, s| SplitFactor {
                // validation limits the products
                new: f.new.saturating_mul(s.new_units),
                old: f.old.saturating_mul(s.old_units),
            })
    }

    /// True if there are trades or opening positions in units from before the split.
    pub fn split_changes_units(&self, instrument_id: InstrumentId, date: NaiveDate) -> bool {
        self.trades
            .iter()
            .any(|t| t.instrument_id == instrument_id && t.trade_date < date)
            || (date.year() >= FIRST_TAX_YEAR
                && self
                    .openings
                    .iter()
                    .any(|o| o.instrument_id == instrument_id))
    }
}
