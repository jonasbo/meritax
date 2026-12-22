//! The future growth screen: the form's fields in, a projection after tax out.

use chrono::{Datelike, NaiveDate};
use meritax_core::*;
use rust_decimal::Decimal;

use super::charts::{BOX, Growth, Point, Tick, Xy, float, polyline, round_steps, signed_eur};
use super::portfolio::{Holding, Kpi};
use super::*;
use crate::{errors, format};

/// Higher expectations than this are typing errors.
const HIGHEST_RETURN: i64 = 30;
/// How far the other two scenarios are from the expected return, in percentage points.
const STEP: Decimal = Decimal::TWO;

/// The fields as typed. An empty deposit or inflation counts as zero.
#[derive(Debug, Clone, Default)]
pub struct OutlookInput {
    pub monthly: String,
    pub yearly_return: String,
    pub years: String,
    pub inflation: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Assumptions {
    monthly: Decimal,
    /// In percent, like the inflation.
    yearly_return: Decimal,
    years: u32,
    inflation: Decimal,
}

impl OutlookInput {
    fn parse(&self) -> Result<Assumptions, String> {
        let number = |label: &str, text: &str, limit: i64, below: i64| {
            let value = match text.trim() {
                "" => Ok(Decimal::ZERO),
                text => format::parse_decimal(text).map_err(|e| format!("{label}: {e}.")),
            }?;
            if value < Decimal::from(below) || value > Decimal::from(limit) {
                let limit = format::number(limit.into(), 0, 0);
                return Err(format!("{label}: typ een getal van {below} tot {limit}."));
            }
            Ok(value)
        };
        if self.yearly_return.trim().is_empty() {
            return Err("Vul het verwachte rendement per jaar in.".into());
        }
        let years = self
            .years
            .trim()
            .parse()
            .ok()
            .filter(|y| (1..=MAX_PLAN_YEARS).contains(y))
            .ok_or_else(|| {
                format!("Aantal jaren: typ een geheel getal van 1 tot {MAX_PLAN_YEARS}.")
            })?;
        Ok(Assumptions {
            monthly: number("Inleg per maand", &self.monthly, 1_000_000, 0)?,
            yearly_return: number(
                "Verwacht rendement",
                &self.yearly_return,
                HIGHEST_RETURN,
                -HIGHEST_RETURN,
            )?,
            years,
            inflation: number("Inflatie", &self.inflation, HIGHEST_RETURN, 0)?,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outlook {
    pub kpis: Vec<Kpi>,
    pub chart: Growth,
    pub scenarios: Table,
    pub years: Table,
    pub note: String,
}

const SCENARIO_COLUMNS: [Column; 5] = [
    text_column("Rendement per jaar", 150.0),
    number_column("Waarde", 120.0),
    number_column("Belasting bij verkoop", 140.0),
    number_column("Na belasting", 120.0),
    number_column("In euro's van nu", 130.0),
];

const YEAR_COLUMNS: [Column; 6] = [
    text_column("Datum", 110.0),
    number_column("Begin en inleg", 120.0),
    number_column("Waarde", 120.0),
    number_column("Belasting bij verkoop", 140.0),
    number_column("Na belasting", 120.0),
    number_column("In euro's van nu", 130.0),
];

/// Value and tax cost per account. Positions without a tax cost start without a gain.
fn starts(portfolio: &Portfolio, holdings: &[Holding]) -> Vec<AccountStart> {
    let mut starts: Vec<AccountStart> = Vec::new();
    for holding in holdings {
        let Some(value) = holding.value else { continue };
        let cost = holding.cost.tax_cost_eur.unwrap_or(value);
        let account_id = holding.cost.account_id;
        match starts.iter_mut().find(|s| s.account_id == account_id) {
            Some(start) => {
                start.value_eur += value;
                start.cost_eur += cost;
            }
            None => starts.push(AccountStart {
                account_id,
                value_eur: value,
                cost_eur: cost,
            }),
        }
    }
    if starts.is_empty() {
        starts.extend(portfolio.accounts.first().map(|account| AccountStart {
            account_id: account.id,
            value_eur: Decimal::ZERO,
            cost_eur: Decimal::ZERO,
        }));
    }
    starts
}

/// `amount` after `years` in today's money.
fn deflated(amount: Decimal, inflation: Decimal, years: usize) -> Decimal {
    let factor = (1.0 + float(inflation) / 100.0).powi(years as i32);
    Decimal::try_from(float(amount) / factor).unwrap_or_default()
}

fn whole_eur(value: Decimal) -> String {
    format!("€ {}", format::number(value, 0, 0))
}

fn chart(years: &[ProjectedYear]) -> Growth {
    let (Some(first), Some(last)) = (years.first(), years.last()) else {
        return Growth::default();
    };
    let after = |y: &ProjectedYear| float(y.after_tax_eur());
    let paid = |y: &ProjectedYear| float(y.invested_eur);
    let all = years.iter().flat_map(|y| [after(y), paid(y)]);
    let (low, high) = all.fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
    let steps = round_steps(low, high);
    let (bottom, top) = (steps[0], steps[steps.len() - 1]);
    let height = |v: f64| (top - v) / (top - bottom);
    let end = (years.len().max(2) - 1) as f64;
    let place = |f: &dyn Fn(&ProjectedYear) -> f64| -> Vec<Xy> {
        let at = |(n, y): (usize, &ProjectedYear)| (n as f64 / end * BOX, height(f(y)) * BOX);
        years.iter().enumerate().map(at).collect()
    };
    let line = polyline(&place(&after));
    let gain = last.after_tax_eur() - last.invested_eur;
    let every = match years.len() {
        0..=11 => 1,
        12..=26 => 2,
        _ => 5,
    };
    Growth {
        points: years
            .iter()
            .map(|y| {
                let gain = y.after_tax_eur() - y.invested_eur;
                Point {
                    y: height(after(y)) as f32,
                    title: format::date(y.date),
                    value: whole_eur(y.after_tax_eur()),
                    invested: whole_eur(y.invested_eur),
                    gain: whole_eur(gain),
                    tone: Tone::of(gain),
                }
            })
            .collect(),
        area: format!("{line}L {BOX} {BOX} L 0 {BOX} Z"),
        line,
        estimated: String::new(),
        invested: polyline(&place(&paid)),
        y_ticks: steps
            .iter()
            .map(|v| Tick {
                at: height(*v) as f32,
                label: whole_eur(Decimal::try_from(*v).unwrap_or_default()),
            })
            .collect(),
        x_ticks: years
            .iter()
            .enumerate()
            .filter(|(n, _)| *n > 0 && *n + 1 < years.len() && n % every == 0)
            .map(|(n, y)| Tick {
                at: (n as f64 / end) as f32,
                label: y.date.year().to_string(),
            })
            .collect(),
        gain: signed_eur(gain),
        percent: String::new(),
        tone: Tone::of(gain),
        since: format!("van {} tot {}", first.date.year(), last.date.year()),
    }
}

fn amounts(year: &ProjectedYear, inflation: Decimal, n: usize) -> Vec<Cell> {
    let after = year.after_tax_eur();
    vec![
        Cell::new(whole_eur(year.value_eur)),
        Cell::new(whole_eur(year.tax_eur)),
        Cell::new(whole_eur(after)),
        Cell::muted(whole_eur(deflated(after, inflation, n))),
    ]
}

fn row(key: usize, first: Vec<Cell>, amounts: Vec<Cell>) -> Row {
    Row {
        key: (key as i64, 0),
        cells: first.into_iter().chain(amounts).collect(),
        ..Row::default()
    }
}

/// Every year of a short plan, else every fifth, and always the last.
fn year_table(years: &[ProjectedYear], inflation: Decimal) -> Table {
    let every = if years.len() <= 13 { 1 } else { 5 };
    let last = years.len() - 1;
    Table {
        columns: YEAR_COLUMNS.to_vec(),
        rows: years
            .iter()
            .enumerate()
            .filter(|(n, _)| n % every == 0 || *n == last)
            .map(|(n, y)| {
                let first = vec![
                    Cell::new(format::date(y.date)),
                    Cell::new(whole_eur(y.invested_eur)),
                ];
                row(n, first, amounts(y, inflation, n))
            })
            .collect(),
        ..Table::default()
    }
}

/// The message is for under the form.
pub fn outlook(
    portfolio: &Portfolio,
    report: &Report,
    holdings: &[Holding],
    input: &OutlookInput,
    today: NaiveDate,
) -> Result<Outlook, String> {
    let given = input.parse()?;
    let starts = starts(portfolio, holdings);
    let run = |yearly_return: Decimal| {
        let plan = SavingsPlan {
            monthly_eur: given.monthly,
            yearly_return: yearly_return / Decimal::ONE_HUNDRED,
            years: given.years,
        };
        project(portfolio, &report.sales, &starts, &plan, today)
            .map_err(|e| errors::engine(&e, portfolio))
    };
    let years = run(given.yearly_return)?;
    let last = years.last().ok_or("Voeg eerst een rekening toe.")?;
    let n = given.years as usize;
    let end = last.date.year();

    let mut scenarios = Vec::new();
    for (i, (name, shift)) in [
        ("lager", -STEP),
        ("verwacht", Decimal::ZERO),
        ("hoger", STEP),
    ]
    .into_iter()
    .enumerate()
    {
        let rate = given.yearly_return + shift;
        let result = run(rate)?;
        let first = Cell::new(format::percent(rate, 1)).note(name);
        if let Some(last) = result.last() {
            scenarios.push(row(i, vec![first], amounts(last, given.inflation, n)));
        }
    }

    let start = years[0].invested_eur;
    let after = last.after_tax_eur();
    let gain = last.value_eur - last.invested_eur;
    let kpi = |label, value: String, sub: String, tone| Kpi {
        label,
        value,
        sub,
        tone,
    };
    let unpriced = holdings.iter().filter(|h| h.value.is_none()).count();
    let mut note = "Een berekening met elk jaar hetzelfde rendement, geen voorspelling: echte \
                    koersen schommelen. De belasting geldt als je alles op die datum in een keer \
                    verkoopt, met de vrijstellingen per eigenaar en zonder latere indexering. \
                    Kosten en beurstaks zijn niet meegerekend."
        .to_string();
    if unpriced > 0 {
        note = format!("{note} {unpriced} zonder koers niet meegerekend.");
    }
    Ok(Outlook {
        kpis: vec![
            kpi(
                "Na belasting",
                whole_eur(after),
                format!("in {end}, als je dan alles verkoopt"),
                Tone::Normal,
            ),
            kpi(
                "In euro's van nu",
                whole_eur(deflated(after, given.inflation, n)),
                format!(
                    "bij {} inflatie per jaar",
                    format::percent(given.inflation, 1)
                ),
                Tone::Normal,
            ),
            kpi(
                "Begin en inleg",
                whole_eur(last.invested_eur),
                format!(
                    "{} nu en {} inleg",
                    whole_eur(start),
                    whole_eur(last.invested_eur - start)
                ),
                Tone::Normal,
            ),
            kpi(
                "Groei voor belasting",
                whole_eur(gain),
                format!("waarde {}", whole_eur(last.value_eur)),
                Tone::of(gain),
            ),
            kpi(
                "Belasting bij verkoop",
                whole_eur(last.tax_eur),
                "op de winst boven de vrijstelling".into(),
                Tone::Normal,
            ),
        ],
        chart: chart(&years),
        scenarios: Table {
            columns: SCENARIO_COLUMNS.to_vec(),
            rows: scenarios,
            ..Table::default()
        },
        years: year_table(&years, given.inflation),
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures::{self, day};
    use crate::view::portfolio::holdings;

    fn input(monthly: &str, rate: &str, years: &str) -> OutlookInput {
        OutlookInput {
            monthly: monthly.into(),
            yearly_return: rate.into(),
            years: years.into(),
            inflation: "2".into(),
        }
    }

    fn show(input: &OutlookInput) -> Result<Outlook, String> {
        let (portfolio, report) = fixtures::data();
        let quotes = fixtures::quotes();
        let holdings = holdings(&portfolio, &report, &quotes);
        outlook(&portfolio, &report, &holdings, input, day(2026, 12, 22))
    }

    #[test]
    fn projects_the_priced_positions() {
        let shown = show(&input("100", "0", "2")).unwrap();
        // 11 units at 120, and 24 deposits
        assert_eq!(shown.kpis[2].value, "€ 3.720");
        assert_eq!(shown.kpis[2].sub, "€ 1.320 nu en € 2.400 inleg");
        assert_eq!(shown.kpis[0].value, "€ 3.720");
        // 3720 / 1.02²
        assert_eq!(shown.kpis[1].value, "€ 3.576");
        assert_eq!(shown.chart.points.len(), 3);
        assert_eq!(shown.years.rows.len(), 3);
        assert!(shown.note.contains("1 zonder koers"));
    }

    #[test]
    fn scenarios_surround_the_expected_return() {
        let shown = show(&input("", "5,5", "30")).unwrap();
        let rates: Vec<&str> = shown
            .scenarios
            .rows
            .iter()
            .map(|r| r.cells[0].text.as_str())
            .collect();
        assert_eq!(rates, ["3,5 %", "5,5 %", "7,5 %"]);
        assert_eq!(
            shown.scenarios.rows[1].cells[1],
            shown.years.rows[6].cells[2]
        );
        assert_eq!(shown.years.rows.len(), 7);
        assert_eq!(shown.chart.x_ticks[0].label, "2031");
    }

    #[test]
    fn refuses_nonsense() {
        for (bad, word) in [
            (input("-5", "5", "10"), "Inleg"),
            (input("5", "", "10"), "rendement"),
            (input("5", "31", "10"), "rendement"),
            (input("5", "5", "0"), "jaren"),
            (input("5", "5", "61"), "jaren"),
            (input("5", "5", "2,5"), "jaren"),
        ] {
            assert!(show(&bad).unwrap_err().contains(word), "{word}");
        }
        // the largest accepted values do not overflow
        assert!(show(&input("1000000", "30", "60")).is_ok());
        assert!(show(&input("0", "-30", "60")).is_ok());
    }
}
