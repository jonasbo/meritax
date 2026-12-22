//! The year-end planner.

use std::collections::HashSet;

use meritax_core::{Account, PlanInput, plan_year_end};
use rust_decimal::Decimal;
use slint::ComponentHandle;

use super::{Controller, State, convert, today};
use crate::view::plan::{self, Planned};
use crate::{AppData, MainWindow, PlanData, errors, form, format};

/// Guesses the user can change, in percent.
const SPREAD: &str = "0,1";
const MARGIN: &str = "1";

/// The highest fee of any account, so that a plan does not look cheaper than it is.
fn broker_fee(state: &State) -> Option<Decimal> {
    let portfolio = &state.data.portfolio;
    let fee = |a: &Account| form::broker_fee(portfolio, a.id);
    portfolio.accounts.iter().filter_map(fee).max()
}

/// Empty means none.
fn not_negative(label: &str, text: &str) -> Result<Decimal, String> {
    if text.trim().is_empty() {
        return Ok(Decimal::ZERO);
    }
    match format::parse_decimal(text) {
        Ok(value) if value >= Decimal::ZERO => Ok(value),
        Ok(_) => Err(format!("{label} mag niet negatief zijn.")),
        Err(e) => Err(format!("{label}: {e}.")),
    }
}

fn percentage(label: &str, text: &str) -> Result<Decimal, String> {
    let value = not_negative(label, text)?;
    if value > Decimal::ONE_HUNDRED {
        return Err(format!("{label} mag hoogstens 100 % zijn."));
    }
    Ok(value / Decimal::ONE_HUNDRED)
}

impl Controller {
    /// Fills in what is still empty, and calculates again with the current data.
    pub(super) fn show_plan(&self, ui: &MainWindow) {
        let view = ui.global::<PlanData>();
        if view.get_date().is_empty() {
            view.set_date(format::date(today()).into());
            view.set_spread(SPREAD.into());
            view.set_margin(MARGIN.into());
        }
        if view.get_fee().is_empty()
            && let Some(fee) = broker_fee(&self.state())
        {
            view.set_fee(format::plain(fee).into());
        }
        self.plan();
    }

    pub(super) fn plan(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<PlanData>();
        view.invoke_edited();
        // the banner already explains why nothing can be calculated
        if self.state().data.empty || !ui.global::<AppData>().get_error().is_empty() {
            return;
        }
        match self.planned(&view) {
            Ok(planned) => {
                let none = HashSet::new();
                let table = |new, old| convert::table(new, None, &none, &old);
                view.set_verdict(planned.verdict.into());
                view.set_explanation(planned.explanation.into());
                view.set_warnings(planned.warnings.into());
                view.set_kpis(convert::kpis(&planned.kpis));
                view.set_orders(table(&planned.orders, view.get_orders()));
                view.set_owners(table(&planned.owners, view.get_owners()));
                view.set_skipped_count(planned.skipped.rows.len() as i32);
                view.set_skipped(table(&planned.skipped, view.get_skipped()));
                view.set_has_result(true);
            }
            Err(message) => view.set_error(message.into()),
        }
    }

    fn planned(&self, view: &PlanData) -> Result<Planned, String> {
        let state = self.state();
        let data = &state.data;
        let input = PlanInput {
            date: format::parse_date(&view.get_date()).map_err(|e| format!("Datum: {e}."))?,
            prices_eur: data
                .quotes
                .iter()
                .map(|q| (q.instrument_id, q.price_eur))
                .collect(),
            broker_fee_eur: not_negative("Kosten broker", &view.get_fee())?,
            spread: percentage("Verschil bied- en laatkoers", &view.get_spread())?,
            margin: percentage("Marge", &view.get_margin())?,
        };
        let result = plan_year_end(&data.portfolio, &input)
            .map_err(|e| errors::engine(&e, &data.portfolio))?;
        Ok(plan::planned(
            &data.portfolio,
            &input,
            &result,
            &data.quotes,
        ))
    }
}
