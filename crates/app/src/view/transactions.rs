//! The transaction list, also used for the rows under a position.

use chrono::{Datelike, NaiveDate};
use meritax_core::*;
use rust_decimal::Decimal;

use super::splits::ratio;
use super::*;
use crate::format::{self, DASH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Buy,
    Sell,
    /// Units held before 2026 without purchase dates.
    Opening,
}

/// The date shown for opening positions.
pub fn opening_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2025, 12, 31).unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// `None` for an opening position.
    pub trade_id: Option<TradeId>,
    pub account_id: AccountId,
    pub instrument_id: InstrumentId,
    pub kind: Kind,
    pub date: NaiveDate,
    pub order_date: Option<NaiveDate>,
    pub name: String,
    pub isin: String,
    pub account: String,
    pub quantity: Decimal,
    pub price: Option<Decimal>,
    pub currency: Currency,
    /// Of a trade in dollars, if known.
    pub rate: Option<Decimal>,
    pub gross: Option<Decimal>,
    pub fees: Option<Decimal>,
    pub net: Option<Decimal>,
    /// Cost per unit in EUR, for units acquired.
    pub cost_price: Option<Decimal>,
    pub cost: Option<Decimal>,
    pub estimated: bool,
    /// Realised gain of a sale.
    pub gain: Option<Decimal>,
    pub reference: Option<String>,
}

pub fn symbol(currency: Currency) -> &'static str {
    match currency {
        Currency::Eur => "€",
        Currency::Usd => "$",
    }
}

/// EUR cost per unit of a purchase, and whether it is an estimate.
fn unit_cost(portfolio: &Portfolio, trade: &Trade) -> Option<(Decimal, bool)> {
    if trade.trade_date.year() < 2026 {
        let close = instrument(portfolio, trade.instrument_id)?
            .close_2025
            .as_ref()?;
        let splits =
            portfolio.split_factor(trade.instrument_id, trade.trade_date, Some(close.date));
        if splits.is_none() {
            return Some((close.price_eur, false));
        }
        // the units of the trade had become others when the year closed
        let value = splits.units(trade.quantity)?.checked_mul(close.price_eur)?;
        return value.checked_div(trade.quantity).map(|p| (p, false));
    }
    match (trade.currency, trade.fx_rate) {
        (Currency::Eur, _) => Some((trade.price, false)),
        (_, Some(rate)) => trade.price.checked_div(rate).map(|p| (p, false)),
        // Like the engine: a buyer's net amount includes the fees.
        (_, None) => (trade.net_eur? - trade.fees_eur.unwrap_or_default())
            .checked_div(trade.quantity)
            .map(|p| (p, true)),
    }
}

fn base_entry(portfolio: &Portfolio, account_id: AccountId, instrument_id: InstrumentId) -> Entry {
    let found = instrument(portfolio, instrument_id);
    Entry {
        trade_id: None,
        account_id,
        instrument_id,
        kind: Kind::Opening,
        date: opening_date(),
        order_date: None,
        name: instrument_name(portfolio, instrument_id),
        isin: found.map(|i| i.isin.clone()).unwrap_or_default(),
        account: account_name(portfolio, account_id),
        quantity: Decimal::ZERO,
        price: None,
        currency: Currency::Eur,
        rate: None,
        gross: None,
        fees: None,
        net: None,
        cost_price: None,
        cost: None,
        estimated: false,
        gain: None,
        reference: None,
    }
}

fn trade_entry(portfolio: &Portfolio, report: &Report, trade: &Trade) -> Entry {
    let buy = trade.side == Side::Buy;
    let cost = buy.then(|| unit_cost(portfolio, trade)).flatten();
    let sale = report.sales.iter().find(|s| s.trade_id == trade.id);
    Entry {
        trade_id: Some(trade.id),
        kind: if buy { Kind::Buy } else { Kind::Sell },
        date: trade.trade_date,
        order_date: trade.order_date,
        quantity: trade.quantity,
        price: Some(trade.price),
        currency: trade.currency,
        rate: trade.fx_rate.filter(|_| trade.currency != Currency::Eur),
        gross: trade.quantity.checked_mul(trade.price),
        fees: trade.fees_eur,
        net: trade.net_eur,
        cost_price: cost.map(|c| c.0),
        cost: cost.and_then(|c| trade.quantity.checked_mul(c.0)),
        estimated: cost.is_some_and(|c| c.1) || sale.is_some_and(|s| s.estimated),
        gain: sale.and_then(|s| s.gain_eur),
        reference: trade.reference.clone(),
        ..base_entry(portfolio, trade.account_id, trade.instrument_id)
    }
}

fn opening_entry(portfolio: &Portfolio, opening: &OpeningPosition) -> Entry {
    let close = instrument(portfolio, opening.instrument_id).and_then(|i| i.close_2025.as_ref());
    Entry {
        quantity: opening.quantity,
        price: opening.average_price_eur,
        gross: opening
            .average_price_eur
            .and_then(|p| opening.quantity.checked_mul(p)),
        cost_price: close.map(|c| c.price_eur),
        cost: close.and_then(|c| opening.quantity.checked_mul(c.price_eur)),
        ..base_entry(portfolio, opening.account_id, opening.instrument_id)
    }
}

/// All openings and trades, oldest first.
pub fn entries(portfolio: &Portfolio, report: &Report) -> Vec<Entry> {
    let openings = portfolio
        .openings
        .iter()
        .map(|o| opening_entry(portfolio, o));
    let trades = portfolio
        .trades
        .iter()
        .map(|t| trade_entry(portfolio, report, t));
    let mut all: Vec<Entry> = openings.chain(trades).collect();
    all.sort_by_key(|e| (e.date, e.kind != Kind::Opening, e.trade_id));
    all
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub search: String,
    pub year: Option<i32>,
    pub kind: Option<Kind>,
    pub openings: bool,
}

impl Filter {
    fn matches(&self, entry: &Entry) -> bool {
        let query = self.search.trim().to_lowercase();
        (self.openings || entry.kind != Kind::Opening)
            && self.kind.is_none_or(|k| entry.kind == k)
            && self.year.is_none_or(|y| entry.date.year() == y)
            && (entry.name.to_lowercase().contains(&query)
                || entry.isin.to_lowercase().contains(&query))
    }
}

/// Years that have entries, newest first.
pub fn years(entries: &[Entry]) -> Vec<i32> {
    let mut years: Vec<i32> = entries.iter().map(|e| e.date.year()).collect();
    years.sort_unstable_by(|a, b| b.cmp(a));
    years.dedup();
    years
}

fn kind_cell(kind: Kind) -> Cell {
    match kind {
        Kind::Buy => Cell::chip("aankoop", Tone::Positive),
        Kind::Sell => Cell::chip("verkoop", Tone::Negative),
        Kind::Opening => Cell::chip("beginpositie", Tone::Accent),
    }
}

fn price_cell(entry: &Entry) -> Cell {
    let text = entry.price.map_or_else(
        || DASH.into(),
        |p| format::unit_price(symbol(entry.currency), p, 4),
    );
    if entry.kind == Kind::Opening {
        return Cell::new(text).note("gemiddeld");
    }
    match entry.rate {
        Some(rate) => Cell::new(text).note(format!("koers {}", format::number(rate, 2, 4))),
        None => Cell::new(text),
    }
}

fn cost_price_cell(entry: &Entry) -> Cell {
    Cell::new(
        entry
            .cost_price
            .map_or_else(|| DASH.into(), |p| format::unit_price("€", p, 4)),
    )
}

/// The cost of acquired units, or for a sale its gain.
fn cost_cell(entry: &Entry) -> Cell {
    let cell = Cell::new(format::eur_or_dash(entry.cost));
    match entry.gain {
        Some(gain) => cell.note_toned(format!("meerwaarde {}", format::eur(gain)), Tone::of(gain)),
        None if entry.estimated => cell.note("geschat"),
        None => cell,
    }
}

fn gross_cell(entry: &Entry) -> Cell {
    Cell::new(entry.gross.map_or_else(
        || DASH.into(),
        |g| format!("{} {}", symbol(entry.currency), format::number(g, 2, 2)),
    ))
}

fn reference_cell(entry: &Entry) -> Cell {
    Cell::muted(entry.reference.clone().unwrap_or_else(|| DASH.into()))
}

pub const COLUMNS: [Column; 12] = [
    text_column("Uitvoering", 100.0).sortable(),
    text_column("Order", 100.0),
    text_column("Type", 100.0),
    text_column("Naam", 160.0).sortable(),
    number_column("Aantal", 65.0).sortable(),
    number_column("Prijs", 90.0),
    number_column("Bruto", 95.0),
    number_column("Kosten", 70.0),
    number_column("Netto EUR", 100.0).sortable(),
    number_column("Fiscale koers", 90.0),
    number_column("Fiscale waarde", 140.0).sortable(),
    text_column("Referentie", 110.0),
];

fn sort_key(entry: &Entry, column: usize) -> Option<Key> {
    match column {
        0 => Some(Key::Number(Decimal::from(entry.date.num_days_from_ce()))),
        3 => Some(Key::Text(entry.name.to_lowercase())),
        4 => Some(Key::Number(entry.quantity)),
        8 => entry.net.map(Key::Number),
        10 => entry.cost.map(Key::Number),
        _ => None,
    }
}

fn row(entry: &Entry) -> Row {
    let order = entry.order_date.map_or_else(|| DASH.into(), format::date);
    Row {
        key: (entry.trade_id.unwrap_or_default(), 0),
        cells: vec![
            Cell::new(format::date(entry.date)),
            Cell::muted(order),
            kind_cell(entry.kind),
            Cell::new(&entry.name).note(format!("{} · {}", entry.isin, entry.account)),
            Cell::new(format::quantity(entry.quantity)),
            price_cell(entry),
            gross_cell(entry),
            Cell::new(format::eur_or_dash(entry.fees)),
            Cell::new(format::eur_or_dash(entry.net)),
            cost_price_cell(entry),
            cost_cell(entry),
            reference_cell(entry),
        ],
        editable: entry.trade_id.is_some(),
        ..Row::default()
    }
}

/// The rows that pass the filter, with their totals.
pub fn table(entries: &[Entry], filter: &Filter, sort: Sort) -> Table {
    let mut shown: Vec<&Entry> = entries.iter().filter(|e| filter.matches(e)).collect();
    sort_by_key(&mut shown, sort.ascending, |e| sort_key(e, sort.column));
    let sum = |value: fn(&Entry) -> Option<Decimal>| -> Decimal {
        shown.iter().filter_map(|e| value(e)).sum()
    };
    let mut totals = vec![Cell::default(); COLUMNS.len()];
    totals[3] = Cell::new("Totaal (gefilterd)");
    totals[7] = Cell::new(format::eur(sum(|e| e.fees)));
    totals[8] = Cell::new(format::eur(sum(|e| e.net)));
    totals[10] = Cell::new(format::eur(sum(|e| e.cost)));
    Table {
        columns: COLUMNS.to_vec(),
        rows: shown.iter().map(|e| row(e)).collect(),
        totals,
        detail_columns: Vec::new(),
    }
}

pub const DETAIL_COLUMNS: [Column; 8] = [
    text_column("Uitvoering", 100.0),
    text_column("Type", 110.0),
    number_column("Aantal", 80.0),
    number_column("Prijs", 110.0),
    number_column("Netto", 110.0),
    number_column("Fiscale koers", 110.0),
    number_column("Fiscale waarde", 150.0),
    text_column("Referentie", 120.0),
];

fn split_cells(split: &Split) -> Vec<Cell> {
    let mut cells = vec![Cell::muted(DASH); DETAIL_COLUMNS.len()];
    cells[0] = Cell::new(format::date(split.date));
    cells[1] = Cell::chip("splitsing", Tone::Accent);
    cells[2] = Cell::new(ratio(split));
    cells
}

/// The transactions of one position, and the splits between them.
pub fn details(
    splits: &[Split],
    entries: &[Entry],
    account_id: AccountId,
    instrument_id: InstrumentId,
) -> Vec<Vec<Cell>> {
    let own: Vec<&Entry> = entries
        .iter()
        .filter(|e| e.account_id == account_id && e.instrument_id == instrument_id)
        .collect();
    let first = own.first().map(|e| e.date);
    let mut splits: Vec<&Split> = splits
        .iter()
        .filter(|s| s.instrument_id == instrument_id && first.is_some_and(|f| f < s.date))
        .collect();
    splits.sort_by_key(|s| s.date);
    let mut splits = splits.into_iter().peekable();
    let mut rows = Vec::new();
    for e in own {
        while let Some(split) = splits.next_if(|s| s.date <= e.date) {
            rows.push(split_cells(split));
        }
        rows.push({
            vec![
                Cell::new(format::date(e.date)),
                kind_cell(e.kind),
                Cell::new(format::quantity(e.quantity)),
                price_cell(e),
                Cell::new(format::eur_or_dash(e.net)),
                cost_price_cell(e),
                cost_cell(e),
                reference_cell(e),
            ]
        });
    }
    rows.extend(splits.map(split_cells));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures;
    use rust_decimal_macros::dec;

    fn all() -> Vec<Entry> {
        let (portfolio, report) = fixtures::data();
        entries(&portfolio, &report)
    }

    #[test]
    fn openings_come_first_and_use_the_2025_close() {
        let first = &all()[0];
        assert_eq!(first.kind, Kind::Opening);
        assert_eq!(first.cost, Some(dec!(1000)));
        assert_eq!(first.gross, Some(dec!(900)));
    }

    #[test]
    fn a_sale_shows_its_gain_and_no_cost() {
        let sale = all().into_iter().find(|e| e.kind == Kind::Sell).unwrap();
        assert_eq!(sale.gain, Some(dec!(40)));
        assert_eq!(sale.cost, None);
    }

    #[test]
    fn usd_cost_uses_the_rate_or_estimates_from_net() {
        let (portfolio, _) = fixtures::data();
        let unit_cost = |trade: &Trade| unit_cost(&portfolio, trade);
        let mut trade = portfolio.trades[0].clone();
        trade.currency = Currency::Usd;
        trade.fx_rate = Some(dec!(1.25));
        assert_eq!(unit_cost(&trade), Some((dec!(88), false)));
        trade.fx_rate = None;
        trade.net_eur = Some(dec!(400));
        trade.fees_eur = Some(dec!(5));
        assert_eq!(unit_cost(&trade), Some((dec!(79), true)));
    }

    #[test]
    fn filters_and_totals_the_shown_rows() {
        let filter = Filter {
            search: "small".into(),
            openings: true,
            ..Filter::default()
        };
        let sort = Sort {
            column: 0,
            ascending: false,
        };
        assert!(table(&all(), &filter, sort).rows.is_empty());

        let filter = Filter {
            year: Some(2026),
            ..Filter::default()
        };
        let shown = table(&all(), &filter, sort);
        assert_eq!(shown.rows.len(), 2);
        assert_eq!(shown.rows[0].cells[2].text, "verkoop");
        assert_eq!(shown.totals[7].text, "€ 2,60");
        assert!(shown.rows.iter().all(|r| r.editable));
    }

    #[test]
    fn openings_are_not_editable_and_can_be_hidden() {
        let entries = all();
        let sort = Sort {
            column: 0,
            ascending: true,
        };
        let mut filter = Filter {
            openings: true,
            ..Filter::default()
        };
        let with = table(&entries, &filter, sort);
        assert!(!with.rows[0].editable);
        filter.openings = false;
        assert_eq!(
            table(&entries, &filter, sort).rows.len() + 1,
            with.rows.len()
        );
    }

    #[test]
    fn splits_show_between_the_transactions_of_a_position() {
        let (mut portfolio, report) = fixtures::data();
        for date in [fixtures::day(2025, 3, 1), fixtures::day(2026, 5, 4)] {
            portfolio.splits.push(Split {
                instrument_id: 1,
                date,
                new_units: dec!(4),
                old_units: dec!(1),
            });
        }
        let entries = entries(&portfolio, &report);
        let rows = details(&portfolio.splits, &entries, 1, 1);
        let kinds: Vec<_> = rows.iter().map(|r| r[1].text.as_str()).collect();
        assert_eq!(kinds, ["beginpositie", "aankoop", "splitsing", "verkoop"]);
        assert_eq!(rows[2][2].text, "4 voor 1");
    }

    #[test]
    fn an_old_purchase_is_worth_its_units_at_the_end_of_2025() {
        let (mut portfolio, _) = fixtures::data();
        portfolio.trades[0].trade_date = fixtures::day(2025, 1, 6);
        portfolio.splits.push(Split {
            instrument_id: 1,
            date: fixtures::day(2025, 3, 1),
            new_units: dec!(4),
            old_units: dec!(1),
        });
        let cost = unit_cost(&portfolio, &portfolio.trades[0]);
        assert_eq!(cost, Some((dec!(400), false)));
    }
}
