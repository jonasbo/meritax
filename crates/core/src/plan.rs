//! Year-end planning: which units to sell and buy back, so that a gain falls within this
//! year's exemption and later sales are measured against a higher purchase price.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;

use crate::engine::{EngineError, invalid, unused_trade_id};
use crate::ledger::FIRST_TAX_YEAR;
use crate::yearly::params_for;
use crate::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanInput {
    /// When the sales would be executed. Not before the latest trade.
    pub date: NaiveDate,
    pub prices_eur: BTreeMap<InstrumentId, Decimal>,
    /// What the broker charges for one order.
    pub broker_fee_eur: Decimal,
    /// Difference between the buying and the selling price, 0.001 for 0.1%.
    pub spread: Decimal,
    /// Prices may rise this much before the gain passes the exemption, 0.01 for 1%.
    pub margin: Decimal,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Best gain per euro of costs first.
    pub orders: Vec<PlanOrder>,
    pub skipped: Vec<Skipped>,
    /// Every person, whether or not the plan has something for them.
    pub owners: Vec<PlanOwner>,
    /// Gain that is no longer taxed later.
    pub gain_eur: Decimal,
    /// Selling and buying back: stock exchange tax, broker fees and spread.
    pub cost_eur: Decimal,
    /// Worth of the additional exemption that no longer moves to next year.
    pub lost_carry_eur: Decimal,
    /// The tax on `gain_eur`, if all of it would otherwise be taxed one day.
    pub saving_eur: Decimal,
}

impl Plan {
    /// What is left if the whole gain would otherwise be taxed one day.
    pub fn net_eur(&self) -> Decimal {
        self.saving_eur - self.cost_eur - self.lost_carry_eur
    }

    /// How likely that must be for the plan to pay off, 0.25 for 25%.
    pub fn break_even(&self) -> Option<Decimal> {
        // the lost exemption only hurts someone who is taxed later, like the saving
        self.cost_eur
            .checked_div(self.saving_eur - self.lost_carry_eur)
    }
}

/// A sale, and a purchase of as many units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanOrder {
    pub account_id: AccountId,
    pub instrument_id: InstrumentId,
    /// Whole units.
    pub quantity: Decimal,
    pub held: Decimal,
    pub price_eur: Decimal,
    pub gain_eur: Decimal,
    /// Stock exchange tax on both orders.
    pub exchange_tax_eur: Decimal,
    /// All costs of both orders, the tax included.
    pub cost_eur: Decimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    NoPrice,
    NoClose2025,
    HoldsBonds,
    /// Selling would not realise a gain.
    NoGain,
    /// The costs exceed the tax that could be saved.
    TooCostly,
    /// An owner has no exemption left for it.
    NoRoom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub account_id: AccountId,
    pub instrument_id: InstrumentId,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanOwner {
    pub person_id: PersonId,
    /// Gain this person can still realise this year without tax.
    pub room_eur: Decimal,
    /// Their share of the planned gains.
    pub gain_eur: Decimal,
    /// The year has sales this app cannot tax, so the real room can differ.
    pub incomplete: bool,
}

/// Units that share a gain per unit, oldest first within a position.
#[derive(Clone)]
struct Step {
    quantity: Decimal,
    gain: Decimal,
    /// The same at the price raised by the margin.
    high: Decimal,
}

#[derive(Clone)]
struct Candidate<'a> {
    account: &'a Account,
    instrument: &'a Instrument,
    held: Decimal,
    price: Decimal,
    steps: Vec<Step>,
    chosen: Decimal,
    closed: Option<SkipReason>,
}

impl Candidate<'_> {
    fn sum(&self, quantity: Decimal, per_unit: impl Fn(&Step) -> Decimal) -> Decimal {
        let mut left = quantity;
        let mut total = Decimal::ZERO;
        for step in &self.steps {
            let taken = left.min(step.quantity);
            total += taken * per_unit(step);
            left -= taken;
        }
        total
    }

    fn gain(&self, quantity: Decimal) -> Decimal {
        self.sum(quantity, |s| s.gain)
    }

    fn high(&self, quantity: Decimal) -> Decimal {
        self.sum(quantity, |s| s.high)
    }

    fn exchange_tax(&self, quantity: Decimal) -> Decimal {
        let (kind, _) = self.instrument.exchange_tax_or_guess();
        kind.on(quantity * self.price) * Decimal::TWO
    }

    fn cost(&self, quantity: Decimal, input: &PlanInput) -> Decimal {
        if quantity.is_zero() {
            return Decimal::ZERO;
        }
        self.exchange_tax(quantity)
            + input.broker_fee_eur * Decimal::TWO
            + quantity * self.price * input.spread
    }

    /// Numbers of whole units after which the gain per unit changes.
    fn stops(&self) -> Vec<Decimal> {
        let mut end = Decimal::ZERO;
        let mut stops: Vec<Decimal> = Vec::new();
        for step in &self.steps {
            end += step.quantity;
            stops.push(end.floor());
        }
        stops
    }

    /// The most units up to `stop` whose gain, at the higher price, is at most `limit`.
    fn fitting(&self, stop: Decimal, limit: Decimal) -> Decimal {
        let mut starts = vec![self.chosen];
        starts.extend(
            self.stops()
                .into_iter()
                .filter(|s| *s > self.chosen && *s < stop),
        );
        let mut end = stop;
        for start in starts.into_iter().rev() {
            if self.high(end) <= limit {
                return end;
            }
            // whole units keep every range linear, but for one unit split over two lots
            let (mut low, mut top) = (start, end);
            if self.high(low) <= limit {
                while top - low > Decimal::ONE {
                    let middle = ((low + top) / Decimal::TWO).floor();
                    if self.high(middle) <= limit {
                        low = middle;
                    } else {
                        top = middle;
                    }
                }
                return low;
            }
            end = start;
        }
        self.chosen
    }
}

/// Proposes the sales that realise the most gain for their costs, within every owner's room.
pub fn plan_year_end(portfolio: &Portfolio, input: &PlanInput) -> Result<Plan, EngineError> {
    let year = input.date.year();
    if year < FIRST_TAX_YEAR {
        return Err(invalid("a plan must be dated 2026 or later"));
    }
    if portfolio.trades.iter().any(|t| t.trade_date > input.date) {
        return Err(invalid("a plan cannot be dated before the latest trade"));
    }
    let negative = |d: Decimal| d < Decimal::ZERO;
    if negative(input.broker_fee_eur) || negative(input.spread) || negative(input.margin) {
        return Err(invalid("a plan cannot have negative costs"));
    }

    let report = calculate(portfolio, year)?;
    let years: Vec<&PersonYear> = report.years.iter().filter(|y| y.year == year).collect();
    let rate = params_for(&portfolio.tax_years, year)?.0.rate;

    let mut skipped = Vec::new();
    let mut candidates = Vec::new();
    for position in &report.positions {
        match candidate(portfolio, position, input)? {
            Ok(found) => candidates.push(found),
            Err(reason) => skipped.push(Skipped {
                account_id: position.account_id,
                instrument_id: position.instrument_id,
                reason,
            }),
        }
    }
    let context = Context {
        years: &years,
        rate,
        next_slice: params_for(&portfolio.tax_years, year + 1)?.0.carry_slice,
        input,
    };
    // Someone's own account can use up the room that a joint account needs to reach the
    // other owner's exemption, so also try the joint accounts first.
    let mut plan = context.optimise(candidates.clone(), false);
    let joint_first = context.optimise(candidates, true);
    if joint_first.net_eur() > plan.net_eur() {
        plan = joint_first;
    }
    plan.skipped.extend(skipped);
    plan.skipped
        .sort_by_key(|s| (s.account_id, s.instrument_id));
    Ok(plan)
}

struct Context<'a> {
    years: &'a [&'a PersonYear],
    rate: Decimal,
    next_slice: Decimal,
    input: &'a PlanInput,
}

impl Context<'_> {
    fn optimise(&self, mut candidates: Vec<Candidate>, joint_first: bool) -> Plan {
        let mut room: BTreeMap<PersonId, Decimal> = self
            .years
            .iter()
            .map(|y| (y.person_id, free_gain(y)))
            .collect();
        if joint_first {
            choose(&mut candidates, &mut room, self.rate, self.input, |c| {
                c.account.owners.len() > 1
            });
        }
        choose(&mut candidates, &mut room, self.rate, self.input, |_| true);
        let mut plan = self.summarise(&candidates);
        self.drop_harmful(&mut candidates, &mut plan);
        plan.skipped = candidates
            .iter()
            .filter(|c| c.chosen.is_zero())
            .map(|c| Skipped {
                account_id: c.account.id,
                instrument_id: c.instrument.id,
                reason: c.closed.unwrap_or(SkipReason::NoGain),
            })
            .collect();
        plan
    }

    /// Using the exemption costs part of next year's, so a small order can do more harm than good.
    fn drop_harmful(&self, candidates: &mut [Candidate], plan: &mut Plan) {
        loop {
            let mut worst = None;
            let mut best = plan.clone();
            for index in 0..candidates.len() {
                let quantity = std::mem::take(&mut candidates[index].chosen);
                if quantity.is_zero() {
                    continue;
                }
                let without = self.summarise(candidates);
                candidates[index].chosen = quantity;
                if without.net_eur() > best.net_eur() {
                    worst = Some(index);
                    best = without;
                }
            }
            let Some(index) = worst else { return };
            candidates[index].chosen = Decimal::ZERO;
            candidates[index].closed = Some(SkipReason::TooCostly);
            *plan = best;
        }
    }

    fn summarise(&self, candidates: &[Candidate]) -> Plan {
        let mut owners: Vec<PlanOwner> = self
            .years
            .iter()
            .map(|y| PlanOwner {
                person_id: y.person_id,
                room_eur: free_gain(y),
                gain_eur: Decimal::ZERO,
                incomplete: y.incomplete,
            })
            .collect();
        let mut orders = Vec::new();
        for c in candidates.iter().filter(|c| !c.chosen.is_zero()) {
            let gain = c.gain(c.chosen);
            for owner in &c.account.owners {
                for planned in owners.iter_mut().filter(|o| o.person_id == owner.person_id) {
                    planned.gain_eur += gain * owner.share;
                }
            }
            orders.push(PlanOrder {
                account_id: c.account.id,
                instrument_id: c.instrument.id,
                quantity: c.chosen,
                held: c.held,
                price_eur: c.price,
                gain_eur: gain,
                exchange_tax_eur: c.exchange_tax(c.chosen),
                cost_eur: c.cost(c.chosen, self.input),
            });
        }
        let per_cost = |o: &PlanOrder| o.gain_eur.checked_div(o.cost_eur).unwrap_or(Decimal::MAX);
        orders.sort_by_key(|o| std::cmp::Reverse(per_cost(o)));

        let gain_eur: Decimal = orders.iter().map(|o| o.gain_eur).sum();
        let lost: Decimal = self
            .years
            .iter()
            .zip(&owners)
            .map(|(y, o)| {
                let net = y.gains_eur - y.losses_eur + o.gain_eur;
                let used = (net - y.carry_available).clamp(Decimal::ZERO, y.exemption);
                used.min(self.next_slice) - y.exemption_used.min(self.next_slice)
            })
            .sum();
        Plan {
            cost_eur: orders.iter().map(|o| o.cost_eur).sum(),
            orders,
            skipped: Vec::new(),
            owners,
            gain_eur,
            lost_carry_eur: lost * self.rate,
            saving_eur: gain_eur * self.rate,
        }
    }
}

/// Net losses count too: they would expire at the end of the year.
fn free_gain(y: &PersonYear) -> Decimal {
    (y.exemption + y.carry_available - y.gains_eur + y.losses_eur).max(Decimal::ZERO)
}

/// Sells the whole position twice, at the price and at the raised one, to learn the gain per lot.
fn candidate<'a>(
    portfolio: &'a Portfolio,
    position: &PositionCost,
    input: &PlanInput,
) -> Result<Result<Candidate<'a>, SkipReason>, EngineError> {
    let account = portfolio
        .accounts
        .iter()
        .find(|a| a.id == position.account_id);
    let instrument = portfolio
        .instruments
        .iter()
        .find(|i| i.id == position.instrument_id);
    // Validation has checked every reference.
    let (Some(account), Some(instrument)) = (account, instrument) else {
        return Err(invalid("a position without account or instrument"));
    };
    if instrument.holds_bonds {
        return Ok(Err(SkipReason::HoldsBonds));
    }
    let Some(price) = input.prices_eur.get(&instrument.id).copied() else {
        return Ok(Err(SkipReason::NoPrice));
    };
    if position.tax_cost_eur.is_none() {
        return Ok(Err(SkipReason::NoClose2025));
    }
    let matches = |price: Decimal| -> Result<Vec<LotMatch>, EngineError> {
        let sale = Trade {
            id: unused_trade_id(portfolio)?,
            account_id: account.id,
            instrument_id: instrument.id,
            order_date: None,
            trade_date: input.date,
            side: Side::Sell,
            quantity: position.quantity,
            price,
            currency: Currency::Eur,
            fx_rate: None,
            fees_eur: None,
            net_eur: None,
            tax_withheld_eur: None,
            reference: None,
        };
        Ok(what_if(portfolio, sale)?.sale.matches)
    };
    let now = matches(price)?;
    let high = matches(price * (Decimal::ONE + input.margin))?;
    let steps = now
        .iter()
        .zip(&high)
        .map(|(now, high)| Step {
            quantity: now.quantity,
            gain: now.gain_eur / now.quantity,
            high: high.gain_eur / high.quantity,
        })
        .collect();
    Ok(Ok(Candidate {
        account,
        instrument,
        held: position.quantity,
        price,
        steps,
        chosen: Decimal::ZERO,
        closed: None,
    }))
}

/// Repeatedly takes the units with the most gain per euro of extra costs.
fn choose(
    candidates: &mut [Candidate],
    room: &mut BTreeMap<PersonId, Decimal>,
    rate: Decimal,
    input: &PlanInput,
    allowed: impl Fn(&Candidate) -> bool,
) {
    loop {
        // The best extension of any position: its index, new quantity and gain per euro.
        let mut best: Option<(usize, Decimal, Decimal)> = None;
        for (index, c) in candidates.iter_mut().enumerate() {
            if c.closed.is_some() || !allowed(c) {
                continue;
            }
            // the gain that uses up the room of the owner with the least
            let limit = c
                .account
                .owners
                .iter()
                .filter(|o| o.share > Decimal::ZERO)
                .filter_map(|o| room.get(&o.person_id)?.checked_div(o.share))
                .min()
                .unwrap_or_default();
            let limit = c.high(c.chosen) + limit;
            let mut reason = SkipReason::NoGain;
            let mut own: Option<(Decimal, Decimal)> = None;
            for stop in c.stops() {
                if stop <= c.chosen || c.gain(stop) <= c.gain(c.chosen) {
                    continue;
                }
                let quantity = c.fitting(stop, limit);
                let gain = c.gain(quantity) - c.gain(c.chosen);
                let cost = c.cost(quantity, input) - c.cost(c.chosen, input);
                if quantity <= c.chosen || gain <= Decimal::ZERO {
                    reason = SkipReason::NoRoom;
                    continue;
                }
                if gain * rate <= cost {
                    // too little room for the fixed costs, or too costly in any amount
                    reason = if quantity < stop {
                        SkipReason::NoRoom
                    } else {
                        SkipReason::TooCostly
                    };
                    continue;
                }
                // without costs, more gain is better
                let ratio = gain.checked_div(cost).unwrap_or(Decimal::MAX);
                if own.is_none_or(|(_, r)| ratio > r || cost.is_zero()) {
                    own = Some((quantity, ratio));
                }
            }
            match own {
                Some((quantity, ratio)) if best.is_none_or(|(_, _, r)| ratio > r) => {
                    best = Some((index, quantity, ratio));
                }
                Some(_) => {}
                None => c.closed = Some(reason),
            }
        }
        let Some((index, quantity, _)) = best else {
            return;
        };
        let c = &mut candidates[index];
        let used = c.high(quantity) - c.high(c.chosen);
        for owner in &c.account.owners {
            if let Some(left) = room.get_mut(&owner.person_id) {
                *left = (*left - used * owner.share).max(Decimal::ZERO);
            }
        }
        c.chosen = quantity;
    }
}
