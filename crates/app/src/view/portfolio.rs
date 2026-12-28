//! Totals, region split and the positions table.

use chrono::{DateTime, NaiveDate, Utc};
use meritax_core::*;
use meritax_store::{Allocation, Quote};
use rust_decimal::Decimal;

use super::charts::{THIS_YEAR, in_period, signed_eur, signed_percent};
use super::transactions::{self, DETAIL_COLUMNS, Entry};
use super::*;
use crate::admin;
use crate::format::{self, DASH};

pub const REGIONS: [&str; 4] = [
    "Noord-Amerika",
    "Europa",
    "Groeimarkten",
    "Overige (ontwikkeld)",
];

/// Beside the regions, for ETFs that hold metal instead of shares.
pub const METALS: [&str; 2] = ["Goud", "Zilver"];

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

    pub fn name(&self) -> String {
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

/// How the value changed over the day of the newest quotes.
#[derive(Debug, Clone, PartialEq)]
pub struct DayResult {
    pub date: NaiveDate,
    pub gain_eur: Decimal,
    /// 0.01 is one percent.
    pub fraction: Decimal,
    pub estimated: bool,
}

/// `days` is the daily series until today, and `priced` the day of the newest quote.
pub fn day_result(days: &[DayValue], priced: Option<NaiveDate>) -> Option<DayResult> {
    // With mostly old prices, a result of one day would be made up.
    let recent = |d: &DayValue| d.stale_eur * Decimal::TEN <= d.value_eur;
    let date = priced?;
    let i = days.iter().position(|d| d.date == date)?;
    let days = &days[i.checked_sub(1)?..=i];
    if !days.iter().all(recent) {
        return None;
    }
    let result = performance(days);
    Some(DayResult {
        date,
        gain_eur: result.gain_eur,
        fraction: result.returns.last().copied().unwrap_or_default(),
        estimated: days.iter().any(|d| d.estimated),
    })
}

/// The tiles above the charts. `days` is the daily series until today, and `priced` the day of
/// the newest quote.
pub fn kpis(
    totals: &Totals,
    positions: usize,
    days: &[DayValue],
    priced: Option<NaiveDate>,
) -> Vec<Kpi> {
    let kpi = |label, value, sub: String, tone| Kpi {
        label,
        value,
        sub,
        tone,
    };
    let or = |note: String, other: String| if note.is_empty() { other } else { note };
    let unpriced = left_out(totals.without_quote, "zonder koers");
    let latent_note = if totals.without_quote + totals.without_tax_cost == 0 {
        format!("op {} fiscale aanschafwaarde", format::eur(totals.tax_cost))
    } else {
        "enkel posities met koers en aanschafwaarde".into()
    };

    let result = |days: &[DayValue]| {
        let result = performance(days);
        let total = result.returns.last().copied().unwrap_or_default();
        (result.gain_eur, total)
    };
    let year = in_period(days, THIS_YEAR);
    let guess = |estimated: bool| {
        if estimated { " · deels geschat" } else { "" }
    };
    vec![
        kpi(
            "Huidige waarde",
            format::eur(totals.value),
            or(
                unpriced.clone(),
                match positions {
                    1 => "1 positie".into(),
                    n => format!("{n} posities"),
                },
            ),
            Tone::Normal,
        ),
        match day_result(days, priced) {
            Some(day) => {
                let sub = format!(
                    "{} op {}{}",
                    signed_percent(day.fraction),
                    format::date(day.date),
                    guess(day.estimated)
                );
                kpi(
                    "Dagresultaat",
                    signed_eur(day.gain_eur),
                    sub,
                    Tone::of(day.gain_eur),
                )
            }
            None => kpi(
                "Dagresultaat",
                DASH.into(),
                "werk de koersen bij".into(),
                Tone::Normal,
            ),
        },
        match days.last() {
            Some(last) => {
                let gain = last.value_eur - last.invested_eur;
                kpi(
                    "Totale winst",
                    signed_eur(gain),
                    format!(
                        "op {} netto inleg, zonder kosten",
                        format::eur(last.invested_eur)
                    ),
                    Tone::of(gain),
                )
            }
            None => kpi("Totale winst", DASH.into(), String::new(), Tone::Normal),
        },
        if year.len() > 1 {
            let (gain, total) = result(year);
            kpi(
                "Rendement dit jaar",
                signed_percent(total),
                format!(
                    "{}{}",
                    signed_eur(gain),
                    guess(year.iter().any(|d| d.estimated))
                ),
                Tone::of(total),
            )
        } else {
            kpi(
                "Rendement dit jaar",
                DASH.into(),
                String::new(),
                Tone::Normal,
            )
        },
        kpi(
            "Latente meerwaarde (fiscaal)",
            signed_eur(totals.latent),
            latent_note,
            Tone::of(totals.latent),
        ),
        kpi(
            "Fondskosten per jaar",
            totals.ter.map_or_else(
                || DASH.into(),
                |t| format::eur(totals.value * t / Decimal::ONE_HUNDRED),
            ),
            totals.ter.map_or_else(String::new, |t| {
                or(unpriced, format!("gewogen TER {}", format::percent(t, 3)))
            }),
            Tone::Normal,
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

/// The fixed regions, then the metals and any other region that the data has.
pub fn region_names(allocations: &[Allocation]) -> Vec<String> {
    let metals = METALS
        .iter()
        .filter(|metal| allocations.iter().any(|a| a.region == **metal));
    let mut names: Vec<String> = REGIONS
        .iter()
        .chain(metals)
        .map(|r| r.to_string())
        .collect();
    for a in allocations {
        if !names.contains(&a.region) {
            names.push(a.region.clone());
        }
    }
    names
}

pub fn region_pct(allocations: &[Allocation], id: InstrumentId, region: &str) -> Decimal {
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
    let mut columns = vec![text_column("Naam", 240.0)];
    // Titles must be static, so unknown regions share one.
    columns.extend(names.iter().map(|name| {
        let title = REGIONS.iter().chain(&METALS).find(|r| *r == name).copied();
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
    text_column("Naam", 200.0).sortable(),
    number_column("Aantal", 65.0).sortable(),
    number_column("Gem. aankoopkoers", 95.0),
    number_column("Aankoopwaarde", 110.0).sortable(),
    number_column("Slotkoers 2025", 85.0),
    number_column("Fiscale aanschafwaarde", 120.0).sortable(),
    number_column("Koers", 165.0),
    number_column("Waarde", 105.0).sortable(),
    number_column("Gewicht", 88.0).sortable(),
    number_column("Meerwaarde fiscaal", 110.0).sortable(),
    number_column("TER", 70.0).sortable(),
];

fn sort_key(h: &Holding, gain: Option<&Gain>, column: usize) -> Option<Key> {
    let number = |v: Option<Decimal>| v.map(Key::Number);
    match column {
        0 => Some(Key::Text(h.name().to_lowercase())),
        1 => Some(Key::Number(h.cost.quantity)),
        3 => number(h.cost.purchase_cost_eur),
        5 => number(h.cost.tax_cost_eur),
        7 | 8 => number(h.value),
        9 => number(gain.map(|g| g.eur)),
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

/// The periods for the gain of a position. All but the first and last are those of the growth
/// chart, in the same order.
pub const GAIN_PERIODS: [&str; 7] = ["Dag", "1M", "3M", "6M", "Dit jaar", "1J", "Totaal"];

/// "Totaal" in `GAIN_PERIODS`: the gain for the tax.
pub const SINCE_PURCHASE: usize = 6;

/// The titles of the gain column per period.
const GAIN_TITLES: [&str; 7] = [
    "Resultaat dag",
    "Resultaat 1M",
    "Resultaat 3M",
    "Resultaat 6M",
    "Resultaat dit jaar",
    "Resultaat 1J",
    "Meerwaarde fiscaal",
];

/// What a position gained.
#[derive(Debug, Clone, PartialEq)]
pub struct Gain {
    pub eur: Decimal,
    /// 0.01 is one percent.
    pub fraction: Option<Decimal>,
    pub estimated: bool,
}

/// Where the gain of a position in the chosen period comes from.
pub struct Gains<'a> {
    /// Index in `GAIN_PERIODS`.
    pub period: usize,
    pub days: &'a PositionDays,
    /// The day of the newest quote.
    pub priced: Option<NaiveDate>,
}

impl Gains<'_> {
    fn of(&self, h: &Holding) -> Option<Gain> {
        if self.period >= SINCE_PURCHASE {
            let eur = h.gain()?;
            return Some(Gain {
                eur,
                fraction: eur.checked_div(h.cost.tax_cost_eur?),
                estimated: false,
            });
        }
        // without a quote, the last trade would stand in for the price
        h.value?;
        let days = self.days.get(&(h.cost.account_id, h.cost.instrument_id))?;
        let Some(period) = self.period.checked_sub(1) else {
            let day = day_result(days, self.priced)?;
            return Some(Gain {
                eur: day.gain_eur,
                fraction: Some(day.fraction),
                estimated: day.estimated,
            });
        };
        let days = in_period(days, period);
        let result = performance(days);
        Some(Gain {
            eur: result.gain_eur,
            fraction: Some(*result.returns.last()?),
            estimated: days.iter().any(|d| d.estimated),
        })
    }

    /// Explains the figures. `days` is the series of the whole portfolio.
    pub fn note(&self, days: &[DayValue]) -> String {
        let date = match self.period.checked_sub(1) {
            _ if self.period >= SINCE_PURCHASE => {
                return "meerwaarde tegenover de fiscale aanschafwaarde".into();
            }
            None => self.priced.map(|d| format!("op {}", format::date(d))),
            Some(period) => in_period(days, period)
                .first()
                .map(|d| format!("sinds {} of sinds de aankoop", format::date(d.date))),
        };
        date.map_or_else(String::new, |date| {
            format!("resultaat {date}, zonder stortingen")
        })
    }
}

fn gain_cell(gain: Option<&Gain>) -> Cell {
    let Some(gain) = gain else {
        return Cell::muted(DASH);
    };
    let percent = gain.fraction.map(signed_percent);
    let guess = gain.estimated.then(|| "geschat".to_string());
    let note: Vec<String> = percent.into_iter().chain(guess).collect();
    Cell::new(signed_eur(gain.eur))
        .tone(Tone::of(gain.eur))
        .note(note.join(" · "))
}

/// The 2025 close per unit of today, so that it compares with the current price.
fn close_cell(portfolio: &Portfolio, h: &Holding) -> Cell {
    let Some(close) = h.instrument.and_then(|i| i.close_2025.as_ref()) else {
        return Cell::new(DASH);
    };
    let splits = portfolio.split_factor(h.cost.instrument_id, close.date, None);
    let cell = Cell::new(format::unit_price("€", splits.price(close.price_eur), 3));
    if splits.is_none() {
        cell
    } else {
        cell.note("na splitsing")
    }
}

fn position_row(
    portfolio: &Portfolio,
    h: &Holding,
    gain: Option<&Gain>,
    total: Decimal,
    entries: &[Entry],
) -> Row {
    let cost = h.cost;
    let detail = h.instrument.map_or_else(String::new, |i| {
        let account = account_name(portfolio, cost.account_id);
        let mut parts = vec![i.isin.as_str(), i.category.as_str(), account.as_str()];
        parts.retain(|part| !part.is_empty());
        parts.join(" · ")
    });
    let average = cost
        .purchase_cost_eur
        .and_then(|p| p.checked_div(cost.quantity));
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
            close_cell(portfolio, h),
            if cost.estimated {
                tax_cost.note("geschat")
            } else {
                tax_cost
            },
            price_cell(h),
            Cell::new(format::eur_or_dash(h.value)),
            Cell::new(weight.map_or_else(|| DASH.into(), |w| format::percent(w, 2))),
            gain_cell(gain),
            Cell::new(
                h.ter()
                    .map_or_else(|| DASH.into(), |t| format::percent(t, 2)),
            ),
        ],
        details: transactions::details(
            &portfolio.splits,
            entries,
            cost.account_id,
            cost.instrument_id,
        ),
        ..Row::default()
    }
}

pub fn position_table(
    portfolio: &Portfolio,
    holdings: &[Holding],
    entries: &[Entry],
    gains: &Gains,
    sort: Sort,
) -> Table {
    let totals = totals(holdings);
    let mut sorted: Vec<(&Holding, Option<Gain>)> =
        holdings.iter().map(|h| (h, gains.of(h))).collect();
    sort_by_key(&mut sorted, sort.ascending, |(h, gain)| {
        sort_key(h, gain.as_ref(), sort.column)
    });
    let mut columns = COLUMNS.to_vec();
    if let Some(title) = GAIN_TITLES.get(gains.period) {
        columns[9].title = title;
    }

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
    let known: Vec<Decimal> = sorted
        .iter()
        .filter_map(|(_, gain)| Some(gain.as_ref()?.eur))
        .collect();
    let gained: Decimal = known.iter().sum();
    footer[9] = if known.is_empty() {
        Cell::muted(DASH)
    } else {
        Cell::new(signed_eur(gained)).tone(Tone::of(gained))
    };
    let missing = sorted.len() - known.len();
    if missing > 0 && !known.is_empty() {
        footer[9] = footer[9]
            .clone()
            .note(format!("{missing} niet meegerekend"));
    }
    footer[10] = Cell::new(
        totals
            .ter
            .map_or_else(|| DASH.into(), |t| format::percent(t, 3)),
    );
    Table {
        columns,
        rows: sorted
            .iter()
            .map(|(h, gain)| position_row(portfolio, h, gain.as_ref(), totals.value, entries))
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
        assert!(kpis(&t, 2, &[], None)[0].sub.contains("zonder koers"));
    }

    #[test]
    fn a_day_result_needs_recent_prices() {
        let day = |d, value| DayValue {
            date: fixtures::day(2026, 1, d),
            value_eur: value,
            invested_eur: dec!(1000),
            flow_eur: dec!(0),
            estimated: false,
            stale_eur: dec!(0),
        };
        let totals = Totals::default();
        let priced = Some(fixtures::day(2026, 1, 2));
        let mut days = [day(1, dec!(1000)), day(2, dec!(1010)), day(3, dec!(1010))];
        let tiles = kpis(&totals, 1, &days, priced);
        assert_eq!(tiles[1].value, "€ +10,00");
        assert!(tiles[1].sub.starts_with("+1,00 %"));
        assert_eq!(tiles[2].value, "€ +10,00");
        days[0].estimated = true;
        days[0].stale_eur = dec!(1000);
        let tiles = kpis(&totals, 1, &days, priced);
        assert_eq!(tiles[1].value, DASH);
        assert!(tiles[3].sub.contains("geschat"));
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
        let gains = Gains {
            period: SINCE_PURCHASE,
            days: &PositionDays::new(),
            priced: None,
        };
        let table = position_table(&portfolio, &holdings, &entries, &gains, by_value);
        // no value sorts last, even ascending
        assert_eq!(table.rows[1].cells[7].text, DASH);
        assert_eq!(table.rows[0].cells[7].text, "€ 1.320,00");
        assert_eq!(table.rows[0].cells[8].text, "100,00 %");
        assert_eq!(table.rows[0].details.len(), 3);
        assert_eq!(table.totals[9].text, "€ +170,00");
        assert_eq!(table.totals[9].tone, Tone::Positive);
    }

    #[test]
    fn the_gain_follows_the_chosen_period() {
        let (portfolio, report) = fixtures::data();
        let quotes = fixtures::quotes();
        let holdings = holdings(&portfolio, &report, &quotes);
        let entries = transactions::entries(&portfolio, &report);
        let today = fixtures::day(2026, 12, 28);
        let close = |m, d, price| (fixtures::day(2026, m, d), price);
        let closes = [
            close(6, 26, dec!(112)),
            close(11, 28, dec!(125)),
            close(12, 23, dec!(118)),
            close(12, 27, dec!(119)),
            close(12, 28, dec!(120)),
        ];
        let prices = Prices::from([(1, closes.into())]);
        let days = position_growth(&portfolio, &prices, today).unwrap();
        let shown = |period| {
            let gains = Gains {
                period,
                days: &days,
                priced: Some(today),
            };
            let sort = Sort {
                column: 9,
                ascending: false,
            };
            position_table(&portfolio, &holdings, &entries, &gains, sort)
        };
        let day = shown(0);
        assert_eq!(day.columns[9].title, "Resultaat dag");
        assert_eq!(day.rows[0].cells[9].text, "€ +11,00");
        assert_eq!(day.rows[0].cells[9].sub, "+0,84 %");
        assert_eq!(day.totals[9].text, "€ +11,00");
        assert_eq!(day.totals[9].sub, "1 niet meegerekend");
        // no quote, so no gain
        assert_eq!(day.rows[1].cells[9].text, DASH);
        let month = shown(1);
        assert_eq!(month.rows[0].cells[9].text, "€ -55,00");
        assert_eq!(month.rows[0].cells[9].tone, Tone::Negative);
        // value 1320 now and 1000 at the start, 550 bought and 440 sold in between
        let year = shown(4);
        assert_eq!(year.rows[0].cells[9].text, "€ +210,00");
        assert!(year.rows[0].cells[9].sub.ends_with("geschat"));
    }
}
