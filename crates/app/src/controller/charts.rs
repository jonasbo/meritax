//! The growth chart, which is redrawn when its period or measure changes.

use meritax_core::DayValue;
use slint::ComponentHandle;

use super::{Controller, convert};
use crate::view::charts::{PERIODS, growth_chart, in_period};
use crate::{GrowthData, MainWindow};

/// Draws the chosen period of `days`.
pub(super) fn show_growth(ui: &MainWindow, days: &[DayValue]) {
    let view = ui.global::<GrowthData>();
    let period = usize::try_from(view.get_period()).unwrap_or_default();
    let days = in_period(days, period);
    let chart = growth_chart(days, view.get_returns());
    view.set_periods(convert::strings(PERIODS.map(String::from)));
    view.set_hovered(-1);
    view.set_chart(convert::growth(&chart));
    let note = if days.iter().any(|d| d.estimated) {
        "Stippellijn = geschat met de laatst bekende koers. \"Koersen bijwerken\" haalt de \
         ontbrekende dagkoersen op voor ETF's met een ticker."
    } else {
        ""
    };
    view.set_note(note.into());
}

impl Controller {
    pub(super) fn growth_changed(&self) {
        if let Some(ui) = self.window() {
            show_growth(&ui, &self.state().data.days);
        }
    }
}
