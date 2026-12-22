//! What the portfolio could become with a monthly deposit and a fixed return, after tax.

use chrono::{Datelike, Months, NaiveDate};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use crate::engine::{EngineError, invalid};
use crate::ledger::FIRST_TAX_YEAR;
use crate::yearly;
use crate::{AccountId, Portfolio, SaleResult};

/// Longer than anyone's plan. Together with the highest return it rules out overflow.
pub const MAX_PLAN_YEARS: u32 = 60;
const MAX_RETURN: Decimal = Decimal::from_parts(5, 0, 0, false, 1);

/// The open positions of one account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountStart {
    pub account_id: AccountId,
    pub value_eur: Decimal,
    /// The tax cost of the positions.
    pub cost_eur: Decimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavingsPlan {
    /// Added at the end of every month.
    pub monthly_eur: Decimal,
    /// 0.05 for 5%.
    pub yearly_return: Decimal,
    pub years: u32,
}

/// One year further than the one before; the first is today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedYear {
    pub date: NaiveDate,
    /// Today's value plus the deposits until then.
    pub invested_eur: Decimal,
    pub value_eur: Decimal,
    /// The extra tax of selling everything on that date, and nothing before.
    pub tax_eur: Decimal,
}

impl ProjectedYear {
    pub fn after_tax_eur(&self) -> Decimal {
        self.value_eur - self.tax_eur
    }
}

/// Projects `starts` per year. Deposits are divided over the accounts by their value.
///
/// `sales` are the sales so far: they use up exemptions too. Years without their own tax
/// parameters use the latest known ones.
pub fn project(
    portfolio: &Portfolio,
    sales: &[SaleResult],
    starts: &[AccountStart],
    plan: &SavingsPlan,
    today: NaiveDate,
) -> Result<Vec<ProjectedYear>, EngineError> {
    let one = Decimal::ONE;
    if plan.years > MAX_PLAN_YEARS
        || plan.yearly_return <= -one
        || plan.yearly_return > MAX_RETURN
        || plan.monthly_eur < Decimal::ZERO
    {
        return Err(invalid("an impossible savings plan"));
    }
    if starts.is_empty() {
        return Ok(Vec::new());
    }
    let start: Decimal = starts.iter().map(|s| s.value_eur).sum();
    let evenly = one / Decimal::from(starts.len());
    let weight = |s: &AccountStart| s.value_eur.checked_div(start).unwrap_or(evenly);

    (0..=plan.years)
        .map(|n| {
            let date = today
                .checked_add_months(Months::new(12 * n))
                .ok_or_else(|| invalid("a savings plan that never ends"))?;
            let paid = plan.monthly_eur * Decimal::from(12 * n);
            let (growth, saved) = factors(plan.yearly_return, n);
            let saved = plan.monthly_eur * saved;
            let mut value = Decimal::ZERO;
            let mut gains = Vec::with_capacity(starts.len());
            for account in starts {
                let share = weight(account);
                let worth = (account.value_eur * growth + saved * share).round_dp(2);
                value += worth;
                gains.push((account.account_id, worth - account.cost_eur - paid * share));
            }
            Ok(ProjectedYear {
                date,
                invested_eur: start + paid,
                value_eur: value,
                tax_eur: extra_tax(portfolio, sales, &gains, date)?,
            })
        })
        .collect()
}

/// After `years`: what 1 EUR has become, and what 1 EUR per month has become.
fn factors(yearly_return: Decimal, years: u32) -> (Decimal, Decimal) {
    let yearly = 1.0 + yearly_return.to_f64().unwrap_or_default();
    let month = yearly.powf(1.0 / 12.0);
    let growth = yearly.powi(years as i32);
    let saved = if yearly_return.is_zero() {
        f64::from(12 * years)
    } else {
        (growth - 1.0) / (month - 1.0)
    };
    let decimal = |v: f64| Decimal::try_from(v).unwrap_or_default();
    (decimal(growth), decimal(saved))
}

/// The tax of realising `gains` on `date`, on top of that year's own sales.
fn extra_tax(
    portfolio: &Portfolio,
    sales: &[SaleResult],
    gains: &[(AccountId, Decimal)],
    date: NaiveDate,
) -> Result<Decimal, EngineError> {
    let year = date.year().max(FIRST_TAX_YEAR);
    let mut sales = sales.to_vec();
    let tax = |sales: &[SaleResult]| -> Result<Decimal, EngineError> {
        let years = yearly::person_years(portfolio, sales, year)?;
        let of_year = years.iter().filter(|y| y.year == year);
        Ok(of_year.map(|y| y.tax_eur).sum())
    };
    let before = tax(&sales)?;
    sales.extend(gains.iter().map(|(account_id, gain)| SaleResult {
        trade_id: 0,
        account_id: *account_id,
        instrument_id: 0,
        date,
        quantity: Decimal::ONE,
        proceeds_eur: Decimal::ZERO,
        matches: Vec::new(),
        gain_eur: Some(*gain),
        tax_withheld_eur: Decimal::ZERO,
        estimated: true,
    }));
    Ok(tax(&sales)? - before)
}
