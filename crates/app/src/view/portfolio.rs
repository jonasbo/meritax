//! Totals, region split and the positions table.

use chrono::{DateTime, Utc};
use meritax_core::*;
use meritax_store::{Allocation, Quote};
use rust_decimal::Decimal;

use super::transactions::{self, DETAIL_COLUMNS, Entry};
use super::*;
use crate::admin;
use crate::format::{self, DASH};

const REGIONS: [&str; 4] = [
    "Noord-Amerika",
    "Europa",
    "Groeimarkten",
    "Overige (ontwikkeld)",
];

/// One open position with its market value.
#[derive(Debug, Clone)]
pub struct Holding<'a> {
    pub cost: &'a PositionCost,
    pub instrument: Option<&'a Instrument>,
    pub quote: Option<&'a Quote>,
    pub value: Option<Decimal>,
}

impl Holding<'_> {
    pub fn gain(&self) -> Option<Decimal> {
        Some(self.value? - self.cost.tax_cost_eur?)
    }

    fn ter(&self) -> Option<Decimal> {
        self.instrument?.ter_pct
    }

    fn name(&self) -> String {
        self.instrument.map_or_else(
            || format!("ETF {}", self.cost.instrument_id),
            |i| i.name.clone(),
        )
    }
}

pub fn holdings<'a>(
    portfolio: &'a Portfolio,
    report: &'a Report,
    quotes: &'a [Quote],
) -> Vec<Holding<'a>> {
    report
        .positions
        .iter()
        .map(|cost| {
            let quote = quotes
                .iter()
                .find(|q| q.instrument_id == cost.instrument_id);
            Holding {
                cost,
                instrument: instrument(portfolio, cost.instrument_id),
                quote,
                value: quote.and_then(|q| q.price_eur.checked_mul(cost.quantity)),
            }
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totals {
    pub value: Decimal,
    pub purchase: Decimal,
    pub tax_cost: Decimal,
    /// Value minus tax cost, over the positions that have both.
    pub latent: Decimal,
    /// Weighted by value.
    pub ter: Option<Decimal>,
    pub without_quote: usize,
    pub without_purchase: usize,
    pub without_tax_cost: usize,
}

pub fn totals(holdings: &[Holding]) -> Totals {
    let count = |missing: fn(&Holding) -> bool| holdings.iter().filter(|h| missing(h)).count();
    let (mut weighted, mut weight) = (Decimal::ZERO, Decimal::ZERO);
    for h in holdings {
        if let (Some(value), Some(ter)) = (h.value, h.ter()) {
            weighted += value * ter;
            weight += value;
        }
    }
    Totals {
        value: holdings.iter().filter_map(|h| h.value).sum(),
        purchase: holdings
            .iter()
            .filter_map(|h| h.cost.purchase_cost_eur)
            .sum(),
        tax_cost: holdings.iter().filter_map(|h| h.cost.tax_cost_eur).sum(),
        latent: holdings.iter().filter_map(Holding::gain).sum(),
        ter: weighted.checked_div(weight),
        without_quote: count(|h| h.value.is_none()),
        without_purchase: count(|h| h.cost.purchase_cost_eur.is_none()),
        without_tax_cost: count(|h| h.cost.tax_cost_eur.is_none()),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Kpi {
    pub label: &'static str,
    pub value: String,
    pub sub: String,
    pub tone: Tone,
}

fn left_out(count: usize, reason: &str) -> String {
    match count {
        0 => String::new(),
        1 => format!("1 positie {reason} niet meegerekend"),
        n => format!("{n} posities {reason} niet meegerekend"),
    }
}

pub fn kpis(totals: &Totals) -> Vec<Kpi> {
    let kpi = |label, value, sub| Kpi {
        label,
        value,
        sub,
        tone: Tone::Normal,
    };
    let unpriced = left_out(totals.without_quote, "zonder koers");
    let latent_note = if totals.without_quote + totals.without_tax_cost == 0 {
        String::new()
    } else {
        "enkel posities met koers en aanschafwaarde".into()
    };
    vec![
        kpi(
            "Huidige waarde",
            format::eur(totals.value),
            unpriced.clone(),
        ),
        kpi(
            "Historische aankoopwaarde",
            format::eur(totals.purchase),
            left_out(totals.without_purchase, "zonder aankoopprijs"),
        ),
        kpi(
            "Fiscale aanschafwaarde",
            format::eur(totals.tax_cost),
            left_out(totals.without_tax_cost, "zonder slotkoers"),
        ),
        Kpi {
            tone: Tone::of(totals.latent),
            ..kpi(
                "Latente meerwaarde (fiscaal)",
                format::eur(totals.latent),
                latent_note,
            )
        },
        kpi(
            "Gewogen TER",
            totals
                .ter
                .map_or_else(|| DASH.into(), |t| format::percent(t, 3)),
            unpriced,
        ),
    ]
}

/// The newest quote time, for the subtitle.
pub fn newest_quote(quotes: &[Quote]) -> Option<DateTime<Utc>> {
    quotes.iter().map(|q| q.at).max()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub name: String,
    pub value: Decimal,
    /// Share of the value that has a region split, in percent.
    pub pct: Decimal,
}

/// The fixed regions, plus any other the data has.
fn region_names(allocations: &[Allocation]) -> Vec<String> {
    let mut names: Vec<String> = REGIONS.iter().map(|r| r.to_string()).collect();
    for a in allocations {
        if !names.contains(&a.region) {
            names.push(a.region.clone());
        }
    }
    names
}

fn region_pct(allocations: &[Allocation], id: InstrumentId, region: &str) -> Decimal {
    allocations
        .iter()
        .filter(|a| a.instrument_id == id && a.region == region)
        .map(|a| a.pct)
        .sum()
}

/// Region split weighted by current value, and how many positions it leaves out.
pub fn regions(holdings: &[Holding], allocations: &[Allocation]) -> (Vec<Region>, usize) {
    let known = |h: &&Holding| {
        h.value.is_some()
            && allocations
                .iter()
                .any(|a| a.instrument_id == h.cost.instrument_id)
    };
    let included: Vec<&Holding> = holdings.iter().filter(known).collect();
    let total: Decimal = included.iter().filter_map(|h| h.value).sum();
    let regions = region_names(allocations)
        .into_iter()
        .map(|name| {
            let value: Decimal = included
                .iter()
                .filter_map(|h| {
                    let share = region_pct(allocations, h.cost.instrument_id, &name);
                    Some(h.value? * share / Decimal::ONE_HUNDRED)
                })
                .sum();
            let pct = (value * Decimal::ONE_HUNDRED)
                .checked_div(total)
                .unwrap_or_default();
            Region { name, value, pct }
        })
        .collect();
    (regions, holdings.len() - included.len())
}

fn largest_countries(allocations: &[Allocation], id: InstrumentId) -> String {
    let mut countries: Vec<&Allocation> = allocations
        .iter()
        .filter(|a| a.instrument_id == id && a.country != "Overig")
        .collect();
    countries.sort_by_key(|a| std::cmp::Reverse(a.pct));
    countries
        .iter()
        .take(3)
        .map(|a| format!("{} {}", a.country, format::percent(a.pct, 1)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Region split per held ETF.
pub fn region_table(holdings: &[Holding], allocations: &[Allocation]) -> Table {
    let names = region_names(allocations);
    let mut columns = vec![text_column("Naam", 240.0).stretch()];
    // Titles must be static, so unknown regions share one.
    columns.extend(names.iter().map(|name| {
        let title = REGIONS.iter().find(|r| *r == name).copied();
        number_column(title.unwrap_or("Andere"), 130.0)
    }));
    columns.push(text_column("Grootste landen", 260.0));

    let mut seen = Vec::new();
    let rows = holdings
        .iter()
        .filter(|h| {
            let new = !seen.contains(&h.cost.instrument_id);
            seen.push(h.cost.instrument_id);
            new
        })
        .map(|h| {
            let id = h.cost.instrument_id;
            let isin = h.instrument.map(|i| i.isin.clone()).unwrap_or_default();
            let mut cells = vec![Cell::new(h.name()).note(isin)];
            cells.extend(names.iter().map(|region| {
                let pct = region_pct(allocations, id, region);
                if pct.is_zero() {
                    Cell::muted(DASH)
                } else {
                    Cell::new(format::percent(pct, 1))
                }
            }));
            cells.push(Cell::muted(largest_countries(allocations, id)));
            Row {
                key: (id, 0),
                cells,
                ..Row::default()
            }
        })
        .collect();
    Table {
        columns,
        rows,
        ..Table::default()
    }
}

pub const COLUMNS: [Column; 11] = [
    text_column("Naam", 210.0).sortable().stretch(),
    number_column("Aantal", 75.0).sortable(),
    number_column("Gem. aankoopkoers", 100.0),
    number_column("Aankoopwaarde", 120.0).sortable(),
    number_column("Slotkoers 2025", 95.0),
    number_column("Fiscale aanschafwaarde", 125.0).sortable(),
    number_column("Koers", 150.0),
    number_column("Waarde", 110.0).sortable(),
    number_column("Gewicht", 85.0).sortable(),
    number_column("Meerwaarde fiscaal", 115.0).sortable(),
    number_column("TER", 80.0).sortable(),
];

fn sort_key(h: &Holding, column: usize) -> Option<Key> {
    let number = |v: Option<Decimal>| v.map(Key::Number);
    match column {
        0 => Some(Key::Text(h.name().to_lowercase())),
        1 => Some(Key::Number(h.cost.quantity)),
        3 => number(h.cost.purchase_cost_eur),
        5 => number(h.cost.tax_cost_eur),
        7 | 8 => number(h.value),
        9 => number(h.gain()),
        10 => number(h.ter()),
        _ => None,
    }
}

fn price_cell(h: &Holding) -> Cell {
    let Some(quote) = h.quote else {
        return Cell::muted(DASH).note("geen koers");
    };
    let max = if quote.price_eur < Decimal::from(20) {
        3
    } else {
        2
    };
    let ticker = h.instrument.and_then(|i| i.ticker.as_deref());
    let source = if quote.source == admin::MANUAL {
        "handmatig"
    } else {
        ticker.unwrap_or(&quote.source)
    };
    Cell::new(format::unit_price("€", quote.price_eur, max))
        .note(format!("{source} · {}", format::date_time(quote.at)))
}

fn gain_cell(h: &Holding) -> Cell {
    let Some(gain) = h.gain() else {
        return Cell::muted(DASH);
    };
    let cell = Cell::new(format::eur(gain)).tone(Tone::of(gain));
    match h
        .cost
        .tax_cost_eur
        .and_then(|c| (gain * Decimal::ONE_HUNDRED).checked_div(c))
    {
        Some(pct) => cell.note(format::percent(pct, 2)),
        None => cell,
    }
}

fn position_row(portfolio: &Portfolio, h: &Holding, total: Decimal, entries: &[Entry]) -> Row {
    let cost = h.cost;
    let detail = h.instrument.map_or_else(String::new, |i| {
        format!(
            "{} · {} · {}",
            i.isin,
            i.category,
            account_name(portfolio, cost.account_id)
        )
    });
    let average = cost
        .purchase_cost_eur
        .and_then(|p| p.checked_div(cost.quantity));
    let close = h.instrument.and_then(|i| i.close_2025.as_ref());
    let tax_cost = Cell::new(format::eur_or_dash(cost.tax_cost_eur));
    let weight = h
        .value
        .and_then(|v| (v * Decimal::ONE_HUNDRED).checked_div(total));
    Row {
        key: (cost.account_id, cost.instrument_id),
        cells: vec![
            Cell::new(h.name()).note(detail),
            Cell::new(format::quantity(cost.quantity)),
            Cell::new(average.map_or_else(|| DASH.into(), |p| format::unit_price("€", p, 3))),
            Cell::new(format::eur_or_dash(cost.purchase_cost_eur)),
            Cell::new(
                close.map_or_else(|| DASH.into(), |c| format::unit_price("€", c.price_eur, 3)),
            ),
            if cost.estimated {
                tax_cost.note("geschat")
            } else {
                tax_cost
            },
            price_cell(h),
            Cell::new(format::eur_or_dash(h.value)),
            Cell::new(weight.map_or_else(|| DASH.into(), |w| format::percent(w, 2))),
            gain_cell(h),
            Cell::new(
                h.ter()
                    .map_or_else(|| DASH.into(), |t| format::percent(t, 2)),
            ),
        ],
        details: transactions::details(entries, cost.account_id, cost.instrument_id),
        ..Row::default()
    }
}

pub fn position_table(
    portfolio: &Portfolio,
    holdings: &[Holding],
    entries: &[Entry],
    sort: Sort,
) -> Table {
    let totals = totals(holdings);
    let mut sorted: Vec<&Holding> = holdings.iter().collect();
    sort_by_key(&mut sorted, sort.ascending, |h| sort_key(h, sort.column));

    let mut footer = vec![Cell::default(); COLUMNS.len()];
    footer[0] = Cell::new("Totaal");
    footer[3] = Cell::new(format::eur(totals.purchase));
    footer[5] = Cell::new(format::eur(totals.tax_cost));
    footer[7] = Cell::new(format::eur(totals.value));
    if totals.without_quote > 0 {
        footer[7] = footer[7]
            .clone()
            .note(format!("{} zonder koers", totals.without_quote));
    }
    footer[9] = Cell::new(format::eur(totals.latent)).tone(Tone::of(totals.latent));
    footer[10] = Cell::new(
        totals
            .ter
            .map_or_else(|| DASH.into(), |t| format::percent(t, 3)),
    );
    Table {
        columns: COLUMNS.to_vec(),
        rows: sorted
            .iter()
            .map(|h| position_row(portfolio, h, totals.value, entries))
            .collect(),
        totals: if holdings.is_empty() {
            Vec::new()
        } else {
            footer
        },
        detail_columns: DETAIL_COLUMNS.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures;
    use rust_decimal_macros::dec;

    #[test]
    fn a_position_without_quote_is_left_out_of_value_totals() {
        let (portfolio, report) = fixtures::data();
        let quotes = fixtures::quotes();
        let holdings = holdings(&portfolio, &report, &quotes);
        let t = totals(&holdings);
        assert_eq!(t.value, dec!(1320));
        assert_eq!(t.latent, dec!(170));
        assert_eq!(t.tax_cost, dec!(1350));
        assert_eq!(t.ter, Some(dec!(0.2)));
        assert_eq!(t.without_quote, 1);
        assert!(kpis(&t)[0].sub.contains("zonder koers"));
    }

    #[test]
    fn regions_are_weighted_by_value() {
        let (portfolio, report) = fixtures::data();
        let quotes = fixtures::quotes();
        let holdings = holdings(&portfolio, &report, &quotes);
        let (regions, left_out) = regions(&holdings, &fixtures::allocations());
        assert_eq!(left_out, 1);
        assert_eq!(regions[0].pct, dec!(75));
        assert_eq!(regions[1].value, dec!(330));
        assert_eq!(regions[2].value, dec!(0));
        let table = region_table(&holdings, &fixtures::allocations());
        assert_eq!(table.rows.len(), 2);
        assert!(table.rows[0].cells[5].text.starts_with("Verenigde Staten"));
    }

    #[test]
    fn position_rows_sort_and_show_dashes() {
        let (portfolio, report) = fixtures::data();
        let quotes = fixtures::quotes();
        let holdings = holdings(&portfolio, &report, &quotes);
        let entries = transactions::entries(&portfolio, &report);
        let by_value = Sort {
            column: 7,
            ascending: true,
        };
        let table = position_table(&portfolio, &holdings, &entries, by_value);
        // no value sorts last, even ascending
        assert_eq!(table.rows[1].cells[7].text, DASH);
        assert_eq!(table.rows[0].cells[7].text, "€ 1.320,00");
        assert_eq!(table.rows[0].cells[8].text, "100,00 %");
        assert_eq!(table.rows[0].details.len(), 3);
        assert_eq!(table.totals[9].tone, Tone::Positive);
    }
}
