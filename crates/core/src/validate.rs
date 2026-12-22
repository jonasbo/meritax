//! Input checks. The size limits keep all later `Decimal` arithmetic from overflowing.

use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::Decimal;

use crate::engine::{EngineError, invalid};
use crate::ledger::FIRST_TAX_YEAR;
use crate::{Account, OpeningPosition, Portfolio, TaxYear, Trade};

const LAST_YEAR: i32 = 9999;
/// Largest accepted quantity, unit price or amount.
pub(crate) const MAX_INPUT: Decimal = Decimal::from_parts(0xD4A5_1000, 0xE8, 0, false, 0); // 1e12
/// Largest accepted value of one trade or opening position.
pub(crate) const MAX_VALUE: Decimal = Decimal::from_parts(0xA4C6_8000, 0x0003_8D7E, 0, false, 0); // 1e15
/// Largest accepted ratio of all splits of one instrument together.
const MAX_SPLIT: Decimal = Decimal::from_parts(10_000, 0, 0, false, 0);
const MIN_FX_RATE: Decimal = Decimal::from_parts(1, 0, 0, false, 6);

pub(crate) fn check(portfolio: &Portfolio, until_year: i32) -> Result<(), EngineError> {
    if !(FIRST_TAX_YEAR..=LAST_YEAR).contains(&until_year) {
        return Err(invalid(format!("cannot calculate through {until_year}")));
    }
    let persons = unique("person", portfolio.persons.iter().map(|p| p.id))?;
    let accounts = unique("account", portfolio.accounts.iter().map(|a| a.id))?;
    let instruments = unique("instrument", portfolio.instruments.iter().map(|i| i.id))?;
    unique("trade", portfolio.trades.iter().map(|t| t.id))?;
    unique("opening position", portfolio.openings.iter().map(|o| o.id))?;
    unique(
        "tax year",
        portfolio.tax_years.iter().map(|y| y.year.into()),
    )?;

    for account in &portfolio.accounts {
        check_owners(account, &persons)?;
    }
    for instrument in &portfolio.instruments {
        if let Some(close) = &instrument.close_2025 {
            positive("closing price", close.price_eur)?;
        }
    }
    for trade in &portfolio.trades {
        known("account", &accounts, trade.account_id)?;
        known("instrument", &instruments, trade.instrument_id)?;
        check_trade(trade)?;
    }
    for opening in &portfolio.openings {
        known("account", &accounts, opening.account_id)?;
        known("instrument", &instruments, opening.instrument_id)?;
        check_opening(opening)?;
    }
    check_splits(portfolio, &instruments)?;
    portfolio.tax_years.iter().try_for_each(check_tax_year)
}

fn unique(what: &str, ids: impl Iterator<Item = i64>) -> Result<BTreeSet<i64>, EngineError> {
    let mut seen = BTreeSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(invalid(format!("{what} {id} appears twice")));
        }
    }
    Ok(seen)
}

fn known(what: &str, ids: &BTreeSet<i64>, id: i64) -> Result<(), EngineError> {
    if ids.contains(&id) {
        Ok(())
    } else {
        Err(invalid(format!("unknown {what} {id}")))
    }
}

fn check_owners(account: &Account, persons: &BTreeSet<i64>) -> Result<(), EngineError> {
    let wrong_shares = || EngineError::OwnerShares(account.name.clone());
    let mut total = Decimal::ZERO;
    for owner in &account.owners {
        known("person", persons, owner.person_id)?;
        if owner.share <= Decimal::ZERO || owner.share > Decimal::ONE {
            return Err(wrong_shares());
        }
        total = total.checked_add(owner.share).ok_or_else(wrong_shares)?;
    }
    if total == Decimal::ONE {
        Ok(())
    } else {
        Err(wrong_shares())
    }
}

fn check_trade(trade: &Trade) -> Result<(), EngineError> {
    positive("quantity", trade.quantity)?;
    positive("price", trade.price)?;
    if trade
        .fx_rate
        .is_some_and(|r| r < MIN_FX_RATE || r > MAX_INPUT)
    {
        return Err(invalid(format!(
            "trade {} has an impossible exchange rate",
            trade.id
        )));
    }
    let amounts = [trade.fees_eur, trade.net_eur, trade.tax_withheld_eur];
    if amounts.into_iter().flatten().any(|a| a.abs() > MAX_INPUT) {
        return Err(invalid(format!(
            "trade {} has too large an amount",
            trade.id
        )));
    }
    Ok(())
}

fn check_opening(opening: &OpeningPosition) -> Result<(), EngineError> {
    positive("quantity", opening.quantity)?;
    if let Some(price) = opening.average_price_eur {
        positive("average price", price)?;
        if opening.quantity * price > MAX_VALUE {
            return Err(invalid(format!(
                "opening position {} is too large",
                opening.id
            )));
        }
    }
    Ok(())
}

fn check_splits(portfolio: &Portfolio, instruments: &BTreeSet<i64>) -> Result<(), EngineError> {
    let mut totals = BTreeMap::new();
    let mut days = BTreeSet::new();
    let units = Decimal::ONE..=MAX_SPLIT;
    for split in &portfolio.splits {
        known("instrument", instruments, split.instrument_id)?;
        if !days.insert((split.instrument_id, split.date)) {
            return Err(invalid(format!("two splits on {}", split.date)));
        }
        let (new, old) = totals
            .entry(split.instrument_id)
            .or_insert((Decimal::ONE, Decimal::ONE));
        let mut possible = units.contains(&split.new_units) && units.contains(&split.old_units);
        if possible {
            *new *= split.new_units;
            *old *= split.old_units;
            possible = units.contains(new) && units.contains(old);
        }
        if !possible {
            return Err(invalid(format!("impossible split ratio on {}", split.date)));
        }
    }
    Ok(())
}

fn check_tax_year(params: &TaxYear) -> Result<(), EngineError> {
    let amounts = [params.exemption, params.carry_slice, params.carry_cap];
    let rate_ok = (Decimal::ZERO..=Decimal::ONE).contains(&params.rate);
    let amounts_ok = amounts
        .iter()
        .all(|a| (Decimal::ZERO..=MAX_INPUT).contains(a));
    if rate_ok && amounts_ok {
        Ok(())
    } else {
        Err(invalid(format!(
            "tax year {} has impossible values",
            params.year
        )))
    }
}

fn positive(what: &str, value: Decimal) -> Result<(), EngineError> {
    if value > Decimal::ZERO && value <= MAX_INPUT {
        Ok(())
    } else {
        Err(invalid(format!("{what} {value} is out of range")))
    }
}
