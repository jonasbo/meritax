//! What a bank file would add, before it is imported.

use meritax_core::{Currency, Side};

use super::*;
use crate::bank::review::{self, Review, Status, Unknown};
use crate::format;

const COLUMNS: [Column; 9] = [
    number_column("Regel", 60.0),
    text_column("Import", 110.0),
    text_column("Datum", 100.0),
    text_column("Type", 90.0),
    text_column("ETF", 330.0),
    number_column("Aantal", 90.0),
    number_column("Prijs", 110.0),
    number_column("Kosten", 100.0),
    number_column("Netto", 120.0),
];

/// Rows that need a look come first.
fn urgency(status: Status) -> u8 {
    match status {
        Status::Unreadable => 0,
        Status::Unmatched => 1,
        Status::Doubtful => 2,
        Status::New => 3,
        Status::Known => 4,
    }
}

fn chip(row: &review::Row) -> Cell {
    match (row.included, row.status) {
        (true, _) => Cell::chip("nieuw", Tone::Positive),
        (_, Status::Unreadable) => Cell::chip("onleesbaar", Tone::Negative),
        (_, Status::Unmatched) => Cell::chip("kies ETF", Tone::Accent),
        (_, Status::Doubtful) => Cell::chip("nakijken", Tone::Negative),
        (_, Status::New) => Cell::chip("genegeerd", Tone::Muted),
        (_, Status::Known) => Cell::chip("al aanwezig", Tone::Muted),
    }
}

fn row(row: &review::Row) -> Row {
    let mut cells = vec![Cell::muted(row.line.to_string()), chip(row)];
    match &row.trade {
        None => {
            cells.extend([Cell::default(), Cell::default(), Cell::new(&row.note)]);
            cells.extend(std::iter::repeat_n(Cell::default(), 4));
        }
        Some(trade) => {
            let symbol = match trade.currency {
                Currency::Eur => "€",
                Currency::Usd => "$",
            };
            let side = match trade.side {
                Side::Buy => "Aankoop",
                Side::Sell => "Verkoop",
            };
            cells.extend([
                Cell::new(format::date(trade.trade_date)),
                Cell::new(side),
                Cell::new(&row.security).note(&row.note),
                Cell::new(format::quantity(trade.quantity)),
                Cell::new(format::unit_price(symbol, trade.price, 4)),
                Cell::new(format::eur_or_dash(trade.fees_eur)),
                Cell::new(format::eur_or_dash(trade.net_eur)),
            ]);
        }
    }
    Row {
        key: (row.line as i64, 0),
        cells,
        editable: row.selectable(),
        action: if row.included { "Negeer" } else { "Neem op" },
        ..Row::default()
    }
}

pub fn table(review: &Review) -> Table {
    let mut rows: Vec<&review::Row> = review.rows.iter().collect();
    rows.sort_by_key(|r| (urgency(r.status), r.line));
    Table {
        columns: COLUMNS.to_vec(),
        rows: rows.into_iter().map(row).collect(),
        ..Table::default()
    }
}

/// `1 transactie`, `2 transacties`
pub fn transactions(count: usize) -> String {
    format!("{count} transactie{}", if count == 1 { "" } else { "s" })
}

pub fn summary(review: &Review) -> String {
    let count = |status| review.rows.iter().filter(|r| r.status == status).count();
    let parts: Vec<String> = [
        (count(Status::New), "nieuw"),
        (count(Status::Known), "al aanwezig"),
        (count(Status::Doubtful), "na te kijken"),
        (count(Status::Unmatched), "zonder ETF"),
        (count(Status::Unreadable), "onleesbaar"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, what)| format!("{n} {what}"))
    .collect();
    if parts.is_empty() {
        return "Geen aankopen of verkopen gevonden.".into();
    }
    format!("{}: {}.", transactions(review.rows.len()), parts.join(", "))
}

/// The rows that are no purchase or sale, so that nobody has to wonder where they went.
pub fn other(review: &Review) -> String {
    const SHOWN: usize = 8;
    if review.other.is_empty() {
        return String::new();
    }
    let kinds = review.other.iter().take(SHOWN);
    let mut kinds: Vec<String> = kinds.map(|(what, n)| format!("{what} ({n})")).collect();
    if review.other.len() > SHOWN {
        kinds.push("…".into());
    }
    let total: usize = review.other.iter().map(|(_, n)| n).sum();
    format!(
        "Overgeslagen, geen aankoop of verkoop: {total} ({}).",
        kinds.join(", ")
    )
}

pub fn security(unknown: &Unknown) -> String {
    let isin = unknown.isin.as_deref();
    let names = [Some(unknown.name.as_str()), isin];
    let names: Vec<&str> = names
        .into_iter()
        .flatten()
        .filter(|n| !n.is_empty())
        .collect();
    format!("{} · {}", names.join(" · "), transactions(unknown.rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(line: usize, status: Status) -> review::Row {
        review::Row {
            line,
            trade: None,
            security: String::new(),
            status,
            note: "Datum ontbreekt.".into(),
            included: false,
        }
    }

    #[test]
    fn problems_come_first_and_everything_is_counted() {
        let review = Review {
            rows: vec![line(2, Status::Known), line(3, Status::Unreadable)],
            other: vec![("Dividend".into(), 2), ("Storting".into(), 1)],
            ..Review::default()
        };
        let table = table(&review);
        assert_eq!(table.rows[0].key.0, 3);
        assert_eq!(table.rows[0].cells.len(), COLUMNS.len());
        assert!(!table.rows[0].editable);
        assert_eq!(
            summary(&review),
            "2 transacties: 1 al aanwezig, 1 onleesbaar."
        );
        assert!(other(&review).contains("3 (Dividend (2), Storting (1))"));
        assert_eq!(other(&Review::default()), "");
    }
}
