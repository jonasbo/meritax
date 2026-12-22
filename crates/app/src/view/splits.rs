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
    text_column("Toegepast", 120.0),
];

/// `4 voor 1`: new units for old ones.
pub fn ratio(split: &Split) -> String {
    format!(
        "{} voor {}",
        format::quantity(split.new_units),
        format::quantity(split.old_units)
    )
}

/// A reported split that waits for an answer.
#[derive(Debug, PartialEq, Eq)]
pub struct Question {
    pub id: i64,
    pub text: String,
    /// The units held on the eve of the split, as recorded and converted.
    pub now: String,
    pub converted: String,
}

/// True if a split waits for an answer that would make a difference.
fn is_open(portfolio: &Portfolio, stored: &StoredSplit) -> bool {
    let split = &stored.split;
    !stored.answered
        && !portfolio
            .units_before(split.instrument_id, split.date)
            .is_zero()
}

/// The oldest open question, as a later split counts on the earlier ones.
pub fn question(portfolio: &Portfolio, splits: &[StoredSplit]) -> Option<Question> {
    let open = splits.iter().filter(|s| is_open(portfolio, s));
    let stored = open.min_by_key(|s| s.split.date)?;
    let split = &stored.split;
    let units = portfolio.units_before(split.instrument_id, split.date);
    let converted = units
        .checked_mul(split.new_units)
        .and_then(|u| u.checked_div(split.old_units))
        .map_or_else(|| "?".into(), format::quantity);
    let now = format::quantity(units);
    Some(Question {
        id: stored.id,
        text: format!(
            "Yahoo meldt een splitsing van {} op {}: {}. Volgens je transacties had je er net \
             daarvoor {now}. Zijn dat nog oude stuks, dan worden het er {converted}.",
            instrument_name(portfolio, split.instrument_id),
            format::date(split.date),
            ratio(split),
        ),
        now,
        converted,
    })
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
                } else if is_open(portfolio, s) {
                    Cell::new("nog te kiezen")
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

#[cfg(test)]
mod tests {
    use rust_decimal::Decimal;

    use super::*;
    use crate::view::fixtures;

    fn stored(id: i64, date: (i32, u32, u32)) -> StoredSplit {
        StoredSplit {
            id,
            split: Split {
                instrument_id: 1,
                date: chrono::NaiveDate::from_ymd_opt(date.0, date.1, date.2).unwrap(),
                new_units: Decimal::from(3),
                old_units: Decimal::ONE,
            },
            source: "yahoo".into(),
            applied: false,
            answered: false,
        }
    }

    #[test]
    fn asks_about_the_oldest_split_that_matters() {
        let (portfolio, _) = fixtures::data();
        // the ETF was not held yet in 2024
        let mut splits = vec![
            stored(3, (2026, 7, 1)),
            stored(2, (2026, 5, 4)),
            stored(1, (2024, 5, 6)),
        ];
        let first = question(&portfolio, &splits).unwrap();
        assert_eq!(first.id, 2);
        assert_eq!((&*first.now, &*first.converted), ("15", "45"));
        assert!(
            first
                .text
                .contains("van Demo World op 04/05/2026: 3 voor 1.")
        );

        splits[1].answered = true;
        assert_eq!(question(&portfolio, &splits).unwrap().id, 3);
        splits[0].answered = true;
        assert_eq!(question(&portfolio, &splits), None);
    }
}
