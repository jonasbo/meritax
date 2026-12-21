//! Refreshing prices on a thread, so the window stays responsive.

use std::sync::mpsc;
use std::thread;

use meritax_core::Currency;
use meritax_store::{PriceRefresh, Result as StoreResult, fetch_prices};
use slint::ComponentHandle;

use super::{Controller, today};
use crate::{AppData, PortfolioData, errors};

impl Controller {
    pub(super) fn refresh_prices(&self) {
        let Some(ui) = self.window() else { return };
        let app = ui.global::<AppData>();
        if app.get_refreshing() {
            return;
        }
        let (instruments, since) = {
            let data = &self.state().data;
            let first = data.days.first().map_or_else(today, |d| d.date);
            (data.portfolio.instruments.clone(), first)
        };
        let (sender, receiver) = mpsc::channel();
        self.state().prices = Some(receiver);
        app.set_refreshing(true);
        app.set_price_error(false);
        app.set_price_status("".into());

        let weak = ui.as_weak();
        thread::spawn(move || {
            // both only fail once the window is gone
            let _ = sender.send(fetch_prices(&instruments, since));
            let _ = weak.upgrade_in_event_loop(|ui| ui.global::<AppData>().invoke_prices_ready());
        });
    }

    pub(super) fn prices_ready(&self) {
        let Some(ui) = self.window() else { return };
        let result = self
            .state()
            .prices
            .take()
            .and_then(|receiver| receiver.try_recv().ok());
        let Some(result) = result else { return };
        let (status, failures) = self.save_prices(result);
        let app = ui.global::<AppData>();
        app.set_refreshing(false);
        app.set_price_error(!failures.is_empty());
        app.set_price_status(status.into());
        self.reload();
        ui.global::<PortfolioData>()
            .set_price_failures(failures.join("\n").into());
    }

    /// Saves what arrived; instruments that failed keep their old price.
    /// Returns a status line and the failures.
    fn save_prices(&self, result: StoreResult<PriceRefresh>) -> (String, Vec<String>) {
        let state = &mut *self.state();
        let portfolio = &state.data.portfolio;
        let store = &mut state.store;
        let saved = result.and_then(|refresh| {
            store.save_quotes(&refresh.quotes)?;
            store.save_closes(&refresh.closes)?;
            if let Some(rate) = refresh.usd_per_eur {
                store.save_fx_rate(Currency::Usd, today(), rate, "yahoo")?;
            }
            Ok(refresh)
        });
        match saved {
            Ok(refresh) => {
                let wanted = portfolio
                    .instruments
                    .iter()
                    .filter(|i| i.ticker.is_some())
                    .count();
                let status = format!("{}/{wanted} koersen bijgewerkt", refresh.quotes.len());
                (status, refresh.failures.iter().map(errors::price).collect())
            }
            Err(e) => {
                let message = errors::store(&e, portfolio);
                ("Bijwerken mislukt".into(), vec![message])
            }
        }
    }
}
