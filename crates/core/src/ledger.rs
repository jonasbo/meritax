//! FIFO matching per account and instrument.

use std::collections::{BTreeMap, VecDeque};

use chrono::{Datelike, Days, NaiveDate};
use rust_decimal::Decimal;

use crate::engine::{EngineError, invalid};
use crate::splits::end_of_2025;
use crate::valuation::{Valuation, value};
use crate::{
    AccountId, CostBasis, Instrument, InstrumentId, LotMatch, OpeningPosition, Portfolio,
    PositionCost, SaleResult, Side, Split, SplitFactor, Trade,
};

pub(crate) const FIRST_TAX_YEAR: i32 = 2026;
/// Sales up to the end of this year may use the historical average purchase price.
const LAST_AVERAGE_YEAR: i32 = 2030;

#[derive(Default)]
struct History<'a> {
    openings: Vec<&'a OpeningPosition>,
    trades: Vec<&'a Trade>,
    splits: Vec<&'a Split>,
}

/// Units acquired together, of which `remaining` are still held.
#[derive(Clone, Copy)]
struct Lot {
    /// `None` for an opening position.
    acquired: Option<NaiveDate>,
    remaining: Decimal,
    bought: Decimal,
    /// Original purchase value of all `bought` units.
    value: Option<Decimal>,
    estimated: bool,
}

impl Lot {
    fn from_opening(opening: &OpeningPosition) -> Self {
        Self {
            acquired: None,
            remaining: opening.quantity,
            bought: opening.quantity,
            value: opening.average_price_eur.map(|p| p * opening.quantity),
            estimated: false,
        }
    }

    fn from_buy(trade: &Trade, valuation: Valuation) -> Self {
        Self {
            acquired: Some(trade.trade_date),
            remaining: trade.quantity,
            bought: trade.quantity,
            value: Some(valuation.eur),
            estimated: valuation.estimated,
        }
    }

    fn before_tax(&self) -> bool {
        self.acquired.is_none_or(|d| d.year() < FIRST_TAX_YEAR)
    }

    fn purchase_cost(&self, quantity: Decimal) -> Option<Decimal> {
        self.value.map(|v| pro_rata(v, quantity, self.bought))
    }

    /// Cost for the tax: the 2025 close for old units, else what was paid.
    /// `quantity` is in the units of day `at`, or of today without one.
    fn tax_cost(&self, quantity: Decimal, fund: &Fund, at: Option<NaiveDate>) -> Option<Decimal> {
        if self.before_tax() {
            let close = fund.instrument.close_2025.as_ref()?;
            let splits = fund.factor(close.date, at);
            Some(splits.price(quantity * close.price_eur))
        } else {
            self.purchase_cost(quantity)
        }
    }
}

/// An instrument with the splits of its portfolio.
struct Fund<'a> {
    portfolio: &'a Portfolio,
    instrument: &'a Instrument,
}

impl Fund<'_> {
    fn factor(&self, after: NaiveDate, until: Option<NaiveDate>) -> SplitFactor {
        self.portfolio
            .split_factor(self.instrument.id, after, until)
    }

    /// `quantity` in units after the splits.
    fn units(&self, splits: SplitFactor, quantity: Decimal) -> Result<Decimal, EngineError> {
        splits.units(quantity).ok_or_else(|| {
            invalid(format!(
                "a split leaves an impossible quantity of {}",
                self.instrument.isin
            ))
        })
    }

    fn split(&self, lots: &mut VecDeque<Lot>, split: &Split) -> Result<(), EngineError> {
        let factor = self.factor(split.date - Days::new(1), Some(split.date));
        for lot in lots {
            // opening positions are what was held at the end of 2025
            if lot.acquired.is_some() || split.date > end_of_2025() {
                lot.remaining = self.units(factor, lot.remaining)?;
                lot.bought = self.units(factor, lot.bought)?;
            }
        }
        Ok(())
    }
}

/// Average purchase price over everything bought before 2026, per unit of the end of 2025.
struct Average {
    price: Decimal,
    estimated: bool,
}

fn historical_average(lots: &[Lot], fund: &Fund) -> Result<Option<Average>, EngineError> {
    let mut value = Decimal::ZERO;
    let mut quantity = Decimal::ZERO;
    let mut estimated = false;
    for lot in lots.iter().filter(|l| l.before_tax()) {
        let Some(paid) = lot.value else {
            return Ok(None);
        };
        value += paid;
        quantity += match lot.acquired {
            Some(date) => fund.units(fund.factor(date, Some(end_of_2025())), lot.bought)?,
            None => lot.bought,
        };
        estimated |= lot.estimated;
    }
    let price = value.checked_div(quantity);
    Ok(price.map(|price| Average { price, estimated }))
}

fn pro_rata(amount: Decimal, part: Decimal, whole: Decimal) -> Decimal {
    if part == whole {
        amount
    } else {
        amount * part / whole
    }
}

pub(crate) fn run(
    portfolio: &Portfolio,
) -> Result<(Vec<PositionCost>, Vec<SaleResult>), EngineError> {
    let instruments: BTreeMap<InstrumentId, &Instrument> =
        portfolio.instruments.iter().map(|i| (i.id, i)).collect();
    let mut positions = Vec::new();
    let mut sales = Vec::new();
    for ((account_id, instrument_id), history) in histories(portfolio) {
        // Validation has checked every reference.
        let Some(instrument) = instruments.get(&instrument_id) else {
            continue;
        };
        let fund = Fund {
            portfolio,
            instrument,
        };
        let lots = replay(history, &fund, &mut sales)?;
        positions.extend(position(account_id, &fund, &lots));
    }
    sales.sort_by_key(|s| (s.date, s.trade_id));
    Ok((positions, sales))
}

fn histories(portfolio: &Portfolio) -> BTreeMap<(AccountId, InstrumentId), History<'_>> {
    let mut histories: BTreeMap<_, History> = BTreeMap::new();
    for opening in &portfolio.openings {
        let key = (opening.account_id, opening.instrument_id);
        histories.entry(key).or_default().openings.push(opening);
    }
    for trade in &portfolio.trades {
        let key = (trade.account_id, trade.instrument_id);
        histories.entry(key).or_default().trades.push(trade);
    }
    for ((_, instrument_id), history) in &mut histories {
        history.splits = portfolio
            .splits
            .iter()
            .filter(|s| s.instrument_id == *instrument_id)
            .collect();
        history.splits.sort_by_key(|s| s.date);
        history.openings.sort_by_key(|o| o.id);
        history
            .trades
            .sort_by_key(|t| (t.trade_date, t.side == Side::Sell, t.id));
    }
    histories
}

/// Plays one history, adding its taxable sales, and returns the units still held.
fn replay(
    history: History<'_>,
    fund: &Fund<'_>,
    sales: &mut Vec<SaleResult>,
) -> Result<VecDeque<Lot>, EngineError> {
    let mut all: Vec<Lot> = history
        .openings
        .iter()
        .map(|o| Lot::from_opening(o))
        .collect();
    // The average covers all old purchases, including those bought after some sale.
    for trade in history.trades.iter().filter(|t| t.side == Side::Buy) {
        all.push(Lot::from_buy(trade, value(trade)?));
    }
    let average = historical_average(&all, fund)?;

    let mut coming = all.into_iter();
    let mut held: VecDeque<Lot> = coming.by_ref().take(history.openings.len()).collect();
    let mut splits = history.splits.into_iter().peekable();
    for trade in history.trades {
        while let Some(split) = splits.next_if(|s| s.date <= trade.trade_date) {
            fund.split(&mut held, split)?;
        }
        if trade.side == Side::Buy {
            held.extend(coming.next());
            continue;
        }
        let consumed = consume(&mut held, trade)?;
        if trade.trade_date.year() >= FIRST_TAX_YEAR {
            sales.push(sale_result(trade, fund, &consumed, average.as_ref())?);
        }
    }
    for split in splits {
        fund.split(&mut held, split)?;
    }
    Ok(held)
}

/// Takes the sold units from the oldest lots.
fn consume(held: &mut VecDeque<Lot>, sale: &Trade) -> Result<Vec<(Lot, Decimal)>, EngineError> {
    let mut wanted = sale.quantity;
    let mut consumed = Vec::new();
    while wanted > Decimal::ZERO {
        let mut lot = held.pop_front().ok_or(EngineError::Oversold(sale.id))?;
        let taken = wanted.min(lot.remaining);
        wanted -= taken;
        lot.remaining -= taken;
        if lot.remaining > Decimal::ZERO {
            held.push_front(lot);
        }
        consumed.push((lot, taken));
    }
    Ok(consumed)
}

fn sale_result(
    trade: &Trade,
    fund: &Fund,
    consumed: &[(Lot, Decimal)],
    average: Option<&Average>,
) -> Result<SaleResult, EngineError> {
    let proceeds = value(trade)?;
    let average = average
        .filter(|_| trade.trade_date.year() <= LAST_AVERAGE_YEAR)
        .map(|a| Average {
            price: fund
                .factor(end_of_2025(), Some(trade.trade_date))
                .price(a.price),
            estimated: a.estimated,
        });
    let mut estimated = proceeds.estimated;
    let mut unallocated = proceeds.eur;
    let mut matches = Vec::with_capacity(consumed.len());
    for (index, (lot, quantity)) in consumed.iter().enumerate() {
        // The last match takes the remainder, so the parts add up exactly.
        let share = if index + 1 == consumed.len() {
            unallocated
        } else {
            pro_rata(proceeds.eur, *quantity, trade.quantity)
        };
        unallocated -= share;
        let matched = lot_match(
            lot,
            *quantity,
            share,
            fund,
            trade.trade_date,
            average.as_ref(),
        )?;
        estimated |= lot.estimated
            || (matched.basis == CostBasis::HistoricalAverage
                && average.as_ref().is_some_and(|a| a.estimated));
        matches.push(matched);
    }
    let gain = matches.iter().map(|m| m.gain_eur).sum();
    Ok(SaleResult {
        trade_id: trade.id,
        account_id: trade.account_id,
        instrument_id: trade.instrument_id,
        date: trade.trade_date,
        quantity: trade.quantity,
        proceeds_eur: proceeds.eur,
        matches,
        gain_eur: (!fund.instrument.holds_bonds).then_some(gain),
        tax_withheld_eur: trade.tax_withheld_eur.unwrap_or_default(),
        estimated,
    })
}

fn lot_match(
    lot: &Lot,
    quantity: Decimal,
    proceeds: Decimal,
    fund: &Fund,
    date: NaiveDate,
    average: Option<&Average>,
) -> Result<LotMatch, EngineError> {
    // Only old units without a 2025 close have no tax cost.
    let cost = lot
        .tax_cost(quantity, fund, Some(date))
        .ok_or_else(|| EngineError::MissingClose2025(fund.instrument.isin.clone()))?;
    let mut matched = LotMatch {
        acquired: lot.acquired,
        quantity,
        proceeds_eur: proceeds,
        cost_eur: cost,
        gain_eur: proceeds - cost,
        basis: if lot.before_tax() {
            CostBasis::Close2025
        } else {
            CostBasis::Purchase
        },
    };
    if let Some(average) = average.filter(|_| lot.before_tax()) {
        let average_cost = quantity * average.price;
        // It may only shrink a gain: losses are always measured against the 2025 close.
        if matched.gain_eur > Decimal::ZERO && average_cost > cost {
            matched.cost_eur = average_cost;
            matched.gain_eur = (proceeds - average_cost).max(Decimal::ZERO);
            matched.basis = CostBasis::HistoricalAverage;
        }
    }
    Ok(matched)
}

fn position(account_id: AccountId, fund: &Fund, lots: &VecDeque<Lot>) -> Option<PositionCost> {
    if lots.is_empty() {
        return None;
    }
    Some(PositionCost {
        account_id,
        instrument_id: fund.instrument.id,
        quantity: lots.iter().map(|l| l.remaining).sum(),
        tax_cost_eur: lots
            .iter()
            .map(|l| l.tax_cost(l.remaining, fund, None))
            .sum(),
        purchase_cost_eur: lots.iter().map(|l| l.purchase_cost(l.remaining)).sum(),
        estimated: lots.iter().any(|l| l.estimated),
    })
}
