//! The Toekomst screen, which is calculated again with every change of its fields.

use std::collections::HashSet;
use std::rc::Rc;

use slint::{ComponentHandle, SharedString};

use super::{Controller, convert, today};
use crate::view::outlook::{OutlookInput, outlook};
use crate::view::portfolio;
use crate::{MainWindow, OutlookData};

const MONTHLY: &str = "outlook.monthly";
const RETURN: &str = "outlook.return";
const YEARS: &str = "outlook.years";
const INFLATION: &str = "outlook.inflation";

impl Controller {
    /// Fills in the assumptions of last time.
    pub(super) fn restore_outlook(&self, ui: &MainWindow) {
        let view = ui.global::<OutlookData>();
        let state = self.state();
        let saved = |key, default: &str| -> SharedString {
            let value = state.store.setting(key).ok().flatten();
            value.unwrap_or_else(|| default.into()).into()
        };
        view.set_monthly(saved(MONTHLY, ""));
        view.set_yearly_return(saved(RETURN, "5"));
        view.set_years(saved(YEARS, "20"));
        view.set_inflation(saved(INFLATION, "2"));
    }

    pub(super) fn show_outlook(&self, ui: &MainWindow) {
        let state = self.state();
        let data = &state.data;
        let view = ui.global::<OutlookData>();
        let input = OutlookInput {
            monthly: view.get_monthly().into(),
            yearly_return: view.get_yearly_return().into(),
            years: view.get_years().into(),
            inflation: view.get_inflation().into(),
        };
        let holdings = portfolio::holdings(&data.portfolio, &data.report, &data.quotes);
        let result = outlook(&data.portfolio, &data.report, &holdings, &input, today());
        view.set_hovered(-1);
        view.set_has_result(result.is_ok());
        let shown = match result {
            Ok(shown) => shown,
            Err(message) => return view.set_error(message.into()),
        };
        view.set_error("".into());
        view.set_kpis(convert::kpis(&shown.kpis));
        view.set_chart(convert::growth(&shown.chart));
        let none = HashSet::new();
        let table = |table, old| convert::table(table, None, &none, &old);
        view.set_scenarios(table(&shown.scenarios, view.get_scenarios()));
        view.set_table(table(&shown.years, view.get_table()));
        view.set_note(shown.note.into());
    }

    fn outlook_edited(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<OutlookData>();
        {
            let store = &mut self.state().store;
            for (key, value) in [
                (MONTHLY, view.get_monthly()),
                (RETURN, view.get_yearly_return()),
                (YEARS, view.get_years()),
                (INFLATION, view.get_inflation()),
            ] {
                // only a convenience for next time, so a failure to save is no reason to stop
                let _ = store.save_setting(key, &value);
            }
        }
        self.show_outlook(&ui);
    }

    pub(super) fn bind_outlook(self: &Rc<Self>, ui: &MainWindow) {
        let c = self.clone();
        ui.global::<OutlookData>()
            .on_edited(move || c.outlook_edited());
    }
}
