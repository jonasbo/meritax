//! Tax per person and year, and the sales behind it.

use meritax_core::*;
use rust_decimal::Decimal;

use super::*;
use crate::format::{self, DASH};

pub const PROVISIONAL: &str = "voorlopig: bedragen voor dit jaar nog niet bekend";
pub const INCOMPLETE: &str = "onvolledig: verkopen van obligatiefondsen niet meegerekend";

pub fn basis_label(basis: CostBasis) -> &'static str {
    match basis {
        CostBasis::Purchase => "aankoopprijs",
        CostBasis::Close2025 => "slotkoers 2025",
        CostBasis::HistoricalAverage => "gemiddelde aankoopprijs",
    }
}

pub fn person_name(portfolio: &Portfolio, id: PersonId) -> String {
    portfolio
        .persons
        .iter()
        .find(|p| p.id == id)
        .map_or_else(|| format!("persoon {id}"), |p| p.name.clone())
}

/// The rate of `year`, or of the latest earlier year.
pub fn rate(portfolio: &Portfolio, year: i32) -> Option<Decimal> {
    portfolio
        .tax_years
        .iter()
        .filter(|t| t.year <= year)
        .max_by_key(|t| t.year)
        .map(|t| t.rate)
}

/// What is left to pay, or what comes back.
pub fn balance_cell(balance: Decimal) -> Cell {
    if balance < Decimal::ZERO {
        Cell::new(format::eur(-balance))
            .tone(Tone::Positive)
            .note("terug te krijgen")
    } else if balance > Decimal::ZERO {
        Cell::new(format::eur(balance))
            .tone(Tone::Negative)
            .note("te betalen")
    } else {
        Cell::new(format::eur(balance))
    }
}

pub const YEAR_COLUMNS: [Column; 9] = [
    text_column("Persoon en jaar", 230.0).stretch(),
    number_column("Meerwaarden", 110.0),
    number_column("Minderwaarden", 110.0),
    number_column("Overgedragen vrijstelling", 160.0),
    number_column("Vrijstelling gebruikt", 115.0),
    number_column("Belastbaar", 105.0),
    number_column("Belasting", 100.0),
    number_column("Ingehouden", 100.0),
    number_column("Saldo", 125.0),
];

fn year_row(portfolio: &Portfolio, y: &PersonYear) -> Row {
    let flags: Vec<&str> = [(y.provisional, PROVISIONAL), (y.incomplete, INCOMPLETE)]
        .into_iter()
        .filter_map(|(set, text)| set.then_some(text))
        .collect();
    let name = format!("{} · {}", person_name(portfolio, y.person_id), y.year);
    let tax = Cell::new(format::eur(y.tax_eur));
    let tax = match rate(portfolio, y.year) {
        Some(rate) => tax.note(format!(
            "tarief {} %",
            format::number(rate * Decimal::ONE_HUNDRED, 0, 2)
        )),
        None => tax,
    };
    Row {
        key: (y.person_id, y.year.into()),
        cells: vec![
            Cell::new(name).note_toned(flags.join("\n"), Tone::Accent),
            Cell::new(format::eur(y.gains_eur)),
            Cell::new(format::eur(y.losses_eur)),
            Cell::new(format::eur(y.carry_used)).note(format!(
                "van {} beschikbaar",
                format::eur(y.carry_available)
            )),
            Cell::new(format::eur(y.exemption_used))
                .note(format!("van {}", format::eur(y.exemption))),
            Cell::new(format::eur(y.taxable_eur)),
            tax,
            Cell::new(format::eur(y.withheld_eur)),
            balance_cell(y.balance_eur),
        ],
        ..Row::default()
    }
}

/// Newest year first, then by person.
pub fn year_table(portfolio: &Portfolio, report: &Report) -> Table {
    let mut years: Vec<&PersonYear> = report.years.iter().collect();
    years.sort_by_key(|y| (std::cmp::Reverse(y.year), y.person_id));
    Table {
        columns: YEAR_COLUMNS.to_vec(),
        rows: years.iter().map(|y| year_row(portfolio, y)).collect(),
        ..Table::default()
    }
}

pub const SALE_COLUMNS: [Column; 7] = [
    text_column("Datum", 120.0),
    text_column("ETF", 260.0).stretch(),
    number_column("Aantal", 80.0),
    number_column("Opbrengst", 120.0),
    number_column("Kostprijs", 120.0),
    number_column("Meerwaarde", 150.0),
    number_column("Ingehouden", 110.0),
];

pub const LOT_COLUMNS: [Column; 6] = [
    text_column("Aangekocht", 120.0),
    number_column("Aantal", 80.0),
    number_column("Opbrengst", 120.0),
    number_column("Kostprijs", 120.0),
    number_column("Meerwaarde", 130.0),
    text_column("Waardering", 200.0),
];

pub fn lot_cells(lot: &LotMatch, taxed: bool, estimated: bool) -> Vec<Cell> {
    let gain = if taxed {
        Cell::new(format::eur(lot.gain_eur)).tone(Tone::of(lot.gain_eur))
    } else {
        Cell::muted(DASH)
    };
    let mark = if estimated { " (geschat)" } else { "" };
    vec![
        Cell::new(
            lot.acquired
                .map_or_else(|| "beginpositie".into(), format::date),
        ),
        Cell::new(format::quantity(lot.quantity)),
        Cell::new(format::eur(lot.proceeds_eur)),
        Cell::new(format::eur(lot.cost_eur)),
        gain,
        Cell::muted(format!("{}{mark}", basis_label(lot.basis))),
    ]
}

fn sale_row(portfolio: &Portfolio, sale: &SaleResult) -> Row {
    let cost: Decimal = sale.matches.iter().map(|m| m.cost_eur).sum();
    let gain = match sale.gain_eur {
        Some(gain) => Cell::new(format::eur(gain)).tone(Tone::of(gain)),
        None => Cell::muted(DASH).note("niet berekend: obligatiefonds"),
    };
    let date = Cell::new(format::date(sale.date));
    let date = if sale.estimated {
        date.note_toned("geschat", Tone::Accent)
    } else {
        date
    };
    Row {
        key: (sale.trade_id, 0),
        cells: vec![
            date,
            Cell::new(instrument_name(portfolio, sale.instrument_id))
                .note(account_name(portfolio, sale.account_id)),
            Cell::new(format::quantity(sale.quantity)),
            Cell::new(format::eur(sale.proceeds_eur)),
            Cell::new(format::eur(cost)),
            gain,
            Cell::new(format::eur(sale.tax_withheld_eur)),
        ],
        details: sale
            .matches
            .iter()
            .map(|lot| lot_cells(lot, sale.gain_eur.is_some(), sale.estimated))
            .collect(),
        ..Row::default()
    }
}

/// Newest sale first.
pub fn sale_table(portfolio: &Portfolio, report: &Report) -> Table {
    Table {
        columns: SALE_COLUMNS.to_vec(),
        rows: report
            .sales
            .iter()
            .rev()
            .map(|s| sale_row(portfolio, s))
            .collect(),
        totals: Vec::new(),
        detail_columns: LOT_COLUMNS.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures;
    use rust_decimal_macros::dec;

    #[test]
    fn a_year_shows_flags_and_a_refund() {
        let (portfolio, report) = fixtures::data();
        let table = year_table(&portfolio, &report);
        let cells = &table.rows[0].cells;
        assert_eq!(cells[0].text, "An · 2027");
        assert!(cells[0].sub.contains(PROVISIONAL) && cells[0].sub.contains(INCOMPLETE));
        assert_eq!(cells[6].sub, "tarief 10 %");
        assert_eq!(cells[8], balance_cell(dec!(-30)));
        assert_eq!(cells[8].sub, "terug te krijgen");
        assert_eq!(table.columns.len(), cells.len());
    }

    #[test]
    fn a_sale_lists_its_lots_with_their_basis() {
        let (portfolio, mut report) = fixtures::data();
        report.sales[0].estimated = true;
        let table = sale_table(&portfolio, &report);
        let row = &table.rows[0];
        assert_eq!(row.cells[0].sub, "geschat");
        assert_eq!(row.cells[4].text, "€ 400,00");
        assert_eq!(row.details[0][0].text, "beginpositie");
        assert_eq!(row.details[0][5].text, "slotkoers 2025 (geschat)");
    }
}
