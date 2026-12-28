//! Filling the screens, and the callbacks of all but the transaction form and prices.

use std::collections::HashSet;

use chrono::Datelike;
use meritax_core::{Side, Trade, what_if};
use meritax_store::import_transacties;
use rust_decimal::Decimal;
use slint::{ComponentHandle, Model};

use super::charts::show_growth;
use super::{Controller, convert, today};
use crate::view::portfolio::{GAIN_PERIODS, Gains, SINCE_PURCHASE};
use crate::view::transactions::{Filter, Kind, entries, years};
use crate::view::{self, Table, charts, import, portfolio, simulate, tax};
use crate::{
    AppData, MainWindow, PortfolioData, SimData, TaxData, TxData, csv, errors, format, platform,
};

/// How many countries the dashboard lists.
const COUNTRIES: usize = 8;

/// The chosen period of the positions, by its name. Every device has its own.
const GAIN_PERIOD: &str = "device.gain-period";

const ALL_YEARS: &str = "Alle jaren";

impl Controller {
    /// Chooses the period of last time.
    pub(super) fn restore_gain_period(&self, ui: &MainWindow) {
        let saved = self.state().store.setting(GAIN_PERIOD).ok().flatten();
        let index = GAIN_PERIODS
            .iter()
            .position(|p| Some(*p) == saved.as_deref());
        let view = ui.global::<PortfolioData>();
        view.set_gain_periods(convert::strings(GAIN_PERIODS.map(String::from)));
        view.set_gain_period(index.unwrap_or(SINCE_PURCHASE) as i32);
    }

    pub(super) fn choose_gain_period(&self, period: usize) {
        let Some(ui) = self.window() else { return };
        ui.global::<PortfolioData>().set_gain_period(period as i32);
        if let Some(name) = GAIN_PERIODS.get(period) {
            // only a convenience for next time, so a failure to save is no reason to stop
            let _ = self.state().store.save_setting(GAIN_PERIOD, name);
        }
        self.show_portfolio(&ui);
    }

    pub(super) fn show_portfolio(&self, ui: &MainWindow) {
        let mut state = self.state();
        let sort = state.position_sort;
        let data = &state.data;
        let holdings = portfolio::holdings(&data.portfolio, &data.report, &data.quotes);
        let entries = entries(&data.portfolio, &data.report);
        let (regions, left_out) = portfolio::regions(&holdings, &data.allocations);
        let region_table = portfolio::region_table(&holdings, &data.allocations);

        let view = ui.global::<PortfolioData>();
        let priced = portfolio::newest_quote(&data.quotes).map(|at| at.date_naive());
        let gains = Gains {
            period: usize::try_from(view.get_gain_period()).unwrap_or_default(),
            days: &data.position_days,
            priced,
        };
        let positions =
            portfolio::position_table(&data.portfolio, &holdings, &entries, &gains, sort);
        view.set_gain_note(gains.note(&data.days).into());
        view.set_empty(data.empty);
        let prices = portfolio::newest_quote(&data.quotes).map_or_else(
            || "Nog geen koersen".into(),
            |at| format!("Koersen van {}", format::date_time(at)),
        );
        view.set_subtitle(prices.into());
        let totals = portfolio::totals(&holdings);
        let mut kpis = portfolio::kpis(&totals, holdings.len(), &data.days, priced);
        // without a report there is nothing to add up, and zeros would look like real figures
        if !ui.global::<AppData>().get_error().is_empty() {
            for kpi in &mut kpis {
                kpi.value = format::DASH.into();
                kpi.sub.clear();
                kpi.tone = view::Tone::Normal;
            }
        }
        view.set_kpis(convert::kpis(&kpis));
        view.set_regions(convert::regions(&regions));
        let split: Decimal = regions.iter().map(|r| r.value).sum();
        view.set_has_regions(!split.is_zero());
        view.set_region_total(format!("€ {}", format::number(split, 0, 0)).into());
        view.set_countries(convert::regions(&charts::countries(
            &holdings,
            &data.allocations,
            COUNTRIES,
        )));
        view.set_months(convert::months(&charts::months(&data.days)));
        let mut note = "volgens justETF".to_string();
        if left_out > 0 {
            note = format!("{note} · {left_out} zonder koers of verdeling niet meegerekend");
        }
        view.set_region_note(note.into());
        view.set_region_table(convert::table(
            &region_table,
            None,
            &HashSet::new(),
            &view.get_region_table(),
        ));
        view.set_position_count(positions.rows.len() as i32);
        view.set_positions(convert::table(
            &positions,
            Some(sort),
            &state.open_positions,
            &view.get_positions(),
        ));
        show_growth(ui, &data.days);
        state.position_keys = positions.rows.iter().map(|r| r.key).collect();
    }

    pub(super) fn show_transactions(&self, ui: &MainWindow) {
        let state = self.state();
        let view = ui.global::<TxData>();
        let data = &state.data;
        let entries = entries(&data.portfolio, &data.report);
        let years = years(&entries);
        let year = usize::try_from(view.get_year_index() - 1)
            .ok()
            .and_then(|i| years.get(i).copied());
        let filter = Filter {
            search: view.get_search().into(),
            year,
            kind: match view.get_type_index() {
                1 => Some(Kind::Buy),
                2 => Some(Kind::Sell),
                _ => None,
            },
            openings: view.get_openings(),
        };
        let sort = state.transaction_sort;
        let table: Table = view::transactions::table(&entries, &filter, sort);

        let names = [ALL_YEARS.to_string()]
            .into_iter()
            .chain(years.iter().map(i32::to_string));
        view.set_years(convert::strings(names));
        // the list may have changed, so select the same year again
        let index = year.and_then(|y| years.iter().position(|v| *v == y));
        view.set_year_index(index.map_or(0, |i| i as i32 + 1));
        view.set_count(format!("({} / {})", table.rows.len(), entries.len()).into());
        view.set_table(convert::table(
            &table,
            Some(sort),
            &HashSet::new(),
            &view.get_table(),
        ));
    }

    pub(super) fn show_tax(&self, ui: &MainWindow) {
        let mut state = self.state();
        let view = ui.global::<TaxData>();
        let data = &state.data;
        let years = tax::year_table(&data.portfolio, &data.report);
        let sales = tax::sale_table(&data.portfolio, &data.report);
        view.set_years(convert::table(
            &years,
            None,
            &HashSet::new(),
            &view.get_years(),
        ));
        view.set_sales(convert::table(
            &sales,
            None,
            &state.open_sales,
            &view.get_sales(),
        ));
        let year = today().year().max(2026);
        view.set_allowance_title(format!("Belastingvrije ruimte {year}").into());
        view.set_allowances(convert::allowances(&charts::allowances(
            &data.portfolio,
            &data.report,
            year,
        )));
        state.sale_keys = sales.rows.iter().map(|r| r.key).collect();
    }

    pub(super) fn sort_positions(&self, column: usize) {
        let Some(ui) = self.window() else { return };
        // names start A to Z, amounts start with the largest
        self.state().position_sort.click(column, column == 0);
        self.show_portfolio(&ui);
    }

    pub(super) fn sort_transactions(&self, column: usize) {
        let Some(ui) = self.window() else { return };
        self.state().transaction_sort.click(column, column == 3);
        self.show_transactions(&ui);
    }

    pub(super) fn filter_changed(&self) {
        if let Some(ui) = self.window() {
            self.show_transactions(&ui);
        }
    }

    pub(super) fn toggle_position(&self, row: usize) {
        let Some(ui) = self.window() else { return };
        let data = ui.global::<PortfolioData>().get_positions();
        let state = &mut *self.state();
        convert::toggle(&data, row, &state.position_keys, &mut state.open_positions);
    }

    pub(super) fn toggle_sale(&self, row: usize) {
        let Some(ui) = self.window() else { return };
        let data = ui.global::<TaxData>().get_sales();
        let state = &mut *self.state();
        convert::toggle(&data, row, &state.sale_keys, &mut state.open_sales);
    }

    pub(super) fn import_file(&self) {
        let Some(ui) = self.window() else { return };
        let picked = platform::pick_file(
            ui.window(),
            "Importeer transacties.json",
            ("JSON", &["json"]),
        );
        if let Some(path) = picked {
            self.import(&path);
        }
    }

    /// Imports into the empty database and shows the check per position.
    pub fn import(&self, path: &std::path::Path) {
        let Some(ui) = self.window() else { return };
        let result = import_transacties(&mut self.state().store, path);
        let view = ui.global::<PortfolioData>();
        match result {
            Ok(report) => {
                view.set_import_error("".into());
                view.set_import_summary(import::summary(&report).into());
                view.set_import_ok(report.all_ok());
                view.set_import_table(convert::table(
                    &import::table(&report),
                    None,
                    &HashSet::new(),
                    &view.get_import_table(),
                ));
                view.set_needs_review(convert::strings(report.needs_review));
                view.set_imported(true);
                self.reload();
            }
            Err(e) => {
                let message = errors::store(&e, &self.state().data.portfolio);
                view.set_import_error(format!("Niets geïmporteerd. {message}").into());
            }
        }
    }

    pub(super) fn close_import(&self) {
        if let Some(ui) = self.window() {
            ui.global::<PortfolioData>().set_imported(false);
        }
    }

    pub(super) fn export_csv(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<TaxData>();
        if !ui.global::<AppData>().get_error().is_empty() {
            view.set_status_error(true);
            view.set_status("Niet geëxporteerd: los eerst de fout hierboven op.".into());
            return;
        }
        let text = {
            let state = self.state();
            csv::export(&state.data.portfolio, &state.data.report)
        };
        let picked = platform::save_file(
            ui.window(),
            "CSV exporteren",
            ("CSV", &["csv"]),
            &format!("meritax-{}.csv", today().format("%Y-%m-%d")),
            None,
        );
        let Some(path) = picked else { return };
        let result = std::fs::write(&path, text);
        view.set_status_error(result.is_err());
        view.set_status(
            match result {
                Ok(()) => format!("Opgeslagen in {}", path.display()),
                Err(e) => format!("Opslaan mislukt ({e})."),
            }
            .into(),
        );
    }

    /// Lists the open positions, keeping the chosen one if it still exists.
    pub(super) fn show_simulation(&self, ui: &MainWindow) {
        let view = ui.global::<SimData>();
        let labels: Vec<String> = {
            let state = self.state();
            let portfolio = &state.data.portfolio;
            state
                .data
                .report
                .positions
                .iter()
                .map(|p| {
                    format!(
                        "{} · {}",
                        view::account_name(portfolio, p.account_id),
                        view::instrument_name(portfolio, p.instrument_id)
                    )
                })
                .collect()
        };
        let count = labels.len() as i32;
        let chosen = view.get_position();
        // prices also update on their own, which must not undo what is being filled in
        let chosen_label = |labels: &[String]| {
            let i = usize::try_from(chosen).ok()?;
            labels.get(i).cloned()
        };
        let old: Vec<String> = view.get_positions().iter().map(String::from).collect();
        let keep = !view.get_quantity().trim().is_empty()
            && chosen_label(&old).is_some_and(|old| chosen_label(&labels) == Some(old));
        view.set_positions(convert::strings(labels));
        view.set_position(if (0..count).contains(&chosen) {
            chosen
        } else {
            count.min(1) - 1
        });
        if view.get_date().is_empty() {
            view.set_date(format::date(today()).into());
        }
        let price = self.show_hint(&view);
        if !keep {
            view.invoke_edited();
            view.set_price(price.into());
        } else if view.get_has_result() {
            self.simulate();
        }
    }

    /// Shows the units held and fills in the latest quote.
    pub(super) fn position_chosen(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<SimData>();
        view.invoke_edited();
        let price = self.show_hint(&view);
        view.set_price(price.into());
    }

    /// Shows the units held, and returns the latest quote for the price field.
    fn show_hint(&self, view: &SimData) -> String {
        let state = self.state();
        let chosen = usize::try_from(view.get_position())
            .ok()
            .and_then(|i| state.data.report.positions.get(i));
        let Some(position) = chosen else {
            view.set_hint("Geen open posities om te verkopen.".into());
            return String::new();
        };
        let quote = state
            .data
            .quotes
            .iter()
            .find(|q| q.instrument_id == position.instrument_id);
        let price = quote.map_or_else(
            || "nog geen koers bekend".into(),
            |q| format!("laatste koers van {}", format::date_time(q.at)),
        );
        view.set_hint(
            format!(
                "{} stuks in bezit · {price}",
                format::quantity(position.quantity)
            )
            .into(),
        );
        quote
            .map(|q| format::plain(q.price_eur))
            .unwrap_or_default()
    }

    pub(super) fn simulate(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<SimData>();
        view.invoke_edited();
        match self.what_if_sale(&view) {
            Ok(result) => {
                view.set_kpis(convert::kpis(&result.kpis));
                let none = HashSet::new();
                view.set_lots(convert::table(&result.lots, None, &none, &view.get_lots()));
                view.set_owners(convert::table(
                    &result.owners,
                    None,
                    &none,
                    &view.get_owners(),
                ));
                view.set_note(result.note.into());
                view.set_has_result(true);
            }
            Err(message) => view.set_error(message.into()),
        }
    }

    fn what_if_sale(&self, view: &SimData) -> Result<simulate::Simulation, String> {
        let state = self.state();
        let data = &state.data;
        let position = usize::try_from(view.get_position())
            .ok()
            .and_then(|i| data.report.positions.get(i))
            .ok_or("Kies een rekening en ETF.")?;
        let positive = |label: &str, text: &str| match format::parse_decimal(text) {
            Ok(value) if value > Decimal::ZERO => Ok(value),
            Ok(_) => Err(format!("{label} moet groter dan 0 zijn.")),
            Err(e) => Err(format!("{label}: {e}.")),
        };
        let sale = Trade {
            id: 0,
            account_id: position.account_id,
            instrument_id: position.instrument_id,
            order_date: None,
            trade_date: format::parse_date(&view.get_date()).map_err(|e| format!("Datum: {e}."))?,
            side: Side::Sell,
            quantity: positive("Aantal", &view.get_quantity())?,
            price: positive("Prijs", &view.get_price())?,
            currency: meritax_core::Currency::Eur,
            fx_rate: None,
            fees_eur: None,
            net_eur: None,
            tax_withheld_eur: None,
            reference: None,
        };
        let result =
            what_if(&data.portfolio, sale).map_err(|e| errors::engine(&e, &data.portfolio))?;
        Ok(simulate::simulation(&data.portfolio, &result))
    }
}
