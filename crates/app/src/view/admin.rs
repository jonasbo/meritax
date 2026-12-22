//! The lists of the Beheer screen.

use meritax_core::*;
use meritax_store::Quote;
use rust_decimal::Decimal;

use super::tax::person_name;
use super::*;
use crate::admin::{MANUAL, percent_field};
use crate::format::{self, DASH};

pub const PERSON_COLUMNS: [Column; 2] =
    [text_column("Naam", 220.0), text_column("Rekeningen", 420.0)];

pub const ACCOUNT_COLUMNS: [Column; 3] = [
    text_column("Rekening", 240.0),
    text_column("Bank of broker", 180.0),
    text_column("Eigenaars", 320.0),
];

pub const ETF_COLUMNS: [Column; 7] = [
    text_column("Naam", 230.0),
    text_column("Ticker", 100.0),
    text_column("Categorie", 135.0),
    number_column("TER", 75.0),
    number_column("Beurstaks", 95.0),
    text_column("Obligaties", 90.0),
    number_column("Slotkoers 2025", 125.0),
];

pub const QUOTE_COLUMNS: [Column; 4] = [
    text_column("ETF", 320.0),
    number_column("Laatste koers", 130.0),
    text_column("Datum", 160.0),
    text_column("Bron", 120.0),
];

pub const YEAR_COLUMNS: [Column; 5] = [
    text_column("Jaar", 80.0),
    number_column("Tarief", 90.0),
    number_column("Vrijstelling", 140.0),
    number_column("Extra per jaar", 140.0),
    number_column("Maximum extra", 140.0),
];

fn row(id: i64, cells: Vec<Cell>) -> Row {
    Row {
        key: (id, 0),
        cells,
        editable: true,
        ..Row::default()
    }
}

fn table(columns: &[Column], rows: Vec<Row>) -> Table {
    Table {
        columns: columns.to_vec(),
        rows,
        ..Table::default()
    }
}

pub fn person_table(portfolio: &Portfolio) -> Table {
    let rows = portfolio
        .persons
        .iter()
        .map(|p| {
            let accounts: Vec<&str> = portfolio
                .accounts
                .iter()
                .filter(|a| a.owners.iter().any(|o| o.person_id == p.id))
                .map(|a| a.name.as_str())
                .collect();
            let accounts = if accounts.is_empty() {
                Cell::muted(DASH)
            } else {
                Cell::new(accounts.join(", "))
            };
            row(p.id, vec![Cell::new(&p.name), accounts])
        })
        .collect();
    table(&PERSON_COLUMNS, rows)
}

pub fn account_table(portfolio: &Portfolio) -> Table {
    let rows = portfolio
        .accounts
        .iter()
        .map(|a| {
            let owners: Vec<String> = a
                .owners
                .iter()
                .map(|o| {
                    format!(
                        "{} {} %",
                        person_name(portfolio, o.person_id),
                        percent_field(o.share)
                    )
                })
                .collect();
            row(
                a.id,
                vec![
                    Cell::new(&a.name),
                    Cell::new(&a.broker),
                    Cell::new(owners.join(" · ")),
                ],
            )
        })
        .collect();
    table(&ACCOUNT_COLUMNS, rows)
}

fn or_dash(text: Option<String>) -> Cell {
    text.filter(|t| !t.is_empty())
        .map_or_else(|| Cell::muted(DASH), Cell::new)
}

pub fn etf_table(portfolio: &Portfolio) -> Table {
    let rows = portfolio
        .instruments
        .iter()
        .map(|i| {
            let close = i.close_2025.as_ref().map_or_else(
                || Cell::muted(DASH),
                |c| Cell::new(format::unit_price("€", c.price_eur, 4)).note(format::date(c.date)),
            );
            row(
                i.id,
                vec![
                    Cell::new(&i.name).note(&i.isin),
                    or_dash(i.ticker.clone()),
                    or_dash(Some(i.category.clone())),
                    or_dash(i.ter_pct.map(|t| format!("{} %", format::number(t, 2, 4)))),
                    exchange_tax_cell(i),
                    Cell::new(if i.holds_bonds { "ja" } else { "nee" }),
                    close,
                ],
            )
        })
        .collect();
    table(&ETF_COLUMNS, rows)
}

fn source_label(source: &str) -> &str {
    match source {
        MANUAL => "handmatig",
        "yahoo" => "Yahoo",
        "import" => "import",
        other => other,
    }
}

/// The price that counts now, per ETF.
pub fn quote_table(portfolio: &Portfolio, quotes: &[Quote]) -> Table {
    let rows = portfolio
        .instruments
        .iter()
        .map(|i| {
            let mut cells = vec![Cell::new(&i.name).note(&i.isin)];
            match quotes.iter().find(|q| q.instrument_id == i.id) {
                Some(q) => cells.extend([
                    Cell::new(format::unit_price("€", q.price_eur, 4)),
                    Cell::new(format::date_time(q.at)),
                    Cell::muted(source_label(&q.source)),
                ]),
                None => cells.extend([Cell::muted(DASH), Cell::muted(DASH), Cell::muted(DASH)]),
            }
            Row {
                key: (i.id, 0),
                cells,
                ..Row::default()
            }
        })
        .collect();
    table(&QUOTE_COLUMNS, rows)
}

pub fn year_table(portfolio: &Portfolio) -> Table {
    let rows = portfolio
        .tax_years
        .iter()
        .map(|y| {
            row(
                y.year.into(),
                vec![
                    Cell::new(y.year.to_string()),
                    Cell::new(format!(
                        "{} %",
                        format::number(y.rate * Decimal::ONE_HUNDRED, 0, 4)
                    )),
                    Cell::new(format::eur(y.exemption)),
                    Cell::new(format::eur(y.carry_slice)),
                    Cell::new(format::eur(y.carry_cap)),
                ],
            )
        })
        .collect();
    table(&YEAR_COLUMNS, rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures;

    #[test]
    fn lists_show_owners_and_latest_prices() {
        let (portfolio, _) = fixtures::data();
        assert_eq!(person_table(&portfolio).rows[0].cells[1].text, "Effecten");
        assert_eq!(account_table(&portfolio).rows[0].cells[2].text, "An 100 %");
        assert_eq!(etf_table(&portfolio).rows[0].cells[3].text, "0,20 %");
        let quotes = quote_table(&portfolio, &fixtures::quotes());
        assert_eq!(quotes.rows[0].cells[3].text, "Yahoo");
        assert_eq!(quotes.rows[1].cells[1].text, DASH);
        assert_eq!(year_table(&portfolio).rows[0].cells[1].text, "10 %");
    }
}
