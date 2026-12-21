//! The outcome of importing transacties.json.

use meritax_store::ImportReport;

use super::*;
use crate::format;

const COLUMNS: [Column; 7] = [
    text_column("ISIN", 150.0).stretch(),
    number_column("Aantal oud", 100.0),
    number_column("Aantal nieuw", 110.0),
    number_column("Kostprijs oud", 130.0),
    number_column("Kostprijs nieuw", 130.0),
    number_column("Kosten", 90.0),
    text_column("Controle", 110.0),
];

pub fn summary(report: &ImportReport) -> String {
    let differences = report.positions.iter().filter(|p| !p.ok).count();
    if differences == 0 {
        format!("Alle {} posities kloppen.", report.positions.len())
    } else {
        format!(
            "Afwijking bij {differences} van {} posities.",
            report.positions.len()
        )
    }
}

pub fn table(report: &ImportReport) -> Table {
    let rows = report
        .positions
        .iter()
        .enumerate()
        .map(|(i, p)| Row {
            key: (i as i64, 0),
            cells: vec![
                Cell::new(&p.isin),
                Cell::new(format::quantity(p.old_quantity)),
                Cell::new(format::quantity(p.new_quantity)),
                Cell::new(format::eur(p.old_cost_eur)),
                Cell::new(format::eur(p.new_cost_eur)),
                Cell::new(format::eur(p.fees_eur)),
                if p.ok {
                    Cell::chip("ok", Tone::Positive)
                } else {
                    Cell::chip("afwijking", Tone::Negative)
                },
            ],
            ..Row::default()
        })
        .collect();
    Table {
        columns: COLUMNS.to_vec(),
        rows,
        ..Table::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meritax_store::PositionCheck;
    use rust_decimal_macros::dec;

    #[test]
    fn marks_differences() {
        let check = |ok| PositionCheck {
            isin: "XX1".into(),
            old_quantity: dec!(1),
            new_quantity: dec!(1),
            old_cost_eur: dec!(10),
            new_cost_eur: dec!(9),
            fees_eur: dec!(1),
            ok,
        };
        let report = ImportReport {
            positions: vec![check(true), check(false)],
            needs_review: Vec::new(),
        };
        assert_eq!(summary(&report), "Afwijking bij 1 van 2 posities.");
        assert_eq!(table(&report).rows[1].cells[6].text, "afwijking");
    }
}
