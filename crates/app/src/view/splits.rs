//! The list of share splits on the Beheer screen.

use meritax_core::{Portfolio, Split};
use meritax_store::StoredSplit;

use super::*;
use crate::admin::MANUAL;
use crate::format;

const COLUMNS: [Column; 5] = [
    text_column("ETF", 300.0),
    text_column("Datum", 100.0),
    text_column("Verhouding", 110.0),
    text_column("Bron", 100.0),
    text_column("Toegepast", 100.0),
];

/// `4 voor 1`: new units for old ones.
pub fn ratio(split: &Split) -> String {
    format!(
        "{} voor {}",
        format::quantity(split.new_units),
        format::quantity(split.old_units)
    )
}

pub fn table(portfolio: &Portfolio, splits: &[StoredSplit]) -> Table {
    let rows = splits
        .iter()
        .map(|s| Row {
            key: (s.id, 0),
            cells: vec![
                Cell::new(instrument_name(portfolio, s.split.instrument_id)),
                Cell::new(format::date(s.split.date)),
                Cell::new(ratio(&s.split)),
                Cell::muted(if s.source == MANUAL {
                    "handmatig"
                } else {
                    "Yahoo"
                }),
                if s.applied {
                    Cell::new("ja")
                } else {
                    Cell::muted("nee")
                },
            ],
            editable: true,
            ..Row::default()
        })
        .collect();
    Table {
        columns: COLUMNS.to_vec(),
        rows,
        ..Table::default()
    }
}
