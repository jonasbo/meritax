use chrono::Datelike;
use rust_decimal::Decimal;
use thiserror::Error;

use crate::ledger::{self, FIRST_TAX_YEAR};
use crate::yearly;
use crate::{PersonId, PersonYear, Portfolio, Report, Side, Trade, TradeId, WhatIf, validate};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EngineError {
    #[error("trade {0} sells more units than the account holds")]
    Oversold(TradeId),
    #[error("trade {0} needs an exchange rate")]
    MissingRate(TradeId),
    #[error("{0} has no closing price for 31 December 2025")]
    MissingClose2025(String),
    #[error("the owner shares of account {0} do not add up to 1")]
    OwnerShares(String),
    #[error("invalid data: {0}")]
    Invalid(String),
}

/// Calculates positions, sales and yearly tax through `until_year` (at least 2026).
pub fn calculate(portfolio: &Portfolio, until_year: i32) -> Result<Report, EngineError> {
    validate::check(portfolio, until_year)?;
    let (positions, sales) = ledger::run(portfolio)?;
    let years = yearly::person_years(portfolio, &sales, until_year)?;
    Ok(Report {
        positions,
        sales,
        years,
    })
}

/// Shows what `sale` would do to the tax of its year, without changing `portfolio`.
pub fn what_if(portfolio: &Portfolio, mut sale: Trade) -> Result<WhatIf, EngineError> {
    let year = sale.trade_date.year();
    if sale.side != Side::Sell {
        return Err(invalid("a what-if needs a sale"));
    }
    if year < FIRST_TAX_YEAR {
        return Err(invalid("a what-if sale must be dated 2026 or later"));
    }
    sale.id = unused_trade_id(portfolio)?;
    let (sale_id, account_id) = (sale.id, sale.account_id);

    let before = calculate(portfolio, year)?;
    let mut with_sale = portfolio.clone();
    with_sale.trades.push(sale);
    let after = calculate(&with_sale, year)?;

    let owners: Vec<PersonId> = portfolio
        .accounts
        .iter()
        .filter(|a| a.id == account_id)
        .flat_map(|a| a.owners.iter().map(|o| o.person_id))
        .collect();
    let of_owners = |years: Vec<PersonYear>| -> Vec<PersonYear> {
        years
            .into_iter()
            .filter(|y| y.year == year && owners.contains(&y.person_id))
            .collect()
    };
    let total_tax = |years: &[PersonYear]| -> Decimal { years.iter().map(|y| y.tax_eur).sum() };

    let tax_before_eur = total_tax(&of_owners(before.years));
    let years_after = of_owners(after.years);
    let sale = after
        .sales
        .into_iter()
        .find(|s| s.trade_id == sale_id)
        .ok_or_else(|| invalid("the what-if sale produced no result"))?;
    Ok(WhatIf {
        sale,
        tax_before_eur,
        tax_after_eur: total_tax(&years_after),
        years_after,
    })
}

/// Higher than every existing id, so the sale comes last among sales of its date.
pub(crate) fn unused_trade_id(portfolio: &Portfolio) -> Result<TradeId, EngineError> {
    let highest = portfolio.trades.iter().map(|t| t.id).max().unwrap_or(0);
    highest
        .checked_add(1)
        .ok_or_else(|| invalid("no unused trade id left"))
}

pub(crate) fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::Invalid(message.into())
}
