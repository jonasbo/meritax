//! The charts of the dashboard as plain data. Positions run from 0 to 1, and paths are SVG
//! commands on a square of `BOX` units, which the interface stretches to size.

use std::f64::consts::TAU;
use std::fmt::Write;

use chrono::{Datelike, Months, NaiveDate};
use meritax_core::*;
use meritax_store::Allocation;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use super::portfolio::{Holding, Region};
use super::tax::person_name;
use super::*;
use crate::format;

pub(super) const BOX: f64 = 1000.0;
/// More points than this would not be visible.
const MAX_POINTS: usize = 600;
const MONTHS: [&str; 12] = [
    "jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec",
];

pub const PERIODS: [&str; 6] = ["1M", "3M", "6M", "Dit jaar", "1J", "Alles"];

/// "Dit jaar" in `PERIODS`.
pub const THIS_YEAR: usize = 3;

/// The part of `days` in a period, by its index in `PERIODS`. The first day is the start value.
pub fn in_period(days: &[DayValue], period: usize) -> &[DayValue] {
    let Some(last) = days.last() else {
        return days;
    };
    let months = |n| last.date.checked_sub_months(Months::new(n));
    let start = match period {
        0 => months(1),
        1 => months(3),
        2 => months(6),
        THIS_YEAR => NaiveDate::from_ymd_opt(last.date.year() - 1, 12, 31),
        4 => months(12),
        _ => None,
    };
    let first = start.map_or(0, |start| days.partition_point(|d| d.date < start));
    &days[first..]
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tick {
    pub at: f32,
    pub label: String,
}

/// What the pointer shows for one day.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Point {
    pub y: f32,
    pub title: String,
    pub value: String,
    /// The money put in, or empty when returns are shown.
    pub invested: String,
    pub gain: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Growth {
    pub points: Vec<Point>,
    /// The parts of the line with real prices.
    pub line: String,
    /// The parts with older prices.
    pub estimated: String,
    pub area: String,
    pub invested: String,
    pub y_ticks: Vec<Tick>,
    pub x_ticks: Vec<Tick>,
    pub gain: String,
    pub percent: String,
    pub tone: Tone,
    pub since: String,
}

pub(super) fn float(value: Decimal) -> f64 {
    value.to_f64().unwrap_or_default()
}

fn plus(value: Decimal) -> &'static str {
    if value > Decimal::ZERO { "+" } else { "" }
}

/// `€ +12,50`, in line with how negative amounts are written.
pub fn signed_eur(value: Decimal) -> String {
    format!("€ {}{}", plus(value), format::number(value, 2, 2))
}

/// Without cents, for where there is little room.
pub fn signed_whole_eur(value: Decimal) -> String {
    let value = value.round();
    format!("€ {}{}", plus(value), format::number(value, 0, 0))
}

/// A fraction such as 0.05 as `+5,00 %`.
pub fn signed_percent(fraction: Decimal) -> String {
    let percent = fraction * Decimal::ONE_HUNDRED;
    format!("{}{}", plus(percent), format::percent(percent, 2))
}

/// Round values around `low..=high`, about five of them.
pub(super) fn round_steps(low: f64, high: f64) -> Vec<f64> {
    let span = if high > low {
        high - low
    } else {
        high.abs().max(1.0) * 0.1
    };
    let rough = span / 4.0;
    let power = 10f64.powf(rough.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .map(|m| m * power)
        .find(|s| *s >= rough)
        .unwrap_or(rough);
    let first = (low / step).floor() as i64;
    let last = ((high / step).ceil() as i64).max(first + 1);
    (first..=last).map(|i| i as f64 * step).collect()
}

/// Day or month marks below the chart, by the length of the period.
fn date_ticks(dates: &[NaiveDate]) -> Vec<Tick> {
    let (Some(first), Some(last)) = (dates.first(), dates.last()) else {
        return Vec::new();
    };
    let span = (*last - *first).num_days();
    let months = match span {
        0..=45 => 0,
        46..=400 => 1,
        401..=1200 => 3,
        1201..=2500 => 6,
        _ => 12,
    };
    let bucket = |d: &NaiveDate| match months {
        0 => i64::from(d.num_days_from_ce() - 1) / 7,
        n => i64::from(d.year()) * 12 / n + i64::from(d.month0()) / n,
    };
    let end = (dates.len().max(2) - 1) as f32;
    dates
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| bucket(&pair[0]) != bucket(&pair[1]))
        .map(|(i, pair)| {
            let date = pair[1];
            let month = MONTHS[date.month0() as usize];
            Tick {
                at: (i + 1) as f32 / end,
                label: if months == 0 {
                    format!("{} {month}", date.day())
                } else if date.month() == 1 || months == 12 {
                    date.year().to_string()
                } else {
                    month.to_string()
                },
            }
        })
        // labels near the edges would be cut off
        .filter(|t| (0.02..=0.98).contains(&t.at))
        .collect()
}

pub(super) type Xy = (f64, f64);

pub(super) fn polyline(points: &[Xy]) -> String {
    let mut path = String::new();
    for (i, (x, y)) in points.iter().enumerate() {
        let _ = write!(path, "{} {x:.2} {y:.2} ", if i == 0 { 'M' } else { 'L' });
    }
    path
}

/// The growth chart of one period: the value in EUR, or the time-weighted return.
pub fn growth_chart(days: &[DayValue], returns: bool) -> Growth {
    let result = performance(days);
    let (Some(first), Some(total)) = (days.first(), result.returns.last()) else {
        return Growth::default();
    };

    // Thinned from the end, so that today is always there.
    let stride = days.len().div_ceil(MAX_POINTS);
    let mut shown: Vec<usize> = (0..days.len()).rev().step_by(stride).collect();
    shown.reverse();
    let value = |i: usize| {
        if returns {
            float(result.returns[i]) * 100.0
        } else {
            float(days[i].value_eur)
        }
    };
    let base = |i: usize| {
        if returns {
            0.0
        } else {
            float(days[i].invested_eur)
        }
    };
    let all = shown.iter().flat_map(|i| [value(*i), base(*i)]);
    let (low, high) = all.fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
    let steps = round_steps(low, high);
    let (bottom, top) = (steps[0], steps[steps.len() - 1]);
    let height = |v: f64| (top - v) / (top - bottom);
    let end = (shown.len().max(2) - 1) as f64;
    let place = |f: &dyn Fn(usize) -> f64| -> Vec<Xy> {
        let at = |(n, i): (usize, &usize)| (n as f64 / end * BOX, height(f(*i)) * BOX);
        shown.iter().enumerate().map(at).collect()
    };
    let values = place(&value);

    let mut parts = [String::new(), String::new()];
    let mut previous = None;
    for (pair, ends) in shown.windows(2).zip(values.windows(2)) {
        let guess = days[pair[0] + 1..=pair[1]].iter().any(|d| d.estimated);
        let part = &mut parts[usize::from(guess)];
        if previous != Some(guess) {
            let _ = write!(part, "M {:.2} {:.2} ", ends[0].0, ends[0].1);
        }
        let _ = write!(part, "L {:.2} {:.2} ", ends[1].0, ends[1].1);
        previous = Some(guess);
    }
    let [line, estimated] = parts;
    let area = match (values.first(), values.last()) {
        (Some(a), Some(b)) if values.len() > 1 => {
            format!(
                "{}L {:.2} {BOX} L {:.2} {BOX} Z",
                polyline(&values),
                b.0,
                a.0
            )
        }
        _ => String::new(),
    };

    let points = shown
        .iter()
        .zip(&values)
        .map(|(&i, (_, y))| {
            let day = &days[i];
            let gain = day.value_eur - day.invested_eur;
            let tone = if returns { result.returns[i] } else { gain };
            let guess = if day.estimated { " · geschat" } else { "" };
            Point {
                y: (y / BOX) as f32,
                title: format!("{}{guess}", format::date(day.date)),
                value: if returns {
                    signed_percent(result.returns[i])
                } else {
                    format::eur(day.value_eur)
                },
                invested: if returns {
                    String::new()
                } else {
                    format::eur(day.invested_eur)
                },
                gain: if returns {
                    String::new()
                } else {
                    signed_eur(gain)
                },
                tone: Tone::of(tone),
            }
        })
        .collect();
    let decimals = u32::from(steps[1] - steps[0] < 1.0);
    Growth {
        points,
        line,
        estimated,
        area,
        invested: polyline(&place(&base)),
        y_ticks: steps
            .iter()
            .map(|v| {
                let text = format::number(Decimal::try_from(*v).unwrap_or_default(), 0, decimals);
                Tick {
                    at: height(*v) as f32,
                    label: if returns {
                        format!("{text} %")
                    } else {
                        format!("€ {text}")
                    },
                }
            })
            .collect(),
        x_ticks: date_ticks(&shown.iter().map(|i| days[*i].date).collect::<Vec<_>>()),
        gain: signed_eur(result.gain_eur),
        percent: signed_percent(*total),
        tone: Tone::of(result.gain_eur),
        since: format!("sinds {}", format::date(first.date)),
    }
}

/// One month's result, without money added or taken out.
#[derive(Debug, Clone, PartialEq)]
pub struct Month {
    pub label: String,
    pub title: String,
    pub value: String,
    /// Signed share of the largest result, from -1 to 1.
    pub height: f32,
    pub tone: Tone,
    pub estimated: bool,
}

/// The last twelve months, oldest first.
pub fn months(days: &[DayValue]) -> Vec<Month> {
    let mut results: Vec<(NaiveDate, Decimal, Decimal, bool)> = Vec::new();
    let mut start = 0;
    for (i, day) in days.iter().enumerate() {
        let ends = days
            .get(i + 1)
            .is_none_or(|next| next.date.month() != day.date.month());
        if !ends {
            continue;
        }
        // from the end of the month before
        let month = &days[start..=i];
        if month.len() > 1 {
            let result = performance(month);
            let total = result.returns.last().copied().unwrap_or_default();
            let estimated = month.iter().any(|d| d.estimated);
            results.push((day.date, result.gain_eur, total, estimated));
        }
        start = i;
    }
    let results = &results[results.len().saturating_sub(12)..];
    let largest = results.iter().map(|r| r.1.abs()).max().unwrap_or_default();
    results
        .iter()
        .map(|(date, gain, total, estimated)| {
            let label = MONTHS[date.month0() as usize];
            let guess = if *estimated { " · geschat" } else { "" };
            Month {
                label: label.into(),
                title: format!("{label} {}{guess}", date.year()),
                value: format!("{} ({})", signed_eur(*gain), signed_percent(*total)),
                height: gain
                    .checked_div(largest)
                    .map_or(0.0, |share| float(share) as f32),
                tone: Tone::of(*gain),
                estimated: *estimated,
            }
        })
        .collect()
}

/// One part of the ring, drawn on a square of `BOX` units.
#[derive(Debug, Clone, PartialEq)]
pub struct Slice {
    pub path: String,
    /// Clockwise from the top, as a share of the ring.
    pub from: f32,
    pub to: f32,
}

/// A ring slice per region, in the same order. Empty regions get an empty path.
pub fn ring(regions: &[Region]) -> Vec<Slice> {
    const OUTER: f64 = 490.0;
    const INNER: f64 = 335.0;
    /// Space between two slices.
    const GAP: f64 = 8.0;
    let single = regions.iter().filter(|r| r.pct > Decimal::ZERO).count() == 1;
    let mut from = 0.0;
    regions
        .iter()
        .map(|region| {
            let to = from + float(region.pct) / 100.0;
            let point = |radius: f64, share: f64, shift: f64| {
                // the same distance from the edge at both radii keeps the gap parallel
                let angle = share * TAU + shift / radius;
                (
                    BOX / 2.0 + radius * angle.sin(),
                    BOX / 2.0 - radius * angle.cos(),
                )
            };
            let gap = if single {
                0.0
            } else {
                (GAP / 2.0).min((to - from) * TAU * INNER / 4.0)
            };
            // An arc cannot close on itself, so every slice is drawn as two halves.
            let middle = (from + to) / 2.0;
            let (a, b, c) = (
                point(OUTER, from, gap),
                point(OUTER, middle, 0.0),
                point(OUTER, to, -gap),
            );
            let (d, e, f) = (
                point(INNER, to, -gap),
                point(INNER, middle, 0.0),
                point(INNER, from, gap),
            );
            let path = if to > from {
                let arc = |radius: f64, sweep: u8, (x, y): Xy| {
                    format!("A {radius} {radius} 0 0 {sweep} {x:.2} {y:.2} ")
                };
                format!(
                    "M {:.2} {:.2} {}{}L {:.2} {:.2} {}{}Z",
                    a.0,
                    a.1,
                    arc(OUTER, 1, b),
                    arc(OUTER, 1, c),
                    d.0,
                    d.1,
                    arc(INNER, 0, e),
                    arc(INNER, 0, f),
                )
            } else {
                String::new()
            };
            let slice = Slice {
                path,
                from: from as f32,
                to: to as f32,
            };
            from = to;
            slice
        })
        .collect()
}

/// The countries with the largest weight, over the value that has a country split.
pub fn countries(holdings: &[Holding], allocations: &[Allocation], count: usize) -> Vec<Region> {
    let mut countries: Vec<Region> = Vec::new();
    let mut total = Decimal::ZERO;
    for h in holdings {
        let Some(value) = h.value else { continue };
        let split = allocations
            .iter()
            .filter(|a| a.instrument_id == h.cost.instrument_id);
        let mut known = false;
        for a in split {
            known = true;
            let part = value * a.pct / Decimal::ONE_HUNDRED;
            match countries.iter_mut().find(|c| c.name == a.country) {
                Some(country) => country.value += part,
                None => countries.push(Region {
                    name: a.country.clone(),
                    value: part,
                    pct: Decimal::ZERO,
                }),
            }
        }
        if known {
            total += value;
        }
    }
    countries.retain(|c| c.name != "Overig");
    countries.sort_by_key(|c| std::cmp::Reverse(c.value));
    countries.truncate(count);
    for country in &mut countries {
        country.pct = (country.value * Decimal::ONE_HUNDRED)
            .checked_div(total)
            .unwrap_or_default();
    }
    countries
}

/// How much of one person's exemption is used.
#[derive(Debug, Clone, PartialEq)]
pub struct Allowance {
    pub name: String,
    pub used: f32,
    /// The gain that can still be realised without tax.
    pub room: String,
    pub note: String,
    pub tone: Tone,
}

/// The exemption of `year` per person.
pub fn allowances(portfolio: &Portfolio, report: &Report, year: i32) -> Vec<Allowance> {
    report
        .years
        .iter()
        .filter(|y| y.year == year)
        .map(|y| {
            let limit = y.exemption + y.carry_available;
            let net = y.gains_eur - y.losses_eur;
            let room = (limit - net).max(Decimal::ZERO);
            let used = net.max(Decimal::ZERO).min(limit);
            let mut note = format!("{} gebruikt van {}", format::eur(used), format::eur(limit));
            if y.tax_eur > Decimal::ZERO {
                note = format!("{note} · belasting {}", format::eur(y.tax_eur));
            }
            if y.incomplete {
                note = format!("{note} · onvolledig");
            }
            Allowance {
                name: person_name(portfolio, y.person_id),
                used: used
                    .checked_div(limit)
                    .map_or(1.0, |share| float(share) as f32),
                room: format::eur(room),
                note,
                tone: if room.is_zero() {
                    Tone::Negative
                } else {
                    Tone::Normal
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures::{self, day};
    use crate::view::portfolio::holdings;
    use rust_decimal_macros::dec;

    fn series(first: NaiveDate, values: &[Decimal]) -> Vec<DayValue> {
        first
            .iter_days()
            .zip(values)
            .map(|(date, value)| DayValue {
                date,
                value_eur: *value,
                invested_eur: dec!(100),
                flow_eur: dec!(0),
                estimated: false,
                stale_eur: dec!(0),
            })
            .collect()
    }

    #[test]
    fn whole_euros_are_rounded_and_signed() {
        let amounts = [dec!(1251.80), dec!(-77.60), dec!(-0.30)].map(signed_whole_eur);
        assert_eq!(amounts, ["€ +1.252", "€ -78", "€ 0"]);
    }

    #[test]
    fn periods_start_with_the_day_before() {
        let days = series(day(2025, 11, 1), &[dec!(100); 100]);
        assert_eq!(days.last().map(|d| d.date), Some(day(2026, 2, 8)));
        let first = |period| in_period(&days, period)[0].date;
        assert_eq!(first(0), day(2026, 1, 8));
        assert_eq!(first(3), day(2025, 12, 31));
        assert_eq!(first(4), day(2025, 11, 1));
        assert_eq!(first(5), day(2025, 11, 1));
        assert!(in_period(&[], 0).is_empty());
    }

    #[test]
    fn axis_steps_are_round_and_enclose_the_data() {
        assert_eq!(
            round_steps(1230.0, 1890.0),
            [1200.0, 1400.0, 1600.0, 1800.0, 2000.0]
        );
        assert_eq!(round_steps(0.0, 0.0).first(), Some(&0.0));
        assert!(round_steps(500.0, 500.0).len() > 1);
        assert!(round_steps(-3.0, 4.0).contains(&0.0));
    }

    #[test]
    fn estimated_days_are_drawn_apart() {
        let mut days = series(day(2026, 1, 1), &[dec!(100), dec!(110), dec!(120)]);
        days[2].estimated = true;
        let chart = growth_chart(&days, false);
        assert_eq!(chart.line.matches('L').count(), 1);
        assert_eq!(chart.estimated.matches('L').count(), 1);
        assert!(chart.points[2].title.contains("geschat"));
        assert_eq!(chart.gain, "€ +20,00");
        assert_eq!(chart.percent, "+20,00 %");
        assert_eq!(chart.points[1].gain, "€ +10,00");
        assert_eq!(growth_chart(&days, true).points[1].value, "+10,00 %");
    }

    #[test]
    fn a_long_series_is_thinned_and_keeps_today() {
        let days = series(day(2020, 1, 1), &vec![dec!(100); 2500]);
        let chart = growth_chart(&days, false);
        assert!(chart.points.len() <= MAX_POINTS);
        let last = format::date(days[2499].date);
        assert_eq!(chart.points.last().map(|p| p.title.clone()), Some(last));
        assert!((5..=16).contains(&chart.x_ticks.len()));
        assert_eq!(growth_chart(&[], false), Growth::default());
        // a single day has no line, but does have a point
        assert_eq!(growth_chart(&days[..1], false).points.len(), 1);
    }

    #[test]
    fn months_add_up_to_the_whole() {
        let mut days = series(
            day(2026, 1, 30),
            &[dec!(100), dec!(90), dec!(120), dec!(150)],
        );
        days[3].flow_eur = dec!(10);
        let months = months(&days);
        let values: Vec<&str> = months.iter().map(|m| m.value.as_str()).collect();
        // the 10 added on the last day is not a result
        assert_eq!(values, ["€ -10,00 (-10,00 %)", "€ +50,00 (+53,85 %)"]);
        assert_eq!(months[0].tone, Tone::Negative);
        assert_eq!(months[1].height, 1.0);
        assert_eq!(months[0].title, "jan 2026");
    }

    #[test]
    fn ring_slices_follow_each_other() {
        let region = |pct| Region {
            name: String::new(),
            value: pct,
            pct,
        };
        let slices = ring(&[region(dec!(75)), region(dec!(0)), region(dec!(25))]);
        assert_eq!((slices[0].from, slices[0].to), (0.0, 0.75));
        assert!(slices[1].path.is_empty());
        assert_eq!((slices[2].from, slices[2].to), (0.75, 1.0));
        assert_eq!(slices[2].path.matches('A').count(), 4);
    }

    #[test]
    fn countries_are_weighted_by_value() {
        let (portfolio, report) = fixtures::data();
        let quotes = fixtures::quotes();
        let holdings = holdings(&portfolio, &report, &quotes);
        let top = countries(&holdings, &fixtures::allocations(), 1);
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].name, "Verenigde Staten");
        assert_eq!(top[0].pct, dec!(75));
    }

    #[test]
    fn allowance_counts_carried_exemption_and_losses() {
        let (portfolio, mut report) = fixtures::data();
        let spent = &allowances(&portfolio, &report, 2027)[0];
        assert_eq!(spent.used, 1.0);
        assert_eq!(spent.room, "€ 0,00");
        assert!(spent.note.contains("belasting € 50,00"));
        report.years[0].gains_eur = dec!(1000);
        report.years[0].losses_eur = dec!(3000);
        // 11000 exempt, and the net loss of 2000 can be offset too
        assert_eq!(allowances(&portfolio, &report, 2027)[0].room, "€ 13.000,00");
        assert!(allowances(&portfolio, &report, 2026).is_empty());
    }
}
