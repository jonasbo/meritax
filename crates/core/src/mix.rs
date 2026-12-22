//! What to buy with a deposit to come closer to a target mix, without selling anything.
//!
//! The groups are whatever the caller divides the portfolio into, such as regions and metals.
//! Amounts in EUR are exact; the search itself uses floating point.

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use crate::InstrumentId;

/// An extra order has to bring the mix this much closer, in percentage points, to be worth it.
const WORTH_AN_ORDER: f64 = 0.1;

/// An instrument that can be bought.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub instrument_id: InstrumentId,
    pub price_eur: Decimal,
    /// Yearly cost in percent, which decides between equally good candidates.
    pub ter_pct: Option<Decimal>,
    /// The part of it in each group, adding up to 1.
    pub parts: Vec<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub instrument_id: InstrumentId,
    /// Whole units.
    pub quantity: Decimal,
    pub amount_eur: Decimal,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DepositPlan {
    /// The largest order first.
    pub orders: Vec<Order>,
    /// What is too little for another unit.
    pub left_eur: Decimal,
    /// The value per group after the orders.
    pub values: Vec<Decimal>,
}

/// Divides `deposit` over at most `max_orders` candidates so that the groups end up as close
/// as possible to `targets` (fractions adding up to 1). `values` is the current value per group.
/// `None` if no candidate costs less than the deposit.
pub fn deposit_plan(
    values: &[Decimal],
    targets: &[Decimal],
    candidates: &[Candidate],
    deposit: Decimal,
    max_orders: usize,
) -> Option<DepositPlan> {
    let affordable: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| c.price_eur > Decimal::ZERO && c.price_eur <= deposit)
        .filter(|c| c.parts.len() == values.len())
        .collect();
    let gaps = gaps(values, targets, deposit);
    let search = Search {
        gaps: gaps.iter().map(|g| float(*g)).collect(),
        deposit: float(deposit),
        parts: affordable
            .iter()
            .map(|c| c.parts.iter().map(|p| float(*p)).collect())
            .collect(),
        cost: affordable
            .iter()
            .map(|c| c.ter_pct.map_or(f64::MAX, float))
            .collect(),
    };
    let total = float(values.iter().sum::<Decimal>() + deposit);
    let mut best: Option<Split> = None;
    for count in 1..=max_orders.min(affordable.len()) {
        let Some(split) = search.best(count) else {
            continue;
        };
        let distance = |s: &Split| s.error.max(0.0).sqrt() / total * 100.0;
        if best
            .as_ref()
            .is_none_or(|b| distance(b) - distance(&split) >= WORTH_AN_ORDER)
        {
            best = Some(split);
        }
    }
    let best = best?;
    let chosen: Vec<(&Candidate, Decimal)> = best
        .chosen
        .iter()
        .zip(&best.amounts)
        .map(|(i, amount)| {
            let amount = Decimal::try_from(*amount).unwrap_or_default();
            (affordable[*i], amount)
        })
        .collect();
    Some(whole_units(values, &gaps, &chosen, deposit))
}

/// What each group lacks (positive) or has too much (negative) once the deposit is in.
fn gaps(values: &[Decimal], targets: &[Decimal], deposit: Decimal) -> Vec<Decimal> {
    let total = values.iter().sum::<Decimal>() + deposit;
    values
        .iter()
        .zip(targets)
        .map(|(value, target)| target * total - value)
        .collect()
}

/// Rounds the amounts down to whole units, and spends the rest one unit at a time.
fn whole_units(
    values: &[Decimal],
    gaps: &[Decimal],
    chosen: &[(&Candidate, Decimal)],
    deposit: Decimal,
) -> DepositPlan {
    let mut left = deposit;
    let mut quantities: Vec<Decimal> = Vec::with_capacity(chosen.len());
    for (candidate, amount) in chosen {
        let quantity = (amount.min(&left) / candidate.price_eur).floor();
        left -= quantity * candidate.price_eur;
        quantities.push(quantity);
    }
    let bought = |quantities: &[Decimal], group: usize| -> Decimal {
        let amounts = chosen.iter().zip(quantities);
        amounts
            .map(|((c, _), quantity)| quantity * c.price_eur * c.parts[group])
            .sum()
    };
    let error = |quantities: &[Decimal]| -> f64 {
        let missing = |(group, gap): (usize, &Decimal)| float(gap - bought(quantities, group));
        gaps.iter().enumerate().map(missing).map(|m| m * m).sum()
    };
    loop {
        let with_one_more = |i: usize| {
            let mut more = quantities.clone();
            more[i] += Decimal::ONE;
            more
        };
        let next = (0..chosen.len())
            .filter(|i| chosen[*i].0.price_eur <= left)
            .min_by(|a, b| error(&with_one_more(*a)).total_cmp(&error(&with_one_more(*b))));
        let Some(next) = next else { break };
        quantities[next] += Decimal::ONE;
        left -= chosen[next].0.price_eur;
    }
    let mut orders: Vec<Order> = chosen
        .iter()
        .zip(&quantities)
        .filter(|(_, quantity)| !quantity.is_zero())
        .map(|((candidate, _), quantity)| Order {
            instrument_id: candidate.instrument_id,
            quantity: *quantity,
            amount_eur: quantity * candidate.price_eur,
        })
        .collect();
    orders.sort_by_key(|o| std::cmp::Reverse(o.amount_eur));
    DepositPlan {
        orders,
        left_eur: left,
        values: values
            .iter()
            .enumerate()
            .map(|(group, value)| value + bought(&quantities, group))
            .collect(),
    }
}

/// The smallest deposit after which no group is above its target, so that buying alone could
/// reach the mix. `None` if a group without a target has value: only selling fixes that.
pub fn deposit_for_target(values: &[Decimal], targets: &[Decimal]) -> Option<Decimal> {
    let total: Decimal = values.iter().sum();
    let mut needed = Decimal::ZERO;
    for (value, target) in values.iter().zip(targets) {
        if value.is_zero() {
            continue;
        }
        needed = needed.max(value.checked_div(*target)? - total);
    }
    Some(needed)
}

struct Search {
    /// Per group, in EUR.
    gaps: Vec<f64>,
    deposit: f64,
    /// Per candidate, the part in each group.
    parts: Vec<Vec<f64>>,
    cost: Vec<f64>,
}

struct Split {
    chosen: Vec<usize>,
    amounts: Vec<f64>,
    /// Sum of the squared differences with the targets.
    error: f64,
    cost: f64,
}

impl Search {
    /// The best way to spend the deposit on exactly `count` candidates.
    fn best(&self, count: usize) -> Option<Split> {
        let mut best: Option<Split> = None;
        let mut chosen: Vec<usize> = (0..count).collect();
        let margin = 1e-9 * self.gaps.iter().map(|g| g * g).sum::<f64>().max(1.0);
        loop {
            if let Some(split) = self.divide(&chosen) {
                let better = best.as_ref().is_none_or(|b| {
                    split.error < b.error - margin
                        || (split.error <= b.error + margin && split.cost < b.cost)
                });
                if better {
                    best = Some(split);
                }
            }
            if !next_combination(&mut chosen, self.parts.len()) {
                return best;
            }
        }
    }

    /// Least squares with the amounts adding up to the deposit. `None` when an amount would be
    /// negative or the split is not unique: fewer candidates do the same then.
    fn divide(&self, chosen: &[usize]) -> Option<Split> {
        let n = chosen.len();
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        // One row per candidate and one for the sum, with the right-hand side last.
        let mut rows = vec![vec![0.0; n + 2]; n + 1];
        for (row, i) in chosen.iter().enumerate() {
            for (column, j) in chosen.iter().enumerate() {
                rows[row][column] = dot(&self.parts[*i], &self.parts[*j]);
            }
            rows[row][n] = 1.0;
            rows[row][n + 1] = dot(&self.parts[*i], &self.gaps) / self.deposit;
            rows[n][row] = 1.0;
        }
        rows[n][n + 1] = 1.0;
        let mut amounts = solve(rows)?;
        amounts.truncate(n);
        if amounts.iter().any(|a| *a <= 0.0) {
            return None;
        }
        for amount in &mut amounts {
            *amount *= self.deposit;
        }
        let error = self
            .gaps
            .iter()
            .enumerate()
            .map(|(group, gap)| {
                let bought = chosen.iter().zip(&amounts);
                let bought: f64 = bought.map(|(i, a)| self.parts[*i][group] * a).sum();
                (gap - bought).powi(2)
            })
            .sum();
        let costs = chosen.iter().zip(&amounts);
        Some(Split {
            chosen: chosen.to_vec(),
            error,
            cost: costs.map(|(i, a)| self.cost[*i] * (a / self.deposit)).sum(),
            amounts,
        })
    }
}

/// Moves to the next set of indices below `limit`, in order.
fn next_combination(chosen: &mut [usize], limit: usize) -> bool {
    let n = chosen.len();
    let Some(i) = (0..n).rev().find(|i| chosen[*i] < limit - n + i) else {
        return false;
    };
    chosen[i] += 1;
    for j in i + 1..n {
        chosen[j] = chosen[j - 1] + 1;
    }
    true
}

/// Gaussian elimination with the right-hand side as the last column.
fn solve(mut rows: Vec<Vec<f64>>) -> Option<Vec<f64>> {
    let n = rows.len();
    for column in 0..n {
        let pivot =
            (column..n).max_by(|a, b| rows[*a][column].abs().total_cmp(&rows[*b][column].abs()))?;
        if rows[pivot][column].abs() < 1e-9 {
            return None;
        }
        rows.swap(column, pivot);
        let lead = rows[column].clone();
        for (i, row) in rows.iter_mut().enumerate() {
            if i != column {
                let factor = row[column] / lead[column];
                for (cell, above) in row.iter_mut().zip(&lead) {
                    *cell -= factor * above;
                }
            }
        }
    }
    Some((0..n).map(|i| rows[i][n] / rows[i][i]).collect())
}

fn float(value: Decimal) -> f64 {
    value.to_f64().unwrap_or_default()
}
