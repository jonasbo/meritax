//! The result of a simulated sale.

use meritax_core::*;

use super::portfolio::Kpi;
use super::tax::{self, LOT_COLUMNS};
use super::*;
use crate::format::{self, DASH};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Simulation {
    pub kpis: Vec<Kpi>,
    pub lots: Table,
    pub owners: Table,
    pub note: String,
}

const OWNER_COLUMNS: [Column; 6] = [
    text_column("Persoon en jaar", 250.0).stretch(),
    number_column("Meerwaarden", 130.0),
    number_column("Minderwaarden", 130.0),
    number_column("Belastbaar", 120.0),
    number_column("Belasting", 120.0),
    number_column("Saldo", 140.0),
];

fn owner_row(portfolio: &Portfolio, y: &PersonYear) -> Row {
    let name = format!("{} · {}", tax::person_name(portfolio, y.person_id), y.year);
    Row {
        key: (y.person_id, y.year.into()),
        cells: vec![
            Cell::new(name),
            Cell::new(format::eur(y.gains_eur)),
            Cell::new(format::eur(y.losses_eur)),
            Cell::new(format::eur(y.taxable_eur)),
            Cell::new(format::eur(y.tax_eur)),
            tax::balance_cell(y.balance_eur),
        ],
        ..Row::default()
    }
}

fn notes(result: &WhatIf) -> String {
    let flag = |set: bool, text: &'static str| set.then_some(text);
    let notes = [
        flag(
            result.years_after.iter().any(|y| y.provisional),
            tax::PROVISIONAL,
        ),
        flag(
            result.years_after.iter().any(|y| y.incomplete),
            tax::INCOMPLETE,
        ),
        flag(result.sale.estimated, "geschat: een wisselkoers ontbreekt"),
    ];
    notes.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

pub fn simulation(portfolio: &Portfolio, result: &WhatIf) -> Simulation {
    let sale = &result.sale;
    let kpi = |label, value, tone| Kpi {
        label,
        value,
        sub: String::new(),
        tone,
    };
    let extra = result.tax_after_eur - result.tax_before_eur;
    let gain = match sale.gain_eur {
        Some(gain) => kpi("Meerwaarde", format::eur(gain), Tone::of(gain)),
        None => Kpi {
            sub: "niet berekend: obligatiefonds".into(),
            ..kpi("Meerwaarde", DASH.into(), Tone::Muted)
        },
    };
    Simulation {
        kpis: vec![
            gain,
            kpi("Opbrengst", format::eur(sale.proceeds_eur), Tone::Normal),
            kpi(
                "Belasting zonder deze verkoop",
                format::eur(result.tax_before_eur),
                Tone::Normal,
            ),
            kpi(
                "Belasting met deze verkoop",
                format::eur(result.tax_after_eur),
                Tone::Normal,
            ),
            // more tax is bad news, so the colours flip
            kpi("Extra belasting", format::eur(extra), Tone::of(-extra)),
        ],
        lots: Table {
            columns: LOT_COLUMNS.to_vec(),
            rows: sale
                .matches
                .iter()
                .enumerate()
                .map(|(i, lot)| Row {
                    key: (i as i64, 0),
                    cells: tax::lot_cells(lot, sale.gain_eur.is_some(), sale.estimated),
                    ..Row::default()
                })
                .collect(),
            ..Table::default()
        },
        owners: Table {
            columns: OWNER_COLUMNS.to_vec(),
            rows: result
                .years_after
                .iter()
                .map(|y| owner_row(portfolio, y))
                .collect(),
            ..Table::default()
        },
        note: notes(result),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures;
    use rust_decimal_macros::dec;

    #[test]
    fn shows_the_extra_tax() {
        let (portfolio, report) = fixtures::data();
        let result = WhatIf {
            sale: report.sales[0].clone(),
            tax_before_eur: dec!(10),
            tax_after_eur: dec!(14),
            years_after: report.years.clone(),
        };
        let shown = simulation(&portfolio, &result);
        assert_eq!(shown.kpis[4].value, "€ 4,00");
        assert_eq!(shown.kpis[4].tone, Tone::Negative);
        assert_eq!(shown.lots.rows.len(), 1);
        assert_eq!(shown.owners.rows.len(), 1);
        assert!(shown.note.contains(tax::PROVISIONAL));
    }
}
