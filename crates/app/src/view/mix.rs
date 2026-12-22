//! The target mix: what the portfolio is spread over, how far that is from the target, and
//! what to buy with the next deposit.

use meritax_core::*;
use meritax_store::{Allocation, Quote, Target, UNKNOWN_COUNTRY};
use rust_decimal::Decimal;

use super::charts::float;
use super::portfolio::{Holding, METALS, REGIONS, region_names, region_pct};
use super::*;
use crate::format::{self, DASH};

/// How far a stored split may be from 100 %, because sources round their percentages.
const ROUNDING: Decimal = Decimal::ONE;

/// Gives an ETF without a split 100 % gold or silver if its name or category says so.
pub fn add_metals(portfolio: &Portfolio, allocations: &mut Vec<Allocation>) {
    for instrument in &portfolio.instruments {
        if allocations.iter().any(|a| a.instrument_id == instrument.id) {
            continue;
        }
        let text = format!("{} {}", instrument.name, instrument.category);
        if let Some(metal) = metal(&text) {
            allocations.push(Allocation {
                instrument_id: instrument.id,
                country: UNKNOWN_COUNTRY.into(),
                region: metal.into(),
                pct: Decimal::ONE_HUNDRED,
            });
        }
    }
}

/// The one metal that `text` names. Mining companies are shares, not metal.
fn metal(text: &str) -> Option<&'static str> {
    let text = text.to_lowercase();
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
    let any = |names: &[&str]| words.iter().any(|w| names.contains(w));
    let mining = ["mijn", "miner", "mining", "producer", "producent"];
    if words
        .iter()
        .any(|w| mining.iter().any(|m| w.starts_with(m)))
    {
        return None;
    }
    match (any(&["gold", "goud"]), any(&["silver", "zilver"])) {
        (true, false) => Some(METALS[0]),
        (false, true) => Some(METALS[1]),
        _ => None,
    }
}

/// One region or metal.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub name: String,
    pub value: Decimal,
    /// In percent; zero without a target.
    pub target: Decimal,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mix {
    pub groups: Vec<Group>,
    /// Positions without a quote or a split.
    pub left_out: usize,
}

impl Mix {
    pub fn total(&self) -> Decimal {
        self.groups.iter().map(|g| g.value).sum()
    }

    pub fn values(&self) -> Vec<Decimal> {
        self.groups.iter().map(|g| g.value).collect()
    }

    fn fractions(&self) -> Vec<Decimal> {
        let fraction = |g: &Group| g.target / Decimal::ONE_HUNDRED;
        self.groups.iter().map(fraction).collect()
    }

    fn names(&self) -> Vec<String> {
        self.groups.iter().map(|g| g.name.clone()).collect()
    }
}

/// The part of an ETF in each group, adding up to 1. `None` without a split.
fn parts(allocations: &[Allocation], id: InstrumentId, names: &[String]) -> Option<Vec<Decimal>> {
    let split: Vec<Decimal> = names
        .iter()
        .map(|name| region_pct(allocations, id, name))
        .collect();
    let total: Decimal = split.iter().sum();
    split.iter().map(|pct| pct.checked_div(total)).collect()
}

pub fn mix(holdings: &[Holding], allocations: &[Allocation], targets: &[Target]) -> Mix {
    let mut names: Vec<String> = REGIONS
        .iter()
        .chain(&METALS)
        .map(|n| n.to_string())
        .collect();
    let stored = targets.iter().map(|t| t.region.clone());
    for name in region_names(allocations).into_iter().chain(stored) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let mut values = vec![Decimal::ZERO; names.len()];
    let mut left_out = 0;
    for holding in holdings {
        let split = parts(allocations, holding.cost.instrument_id, &names);
        let (Some(value), Some(split)) = (holding.value, split) else {
            left_out += 1;
            continue;
        };
        for (sum, part) in values.iter_mut().zip(split) {
            *sum += value * part;
        }
    }
    let target = |name: &str| targets.iter().find(|t| t.region == name).map(|t| t.pct);
    Mix {
        groups: names
            .into_iter()
            .zip(values)
            .map(|(name, value)| Group {
                target: target(&name).unwrap_or_default(),
                name,
                value,
            })
            .collect(),
        left_out,
    }
}

/// Share of `total` in percent.
fn share(value: Decimal, total: Decimal) -> Decimal {
    (value * Decimal::ONE_HUNDRED)
        .checked_div(total)
        .unwrap_or_default()
}

/// One line of the comparison. Bars run from 0 to 1, where 1 is the largest bar of all.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    pub name: String,
    pub value: String,
    pub now: String,
    pub bar: f32,
    pub target_at: f32,
    pub difference: String,
    pub tone: Tone,
    /// The share after the suggested orders, or empty.
    pub after: String,
}

/// `after` is the value per group once the suggested orders are done.
pub fn lines(mix: &Mix, has_target: bool, after: Option<&[Decimal]>) -> Vec<Line> {
    let total = mix.total();
    let later: Decimal = after.map(|a| a.iter().sum()).unwrap_or_default();
    let largest = mix
        .groups
        .iter()
        .map(|g| share(g.value, total).max(g.target))
        .max()
        .unwrap_or_default();
    let bar = |pct: Decimal| pct.checked_div(largest).map_or(0.0, |b| float(b) as f32);
    mix.groups
        .iter()
        .enumerate()
        .map(|(i, group)| {
            let now = share(group.value, total);
            let difference = (now - group.target).round_dp(1);
            let known = has_target && !total.is_zero();
            Line {
                name: label(&group.name),
                value: format!("€ {}", format::number(group.value, 0, 0)),
                now: format::percent(now, 1),
                bar: bar(now),
                target_at: bar(group.target),
                difference: if known {
                    let plus = if difference > Decimal::ZERO { "+" } else { "" };
                    format!("{plus}{}", format::number(difference, 1, 1))
                } else {
                    DASH.into()
                },
                // neither side is good or bad, so only the size of the gap stands out
                tone: if known && difference.abs() >= Decimal::TWO {
                    Tone::Accent
                } else {
                    Tone::Muted
                },
                after: after
                    .and_then(|a| a.get(i))
                    .map_or_else(String::new, |v| format::percent(share(*v, later), 1)),
            }
        })
        .collect()
}

/// Old files can have countries without a region.
fn label(name: &str) -> String {
    if name.is_empty() {
        "Zonder regio".into()
    } else {
        name.into()
    }
}

/// The text of a target field; nothing for zero.
pub fn field(pct: Decimal) -> String {
    if pct.is_zero() {
        String::new()
    } else {
        format::plain(pct)
    }
}

/// The current mix in tenths of a percent, adding up to exactly 100.
pub fn current_as_target(mix: &Mix) -> Vec<Decimal> {
    let total = mix.total();
    let mut rounded: Vec<Decimal> = mix
        .groups
        .iter()
        .map(|g| share(g.value, total).round_dp(1))
        .collect();
    let rest = Decimal::ONE_HUNDRED - rounded.iter().sum::<Decimal>();
    if !total.is_zero()
        && let Some(largest) = rounded.iter_mut().max()
    {
        *largest += rest;
    }
    rounded
}

fn percentages(fields: &[(String, String)]) -> Result<Vec<Target>, String> {
    fields
        .iter()
        .map(|(name, text)| {
            let pct = match text.trim() {
                "" => Decimal::ZERO,
                text => {
                    format::parse_decimal(text).map_err(|e| format!("{}: {e}.", label(name)))?
                }
            };
            if (Decimal::ZERO..=Decimal::ONE_HUNDRED).contains(&pct) {
                Ok(Target {
                    region: name.clone(),
                    pct,
                })
            } else {
                Err(format!("{}: typ een getal van 0 tot 100.", label(name)))
            }
        })
        .collect()
}

/// The sum of the target fields so far, and whether it is 100 %.
pub fn target_total(fields: &[(String, String)]) -> (String, bool) {
    match percentages(fields) {
        Ok(targets) => {
            let total: Decimal = targets.iter().map(|t| t.pct).sum();
            (
                format!("samen {} %", format::number(total, 0, 2)),
                total == Decimal::ONE_HUNDRED,
            )
        }
        Err(message) => (message, false),
    }
}

/// Fields are a group and what was typed for it.
pub fn targets(fields: &[(String, String)]) -> Result<Vec<Target>, String> {
    let targets = percentages(fields)?;
    let total: Decimal = targets.iter().map(|t| t.pct).sum();
    if total != Decimal::ONE_HUNDRED {
        return Err(format!(
            "De doelen moeten samen 100 % zijn, niet {} %.",
            format::number(total, 0, 2)
        ));
    }
    Ok(targets)
}

/// The groups and percentages of one ETF for its form.
pub fn split_fields(allocations: &[Allocation], id: Option<InstrumentId>) -> Vec<Target> {
    let mut names: Vec<String> = REGIONS
        .iter()
        .chain(&METALS)
        .map(|n| n.to_string())
        .collect();
    let own = allocations.iter().filter(|a| Some(a.instrument_id) == id);
    for a in own {
        if !names.contains(&a.region) {
            names.push(a.region.clone());
        }
    }
    names
        .into_iter()
        .map(|region| Target {
            pct: id.map_or(Decimal::ZERO, |id| region_pct(allocations, id, &region)),
            region,
        })
        .collect()
}

/// The split typed into the ETF form, or `None` if it did not change.
pub fn changed_split(
    fields: &[(String, String)],
    old: &[Target],
) -> Result<Option<Vec<Target>>, String> {
    let split = percentages(fields)?;
    if split == old {
        return Ok(None);
    }
    let total: Decimal = split.iter().map(|t| t.pct).sum();
    if !total.is_zero() && (total - Decimal::ONE_HUNDRED).abs() > ROUNDING {
        return Err(format!(
            "De verdeling moet samen 100 % zijn, niet {} %.",
            format::number(total, 0, 2)
        ));
    }
    Ok(Some(split))
}

/// An ETF that can be bought with a deposit.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub id: InstrumentId,
    pub name: String,
    pub split: String,
    pub used: bool,
}

/// `Europa 25 %, Goud 75 %`, the largest first.
fn split_text(allocations: &[Allocation], id: InstrumentId) -> String {
    let mut split = split_fields(allocations, Some(id));
    split.retain(|t| !t.pct.is_zero());
    split.sort_by_key(|t| std::cmp::Reverse(t.pct));
    split
        .iter()
        .map(|t| format!("{} {}", label(&t.region), format::percent(t.pct, 0)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Every ETF with a quote and a split, held or not.
pub fn choices(
    portfolio: &Portfolio,
    quotes: &[Quote],
    allocations: &[Allocation],
    skipped: &[InstrumentId],
) -> Vec<Choice> {
    portfolio
        .instruments
        .iter()
        .filter(|i| quotes.iter().any(|q| q.instrument_id == i.id))
        .filter(|i| allocations.iter().any(|a| a.instrument_id == i.id))
        .map(|i| Choice {
            id: i.id,
            name: i.name.clone(),
            split: split_text(allocations, i.id),
            used: !skipped.contains(&i.id),
        })
        .collect()
}

pub const ORDER_COLUMNS: [Column; 5] = [
    text_column("ETF", 280.0),
    number_column("Aantal", 80.0),
    number_column("Koers", 110.0),
    number_column("Bedrag", 120.0),
    number_column("Deel van de inleg", 130.0),
];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Advice {
    pub orders: Table,
    pub summary: String,
    /// The value per group afterwards.
    pub after: Vec<Decimal>,
}

/// What to buy with `deposit`. The message is for when nothing can be suggested.
pub fn advice(
    portfolio: &Portfolio,
    mix: &Mix,
    allocations: &[Allocation],
    quotes: &[Quote],
    skipped: &[InstrumentId],
    deposit: Decimal,
    max_orders: usize,
) -> Result<Advice, String> {
    let names = mix.names();
    let price = |id| quotes.iter().find(|q| q.instrument_id == id);
    let candidates: Vec<Candidate> = portfolio
        .instruments
        .iter()
        .filter(|i| !skipped.contains(&i.id))
        .filter_map(|i| {
            Some(Candidate {
                instrument_id: i.id,
                price_eur: price(i.id)?.price_eur,
                ter_pct: i.ter_pct,
                parts: parts(allocations, i.id, &names)?,
            })
        })
        .collect();
    if candidates.is_empty() {
        return Err("Geen ETF om te kopen: er is er minstens een nodig met een koers en een verdeling, die hieronder aangevinkt is.".into());
    }
    let (values, targets) = (mix.values(), mix.fractions());
    let plan = deposit_plan(&values, &targets, &candidates, deposit, max_orders)
        .ok_or("Dit bedrag is te klein voor een stuk van een van de gekozen ETF's.")?;
    let spent = deposit - plan.left_eur;
    let rows = plan
        .orders
        .iter()
        .map(|order| Row {
            key: (order.instrument_id, 0),
            cells: vec![
                Cell::new(instrument_name(portfolio, order.instrument_id))
                    .note(split_text(allocations, order.instrument_id)),
                Cell::new(format::quantity(order.quantity)),
                Cell::new(
                    price(order.instrument_id)
                        .map_or_else(|| DASH.into(), |q| format::unit_price("€", q.price_eur, 3)),
                ),
                Cell::new(format::eur(order.amount_eur)),
                Cell::new(format::percent(share(order.amount_eur, spent), 1)),
            ],
            ..Row::default()
        })
        .collect();
    let mut totals = vec![Cell::default(); ORDER_COLUMNS.len()];
    totals[0] = Cell::new("Totaal");
    totals[3] = Cell::new(format::eur(spent));
    let reach = match deposit_for_target(&values, &targets) {
        None => " Iets in je portefeuille heeft doel 0 %. Dat verdwijnt enkel door te verkopen."
            .to_string(),
        Some(needed) if needed > deposit => format!(
            " Zonder te verkopen kan je het doel pas halen na {} aan aankopen.",
            format::eur(needed)
        ),
        Some(_) => String::new(),
    };
    Ok(Advice {
        orders: Table {
            columns: ORDER_COLUMNS.to_vec(),
            rows,
            totals,
            ..Table::default()
        },
        summary: format!(
            "{} blijft over. Kosten en beurstaks zijn niet meegerekend.{reach}",
            format::eur(plan.left_eur)
        ),
        after: plan.values,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures;
    use crate::view::portfolio::holdings;
    use rust_decimal_macros::dec;

    fn fields(texts: &[(&str, &str)]) -> Vec<(String, String)> {
        texts
            .iter()
            .map(|(name, text)| (name.to_string(), text.to_string()))
            .collect()
    }

    fn target(region: &str, pct: Decimal) -> Target {
        Target {
            region: region.into(),
            pct,
        }
    }

    #[test]
    fn recognises_metal_but_not_mines_or_banks() {
        for (text, expected) in [
            ("Demo Physical Gold ETC", Some("Goud")),
            ("Demo-Gold", Some("Goud")),
            ("Demo Fysiek Zilver", Some("Zilver")),
            ("Demo Silver", Some("Zilver")),
            ("Demo Gold Miners", None),
            ("Demo Silver Mining", None),
            ("Demo Goldman World", None),
            ("Demo Gold & Silver", None),
            ("Demo World", None),
        ] {
            assert_eq!(metal(text), expected, "{text}");
        }
    }

    #[test]
    fn a_stored_split_beats_the_name() {
        let (mut portfolio, _) = fixtures::data();
        portfolio.instruments[1].name = "Demo Gold".into();
        let mut stored = fixtures::allocations();
        add_metals(&portfolio, &mut stored);
        assert_eq!(stored, fixtures::allocations());
        stored.retain(|a| a.instrument_id != 2);
        add_metals(&portfolio, &mut stored);
        assert_eq!(stored.last().unwrap().region, "Goud");
        assert_eq!(stored.last().unwrap().pct, dec!(100));
    }

    #[test]
    fn compares_the_mix_with_the_target() {
        let (portfolio, report) = fixtures::data();
        let quotes = fixtures::quotes();
        let holdings = holdings(&portfolio, &report, &quotes);
        let targets = [target("Noord-Amerika", dec!(60)), target("Goud", dec!(40))];
        let mix = mix(&holdings, &fixtures::allocations(), &targets);
        assert_eq!(mix.total(), dec!(1320));
        assert_eq!(mix.left_out, 1);
        let lines = lines(&mix, true, None);
        assert_eq!(lines.len(), 6);
        assert_eq!((lines[0].now.as_str(), lines[0].bar), ("75,0 %", 1.0));
        assert_eq!(lines[0].difference, "+15,0");
        assert_eq!(lines[4].name, "Goud");
        assert_eq!(lines[4].difference, "-40,0");
        assert_eq!(lines[5].tone, Tone::Muted);
        assert_eq!(current_as_target(&mix)[..2], [dec!(75), dec!(25)]);
    }

    #[test]
    fn targets_add_up_to_a_hundred() {
        let good = fields(&[("Europa", "60,5"), ("Goud", "39,5"), ("Zilver", "")]);
        assert_eq!(targets(&good).unwrap()[1], target("Goud", dec!(39.5)));
        assert_eq!(target_total(&good), ("samen 100 %".into(), true));
        let short = fields(&[("Europa", "60")]);
        assert!(targets(&short).unwrap_err().contains("niet 60 %"));
        assert!(!target_total(&short).1);
        assert!(targets(&fields(&[("Europa", "-5"), ("Goud", "105")])).is_err());
        assert!(
            targets(&fields(&[("Europa", "x")]))
                .unwrap_err()
                .starts_with("Europa")
        );
    }

    #[test]
    fn a_split_is_only_checked_when_it_changes() {
        // a source that rounds badly must not block the form
        let old = [target("Europa", dec!(97))];
        assert_eq!(changed_split(&fields(&[("Europa", "97")]), &old), Ok(None));
        assert!(changed_split(&fields(&[("Europa", "96")]), &old).is_err());
        let new = changed_split(&fields(&[("Europa", "99,8")]), &old).unwrap();
        assert_eq!(new, Some(vec![target("Europa", dec!(99.8))]));
        assert!(
            changed_split(&fields(&[("Europa", "")]), &old)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn suggests_what_is_missing() {
        let (portfolio, report) = fixtures::data();
        let mut quotes = fixtures::quotes();
        quotes.push(Quote {
            instrument_id: 2,
            price_eur: dec!(50),
            ..quotes[0].clone()
        });
        let allocations = fixtures::allocations();
        let holdings = holdings(&portfolio, &report, &quotes);
        let targets = [
            target("Noord-Amerika", dec!(60)),
            target("Europa", dec!(20)),
            target("Groeimarkten", dec!(20)),
        ];
        let mix = mix(&holdings, &allocations, &targets);
        let suggest = |skipped: &[i64], deposit| {
            advice(&portfolio, &mix, &allocations, &quotes, skipped, deposit, 2)
        };
        let shown = suggest(&[], dec!(120)).unwrap();
        assert_eq!(shown.orders.rows.len(), 1);
        assert_eq!(shown.orders.rows[0].cells[0].text, "Demo Other");
        assert_eq!(shown.orders.rows[0].cells[1].text, "2");
        assert!(shown.summary.starts_with("€ 20,00 blijft over"));
        assert!(shown.summary.contains("Zonder te verkopen"));
        assert!(suggest(&[], dec!(10)).unwrap_err().contains("te klein"));
        assert!(suggest(&[1, 2], dec!(120)).is_err());
        let other = suggest(&[2], dec!(120)).unwrap();
        assert_eq!(other.orders.rows[0].cells[0].text, "Demo World");
    }
}
