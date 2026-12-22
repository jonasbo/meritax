//! The Doelmix screen: targets per region and metal, and what to buy next.

use std::collections::HashSet;
use std::rc::Rc;

use rust_decimal::Decimal;
use slint::{ComponentHandle, Model};

use super::{Controller, Data, convert};
use crate::view::mix::{self, Mix};
use crate::view::portfolio;
use crate::{MainWindow, MixData, errors, format};

const DEPOSIT: &str = "mix.deposit";
const MAX_ORDERS: &str = "mix.max_orders";

fn mix_of(data: &Data) -> Mix {
    let holdings = portfolio::holdings(&data.portfolio, &data.report, &data.quotes);
    mix::mix(&holdings, &data.allocations, &data.targets)
}

/// Each group with the text of its target field.
fn fields(view: &MixData, mix: &Mix) -> Vec<(String, String)> {
    let texts = view.get_targets();
    mix.groups
        .iter()
        .enumerate()
        .map(|(i, group)| {
            let text = texts.row_data(i).unwrap_or_default();
            (group.name.clone(), text.into())
        })
        .collect()
}

fn show_total(view: &MixData, mix: &Mix) {
    let (total, ok) = mix::target_total(&fields(view, mix));
    view.set_total(total.into());
    view.set_total_ok(ok);
}

impl Controller {
    /// Fills in the deposit of last time.
    pub(super) fn restore_deposit(&self, ui: &MainWindow) {
        let view = ui.global::<MixData>();
        let state = self.state();
        let saved = |key| state.store.setting(key).ok().flatten();
        view.set_deposit(saved(DEPOSIT).unwrap_or_default().into());
        if let Some(index) = saved(MAX_ORDERS).and_then(|v| v.parse().ok()) {
            view.set_max_orders(index);
        }
    }

    pub(super) fn show_mix(&self, ui: &MainWindow) {
        let state = self.state();
        let data = &state.data;
        let view = ui.global::<MixData>();
        let mix = mix_of(data);
        view.set_has_target(!data.targets.is_empty());
        view.set_has_value(!mix.total().is_zero());
        // another group would shift what is typed to the wrong line
        if !view.get_dirty() || view.get_targets().row_count() != mix.groups.len() {
            let texts = mix.groups.iter().map(|g| mix::field(g.target));
            view.set_targets(convert::strings(texts));
            view.set_dirty(false);
        }
        show_total(&view, &mix);
        view.set_note(
            match mix.left_out {
                0 => String::new(),
                1 => "1 positie zonder koers of verdeling niet meegerekend".into(),
                n => format!("{n} posities zonder koers of verdeling niet meegerekend"),
            }
            .into(),
        );
        view.set_etfs(convert::mix_etfs(&mix::choices(
            &data.portfolio,
            &data.quotes,
            &data.allocations,
            &data.skipped,
        )));
        show_deposit(&view, data, &mix);
    }

    fn target_edited(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<MixData>();
        view.set_dirty(true);
        view.set_error("".into());
        show_total(&view, &mix_of(&self.state().data));
    }

    fn save_targets(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<MixData>();
        let result = {
            let state = &mut *self.state();
            let fields = fields(&view, &mix_of(&state.data));
            mix::targets(&fields).and_then(|targets| {
                let saved = state.store.save_targets(&targets);
                saved.map_err(|e| errors::store(&e, &state.data.portfolio))
            })
        };
        view.set_error(result.as_ref().err().cloned().unwrap_or_default().into());
        if result.is_ok() {
            view.set_dirty(false);
            self.reload();
        }
    }

    fn undo_targets(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<MixData>();
        view.set_dirty(false);
        view.set_error("".into());
        self.show_mix(&ui);
    }

    /// Fills the target fields with the current mix, without saving it.
    fn copy_current_mix(&self) {
        let Some(ui) = self.window() else { return };
        let current = mix::current_as_target(&mix_of(&self.state().data));
        let texts = current.into_iter().map(mix::field);
        ui.global::<MixData>().set_targets(convert::strings(texts));
        self.target_edited();
    }

    fn deposit_edited(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<MixData>();
        let state = &mut *self.state();
        // only a convenience for next time, so a failure to save is no reason to stop
        let _ = state.store.save_setting(DEPOSIT, &view.get_deposit());
        let orders = view.get_max_orders().to_string();
        let _ = state.store.save_setting(MAX_ORDERS, &orders);
        show_deposit(&view, &state.data, &mix_of(&state.data));
    }

    fn use_etf(&self, id: i64, used: bool) {
        let Some(ui) = self.window() else { return };
        let result = {
            let state = &mut *self.state();
            let changed = state.store.set_skipped(id, !used);
            changed
                .and_then(|()| state.store.skipped())
                .map(|skipped| state.data.skipped = skipped)
                .map_err(|e| errors::store(&e, &state.data.portfolio))
        };
        let view = ui.global::<MixData>();
        view.set_error(result.err().unwrap_or_default().into());
        let data = &self.state().data;
        show_deposit(&view, data, &mix_of(data));
    }

    pub(super) fn bind_mix(self: &Rc<Self>, ui: &MainWindow) {
        let view = ui.global::<MixData>();
        let c = self.clone();
        view.on_target_edited(move || c.target_edited());
        let c = self.clone();
        view.on_save(move || c.save_targets());
        let c = self.clone();
        view.on_undo(move || c.undo_targets());
        let c = self.clone();
        view.on_copy_current(move || c.copy_current_mix());
        let c = self.clone();
        view.on_deposit_edited(move || c.deposit_edited());
        let c = self.clone();
        view.on_use_etf(move |id, used| c.use_etf(id.into(), used));
    }
}

/// The suggested orders, and the comparison that shows their effect.
fn show_deposit(view: &MixData, data: &Data, mix: &Mix) {
    let has_target = !data.targets.is_empty();
    let text = view.get_deposit();
    let advice = if !has_target || text.trim().is_empty() {
        Ok(None)
    } else {
        format::parse_decimal(&text)
            .map_err(|e| format!("Bedrag: {e}."))
            .and_then(|deposit| {
                if deposit <= Decimal::ZERO {
                    return Err("Bedrag moet groter dan 0 zijn.".into());
                }
                let orders = usize::try_from(view.get_max_orders()).unwrap_or_default() + 1;
                mix::advice(
                    &data.portfolio,
                    mix,
                    &data.allocations,
                    &data.quotes,
                    &data.skipped,
                    deposit,
                    orders,
                )
                .map(Some)
            })
    };
    view.set_deposit_error(advice.as_ref().err().cloned().unwrap_or_default().into());
    let advice = advice.ok().flatten();
    let after = advice.as_ref().map(|a| a.after.as_slice());
    view.set_lines(convert::mix_lines(&mix::lines(mix, has_target, after)));
    view.set_has_advice(advice.is_some());
    if let Some(advice) = &advice {
        view.set_orders(convert::table(
            &advice.orders,
            None,
            &HashSet::new(),
            &view.get_orders(),
        ));
        view.set_summary(advice.summary.as_str().into());
    }
}
