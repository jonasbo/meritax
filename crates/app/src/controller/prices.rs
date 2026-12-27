//! Refreshing prices and exchange rates on a thread, so the window stays responsive.

use std::sync::mpsc;
use std::thread;

use chrono::{NaiveDate, Utc};
use meritax_core::{Currency, Instrument};
use meritax_store::{PriceRefresh, fetch_prices};
use slint::ComponentHandle;

use super::{Controller, State, automatic, today};
use crate::{AppData, FormData, MainWindow, PortfolioData, errors, format};

impl State {
    /// The days whose official rate is unknown, for dollar trades, those in an open import and
    /// the one in the form.
    fn missing_rates(&self, in_form: Option<NaiveDate>) -> Vec<NaiveDate> {
        // a failure to read shows up elsewhere
        let mut days = self.store.rate_days(today()).unwrap_or_default();
        let importing = self.import.iter().flat_map(|i| i.rate_days());
        days.extend(
            in_form
                .into_iter()
                .chain(importing)
                .filter(|d| *d <= today()),
        );
        days.retain(|d| self.store.needs_rate(Currency::Usd, *d).unwrap_or(false));
        days
    }
}

/// The date in an open dollar form without a rate.
fn form_date(ui: &MainWindow) -> Option<NaiveDate> {
    let form = ui.global::<FormData>();
    let wanted = form.get_open() && form.get_currency() == 1 && form.get_rate().trim().is_empty();
    wanted
        .then(|| format::parse_date(&form.get_trade_date()).ok())
        .flatten()
}

impl Controller {
    /// Asks for all prices, whatever the time.
    pub(super) fn refresh_prices(&self) {
        let instruments = self.state().data.portfolio.instruments.clone();
        self.refresh_some(instruments);
    }

    /// Asks for the prices that can have changed, if it is time.
    pub(super) fn refresh_if_due(&self) {
        let now = Utc::now();
        let check = {
            let state = self.state();
            automatic::next_check(&state.store, &state.data, now)
        };
        let Some(check) = check.filter(|c| c.is_due(now)) else {
            return;
        };
        self.refresh_some(check.instruments);
    }

    fn refresh_some(&self, instruments: Vec<Instrument>) {
        let Some(ui) = self.window() else { return };
        if ui.global::<AppData>().get_refreshing() {
            return;
        }
        let (since, rates_since) = {
            let state = &mut *self.state();
            // if this fails, saving the prices does too, and that is shown
            let _ = automatic::asking(&mut state.store, Utc::now());
            let first = state.data.days.first().map_or_else(today, |d| d.date);
            (first, state.missing_rates(None).into_iter().min())
        };
        self.fetch(instruments, since, rates_since);
    }

    /// Looks up the official rates that are still missing. Asks once per day and start.
    pub(super) fn fetch_missing_rates(&self) {
        let Some(ui) = self.window() else { return };
        if ui.global::<AppData>().get_refreshing() {
            return;
        }
        let first = {
            let mut state = self.state();
            if !state.online {
                return;
            }
            let mut days = state.missing_rates(form_date(&ui));
            days.retain(|d| !state.asked_rates.contains(d));
            state.asked_rates.extend(&days);
            days.into_iter().min()
        };
        if let Some(first) = first {
            self.fetch(Vec::new(), today(), Some(first));
        }
    }

    fn fetch(&self, instruments: Vec<Instrument>, since: NaiveDate, rates: Option<NaiveDate>) {
        let Some(ui) = self.window() else { return };
        let app = ui.global::<AppData>();
        if app.get_refreshing() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.state().prices = Some(receiver);
        app.set_refreshing(true);
        app.set_price_error(false);
        app.set_price_status("".into());

        let weak = ui.as_weak();
        thread::spawn(move || {
            // both only fail once the window is gone
            let _ = sender.send(fetch_prices(&instruments, since, rates));
            let _ = weak.upgrade_in_event_loop(|ui| ui.global::<AppData>().invoke_prices_ready());
        });
    }

    pub(super) fn prices_ready(&self) {
        let Some(ui) = self.window() else { return };
        let refresh = self
            .state()
            .prices
            .take()
            .and_then(|receiver| receiver.try_recv().ok());
        let Some(refresh) = refresh else { return };
        let (status, failures) = self.save_refresh(&refresh);
        let app = ui.global::<AppData>();
        app.set_refreshing(false);
        app.set_price_error(!failures.is_empty());
        app.set_price_status(status.into());
        self.reload();
        self.form_changed();
        ui.global::<PortfolioData>()
            .set_price_failures(failures.join("\n").into());
    }

    /// Saves what arrived; instruments that failed keep their old price.
    /// Returns a status line and the failures.
    fn save_refresh(&self, refresh: &PriceRefresh) -> (String, Vec<String>) {
        let state = &mut *self.state();
        let portfolio = &state.data.portfolio;
        if let Err(e) = automatic::save(&mut state.store, refresh) {
            return (
                "Bijwerken mislukt".into(),
                vec![errors::store(&e, portfolio)],
            );
        }
        let mut status = Vec::new();
        let asked = refresh.quotes.len() + refresh.failures.len();
        if asked > 0 {
            status.push(format!(
                "{}/{asked} koersen bijgewerkt",
                refresh.quotes.len()
            ));
        }
        if refresh.rates_failure.is_some() {
            status.push("wisselkoersen niet opgehaald".into());
        } else if asked == 0 && !refresh.rates.is_empty() {
            status.push("wisselkoersen van de ECB bijgewerkt".into());
        }
        let failures = refresh.failures.iter().map(errors::price);
        let rates = refresh.rates_failure.iter().map(errors::rates);
        (status.join(" · "), failures.chain(rates).collect())
    }
}
