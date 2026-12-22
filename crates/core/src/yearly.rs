//! Exemptions and tax per person and income year.

use std::collections::BTreeMap;

use chrono::Datelike;
use rust_decimal::{Decimal, RoundingStrategy};

use crate::engine::{EngineError, invalid};
use crate::ledger::FIRST_TAX_YEAR;
use crate::{AccountId, PersonId, PersonYear, Portfolio, SaleResult, TaxYear};

/// One person's share of the sales of one year.
#[derive(Default, Clone, Copy)]
struct Totals {
    gains: Decimal,
    losses: Decimal,
    withheld: Decimal,
    incomplete: bool,
}

/// Additional exemption carried from year to year.
#[derive(Default)]
struct Carry {
    pool: Decimal,
    exemption_used_last_year: Decimal,
}

pub(crate) fn person_years(
    portfolio: &Portfolio,
    sales: &[SaleResult],
    until_year: i32,
) -> Result<Vec<PersonYear>, EngineError> {
    let totals = totals(portfolio, sales);
    let mut persons: Vec<PersonId> = portfolio.persons.iter().map(|p| p.id).collect();
    persons.sort_unstable();

    let mut years = Vec::new();
    for person_id in persons {
        let mut carry = Carry::default();
        for year in FIRST_TAX_YEAR..=until_year {
            let (params, provisional) = params_for(&portfolio.tax_years, year)?;
            if year > FIRST_TAX_YEAR {
                let unused = params.carry_slice - carry.exemption_used_last_year;
                carry.pool += unused.max(Decimal::ZERO);
            }
            let totals = totals.get(&(person_id, year)).copied().unwrap_or_default();
            let mut result = assess(params, &totals, carry.pool.min(params.carry_cap));
            result.person_id = person_id;
            result.year = year;
            result.provisional = provisional;
            carry.pool -= result.carry_used;
            carry.exemption_used_last_year = result.exemption_used;
            years.push(result);
        }
    }
    Ok(years)
}

fn totals(portfolio: &Portfolio, sales: &[SaleResult]) -> BTreeMap<(PersonId, i32), Totals> {
    let owners: BTreeMap<AccountId, _> = portfolio
        .accounts
        .iter()
        .map(|a| (a.id, &a.owners))
        .collect();
    let mut totals: BTreeMap<(PersonId, i32), Totals> = BTreeMap::new();
    for sale in sales {
        for owner in owners.get(&sale.account_id).into_iter().copied().flatten() {
            let entry = totals
                .entry((owner.person_id, sale.date.year()))
                .or_default();
            entry.withheld += sale.tax_withheld_eur * owner.share;
            match sale.gain_eur {
                Some(gain) if gain >= Decimal::ZERO => entry.gains += gain * owner.share,
                Some(loss) => entry.losses -= loss * owner.share,
                None => entry.incomplete = true,
            }
        }
    }
    totals
}

/// The year's own parameters, or provisionally those of the latest earlier year.
pub(crate) fn params_for(rows: &[TaxYear], year: i32) -> Result<(&TaxYear, bool), EngineError> {
    rows.iter()
        .filter(|r| r.year <= year)
        .max_by_key(|r| r.year)
        .map(|r| (r, r.year != year))
        .ok_or_else(|| invalid(format!("no tax parameters for {year}")))
}

/// Applies the carried exemption first, then the basic one. Identity fields are left blank.
fn assess(params: &TaxYear, totals: &Totals, carry_available: Decimal) -> PersonYear {
    let net = (totals.gains - totals.losses).max(Decimal::ZERO);
    let carry_used = net.min(carry_available);
    let exemption_used = (net - carry_used).min(params.exemption);
    let taxable = net - carry_used - exemption_used;
    let tax =
        (taxable * params.rate).round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    PersonYear {
        person_id: 0,
        year: 0,
        gains_eur: totals.gains,
        losses_eur: totals.losses,
        carry_available,
        carry_used,
        exemption: params.exemption,
        exemption_used,
        taxable_eur: taxable,
        tax_eur: tax,
        withheld_eur: totals.withheld,
        balance_eur: tax - totals.withheld,
        provisional: false,
        incomplete: totals.incomplete,
    }
}
