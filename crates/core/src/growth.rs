//! The portfolio's value day by day, from the trades and whatever prices are known.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Days, NaiveDate};
use rust_decimal::Decimal;

use crate::engine::{EngineError, invalid};
use crate::splits::end_of_2025;
use crate::valuation::value;
use crate::{AccountId, InstrumentId, Portfolio, Side};

/// Closing prices in EUR per instrument, adjusted for every later split, as is usual for past
/// prices.
pub type Prices = BTreeMap<InstrumentId, BTreeMap<NaiveDate, Decimal>>;

/// A price this many days old still covers weekends and holidays.
const FRESH_DAYS: u64 = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayValue {
    pub date: NaiveDate,
    pub value_eur: Decimal,
    /// Everything bought minus everything sold until now, fees excluded.
    pub invested_eur: Decimal,
    /// Bought minus sold on this day.
    pub flow_eur: Decimal,
    /// True if some units had no price of the last week, or an amount had no exchange rate.
    pub estimated: bool,
    /// The part of the value with such an old price.
    pub stale_eur: Decimal,
}

impl DayValue {
    /// Growth factor since `previous`, without the effect of money added or taken out.
    /// Purchases count from the start of the day and sales until its end.
    fn factor(&self, previous: Decimal) -> Decimal {
        let (start, end) = if self.flow_eur > Decimal::ZERO {
            (previous + self.flow_eur, self.value_eur)
        } else {
            (previous, self.value_eur - self.flow_eur)
        };
        end.checked_div(start).unwrap_or(Decimal::ONE)
    }
}

/// The daily series of every position, by account and instrument.
pub type PositionDays = BTreeMap<(AccountId, InstrumentId), Vec<DayValue>>;

/// The value at the end of every day, from the first known holding until `until`.
///
/// Units without a purchase date were held at the end of 2025, so with those the series starts
/// there. Trades and the 2025 close fill in for missing prices. An instrument without any
/// price is left out.
pub fn growth(
    portfolio: &Portfolio,
    prices: &Prices,
    until: NaiveDate,
) -> Result<Vec<DayValue>, EngineError> {
    let prices = fill_in(portfolio, prices)?;
    series(portfolio, &prices, until)
}

/// Like [`growth`], for every position that was ever held.
///
/// A position that started with a purchase begins with an empty day before it, so that
/// [`performance`] also counts what it did on the day it was bought.
pub fn position_growth(
    portfolio: &Portfolio,
    prices: &Prices,
    until: NaiveDate,
) -> Result<PositionDays, EngineError> {
    let prices = fill_in(portfolio, prices)?;
    let trades = portfolio.trades.iter();
    let openings = portfolio.openings.iter();
    let keys: BTreeSet<_> = trades
        .map(|t| (t.account_id, t.instrument_id))
        .chain(openings.map(|o| (o.account_id, o.instrument_id)))
        .collect();
    let mut positions = PositionDays::new();
    for key in keys {
        let (account_id, instrument_id) = key;
        let mut position = Portfolio {
            splits: portfolio.splits.clone(),
            ..Portfolio::default()
        };
        let trades = portfolio.trades.iter();
        position.trades = trades
            .filter(|t| (t.account_id, t.instrument_id) == (account_id, instrument_id))
            .cloned()
            .collect();
        let openings = portfolio.openings.iter();
        position.openings = openings
            .filter(|o| (o.account_id, o.instrument_id) == (account_id, instrument_id))
            .cloned()
            .collect();
        let mut days = series(&position, &prices, until)?;
        let before = days.first().and_then(|d| d.date.pred_opt());
        if let Some(date) = before.filter(|_| position.openings.is_empty()) {
            let empty = DayValue {
                date,
                value_eur: Decimal::ZERO,
                invested_eur: Decimal::ZERO,
                flow_eur: Decimal::ZERO,
                estimated: false,
                stale_eur: Decimal::ZERO,
            };
            days.insert(0, empty);
        }
        positions.insert(key, days);
    }
    Ok(positions)
}

/// `quantity` of day `date` in today's units, like the prices.
fn units(
    portfolio: &Portfolio,
    instrument_id: InstrumentId,
    date: NaiveDate,
    quantity: Decimal,
) -> Result<Decimal, EngineError> {
    portfolio
        .split_factor(instrument_id, date, None)
        .units(quantity)
        .ok_or_else(|| {
            invalid(format!(
                "a split leaves an impossible quantity of ETF {instrument_id}"
            ))
        })
}

/// `prices` with the 2025 close and the prices of trades on days that have none.
fn fill_in(portfolio: &Portfolio, prices: &Prices) -> Result<Prices, EngineError> {
    let mut prices = prices.clone();
    for instrument in &portfolio.instruments {
        if let Some(close) = &instrument.close_2025 {
            let known = prices.entry(instrument.id).or_default();
            known.entry(close.date).or_insert_with(|| {
                portfolio
                    .split_factor(instrument.id, close.date, None)
                    .price(close.price_eur)
            });
        }
    }

    for trade in &portfolio.trades {
        let id = trade.instrument_id;
        let quantity = units(portfolio, id, trade.trade_date, trade.quantity)?;
        if let Some(price) = value(trade)?.eur.checked_div(quantity) {
            let known = prices.entry(id).or_default();
            known.entry(trade.trade_date).or_insert(price);
        }
    }
    Ok(prices)
}

/// The daily series of `portfolio`, with filled in `prices`.
fn series(
    portfolio: &Portfolio,
    prices: &Prices,
    until: NaiveDate,
) -> Result<Vec<DayValue>, EngineError> {
    let old_units = end_of_2025();
    // Per day: units per instrument, and money in or out.
    let mut changes: BTreeMap<NaiveDate, Vec<Change>> = BTreeMap::new();
    for trade in &portfolio.trades {
        let valuation = value(trade)?;
        let sign = match trade.side {
            Side::Buy => Decimal::ONE,
            Side::Sell => -Decimal::ONE,
        };
        let id = trade.instrument_id;
        let quantity = units(portfolio, id, trade.trade_date, trade.quantity)?;
        changes.entry(trade.trade_date).or_default().push(Change {
            instrument_id: trade.instrument_id,
            quantity: sign * quantity,
            flow: sign * valuation.eur,
        });
    }
    for opening in &portfolio.openings {
        let Some(known) = prices.get(&opening.instrument_id) else {
            continue;
        };
        let Some((price, _)) = price_on(known, old_units) else {
            continue;
        };
        let quantity = units(
            portfolio,
            opening.instrument_id,
            old_units,
            opening.quantity,
        )?;
        changes.entry(old_units).or_default().push(Change {
            instrument_id: opening.instrument_id,
            quantity,
            flow: match opening.average_price_eur {
                Some(average) => opening.quantity * average,
                None => quantity * price,
            },
        });
    }

    // Before the end of 2025 the old units are missing, so those days would be too low.
    let first = if portfolio.openings.is_empty() {
        changes.keys().next().copied()
    } else {
        Some(old_units)
    };
    let Some(first) = first else {
        return Ok(Vec::new());
    };

    let estimated_flows: Vec<NaiveDate> = portfolio
        .trades
        .iter()
        .filter(|t| value(t).is_ok_and(|v| v.estimated))
        .map(|t| t.trade_date)
        .collect();
    let mut held: BTreeMap<InstrumentId, Decimal> = BTreeMap::new();
    let mut invested = Decimal::ZERO;
    let mut pending = changes.into_iter().peekable();
    let mut days = Vec::new();
    for date in first.iter_days().take_while(|d| *d <= until) {
        let mut flow = Decimal::ZERO;
        while let Some((_, changes)) = pending.next_if(|(d, _)| *d <= date) {
            for change in changes {
                *held.entry(change.instrument_id).or_default() += change.quantity;
                flow += change.flow;
            }
        }
        invested += flow;
        let mut total = Decimal::ZERO;
        let mut stale = Decimal::ZERO;
        let mut estimated = estimated_flows.contains(&date);
        for (id, quantity) in held.iter().filter(|(_, q)| !q.is_zero()) {
            if let Some((price, fresh)) = prices.get(id).and_then(|known| price_on(known, date)) {
                total += quantity * price;
                if !fresh {
                    estimated = true;
                    stale += quantity * price;
                }
            }
        }
        days.push(DayValue {
            date,
            value_eur: total,
            invested_eur: invested,
            flow_eur: flow,
            estimated,
            stale_eur: stale,
        });
    }
    Ok(days)
}

struct Change {
    instrument_id: InstrumentId,
    quantity: Decimal,
    flow: Decimal,
}

/// The last price until `date`, or else the first one after it, and whether it is recent.
fn price_on(known: &BTreeMap<NaiveDate, Decimal>, date: NaiveDate) -> Option<(Decimal, bool)> {
    if let Some((at, price)) = known.range(..=date).next_back() {
        let fresh = *at + Days::new(FRESH_DAYS) >= date;
        return Some((*price, fresh));
    }
    known.values().next().map(|price| (*price, false))
}

/// What the portfolio did after day `from` until the end of `days`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Performance {
    /// Gain in EUR, without the money added or taken out.
    pub gain_eur: Decimal,
    /// Time-weighted return, 0.05 for 5%. One entry per day of the period.
    pub returns: Vec<Decimal>,
}

/// Performance over `days`. The first day is only the starting point.
pub fn performance(days: &[DayValue]) -> Performance {
    let (Some(first), Some(last)) = (days.first(), days.last()) else {
        return Performance::default();
    };
    let flows: Decimal = days.iter().skip(1).map(|d| d.flow_eur).sum();
    let mut factor = Decimal::ONE;
    let mut returns = vec![Decimal::ZERO];
    for pair in days.windows(2) {
        // Rounded, so that thousands of factors never run out of digits.
        factor = (factor * pair[1].factor(pair[0].value_eur)).round_dp(12);
        returns.push(factor - Decimal::ONE);
    }
    Performance {
        gain_eur: last.value_eur - first.value_eur - flows,
        returns,
    }
}
