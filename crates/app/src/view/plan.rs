//! The year-end plan: what to sell and buy back.

use chrono::{Datelike, Local};
use meritax_core::*;
use meritax_store::Quote;
use rust_decimal::Decimal;

use super::portfolio::Kpi;
use super::tax::{INCOMPLETE, person_name};
use super::*;
use crate::format;

/// Prices older than this many days get a warning.
const FRESH_DAYS: i64 = 1;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Planned {
    pub verdict: String,
    pub explanation: String,
    pub warnings: String,
    pub kpis: Vec<Kpi>,
    pub orders: Table,
    pub owners: Table,
    pub skipped: Table,
}

const ORDER_COLUMNS: [Column; 7] = [
    text_column("ETF", 260.0),
    number_column("Aantal", 110.0),
    number_column("Koers", 120.0),
    number_column("Bedrag", 120.0),
    number_column("Meerwaarde", 130.0),
    number_column("Beurstaks", 120.0),
    number_column("Alle kosten", 120.0),
];

const OWNER_COLUMNS: [Column; 4] = [
    text_column("Persoon", 260.0),
    number_column("Nog vrij dit jaar", 160.0),
    number_column("Gebruikt door dit plan", 180.0),
    number_column("Blijft over", 160.0),
];

const SKIPPED_COLUMNS: [Column; 2] = [text_column("ETF", 260.0), text_column("Reden", 460.0)];

fn position_cell(portfolio: &Portfolio, account: AccountId, instrument: InstrumentId) -> Cell {
    Cell::new(instrument_name(portfolio, instrument)).note(account_name(portfolio, account))
}

fn order_row(portfolio: &Portfolio, order: &PlanOrder, quotes: &[Quote]) -> Row {
    let price = Cell::new(format::unit_price("€", order.price_eur, 4));
    let quote = quotes
        .iter()
        .find(|q| q.instrument_id == order.instrument_id);
    let price = match quote {
        Some(q) => price.note(format::date(q.at.with_timezone(&Local).date_naive())),
        None => price,
    };
    let mut tax = Cell::new(format::eur(order.exchange_tax_eur));
    if let Some(instrument) = instrument(portfolio, order.instrument_id) {
        let (kind, guessed) = instrument.exchange_tax_or_guess();
        let rate = format!("2 × {}", exchange_tax_label(kind));
        tax = if guessed {
            tax.note_toned(format!("{rate}, geschat"), Tone::Accent)
        } else {
            tax.note(rate)
        };
    }
    Row {
        key: (order.account_id, order.instrument_id),
        cells: vec![
            position_cell(portfolio, order.account_id, order.instrument_id),
            Cell::new(format::quantity(order.quantity))
                .note(format!("van {}", format::quantity(order.held))),
            price,
            Cell::new(format::eur(order.quantity * order.price_eur)),
            Cell::new(format::eur(order.gain_eur)).tone(Tone::of(order.gain_eur)),
            tax,
            Cell::new(format::eur(order.cost_eur)),
        ],
        ..Row::default()
    }
}

fn owner_row(portfolio: &Portfolio, owner: &PlanOwner) -> Row {
    let flag = if owner.incomplete { INCOMPLETE } else { "" };
    Row {
        key: (owner.person_id, 0),
        cells: vec![
            Cell::new(person_name(portfolio, owner.person_id)).note_toned(flag, Tone::Accent),
            Cell::new(format::eur(owner.room_eur)),
            Cell::new(format::eur(owner.gain_eur)),
            Cell::new(format::eur(owner.room_eur - owner.gain_eur)),
        ],
        ..Row::default()
    }
}

fn reason(reason: SkipReason) -> &'static str {
    match reason {
        SkipReason::NoPrice => "geen koers bekend",
        SkipReason::NoClose2025 => "de slotkoers van 31/12/2025 ontbreekt",
        SkipReason::HoldsBonds => "obligatiefonds: valt onder andere regels",
        SkipReason::NoGain => "verkopen levert geen meerwaarde op",
        SkipReason::TooCostly => "de kosten zijn hoger dan de belasting die je kan besparen",
        SkipReason::NoRoom => "geen vrijstelling meer over",
    }
}

fn skipped_row(portfolio: &Portfolio, skipped: &Skipped) -> Row {
    Row {
        key: (skipped.account_id, skipped.instrument_id),
        cells: vec![
            position_cell(portfolio, skipped.account_id, skipped.instrument_id),
            Cell::muted(reason(skipped.reason)),
        ],
        ..Row::default()
    }
}

fn kpis(plan: &Plan, year: i32) -> Vec<Kpi> {
    let kpi = |label, value: Decimal, sub: &str, tone| Kpi {
        label,
        value: format::eur(value),
        sub: sub.into(),
        tone,
    };
    vec![
        kpi(
            "Belastingvrije meerwaarde",
            plan.gain_eur,
            "wordt later niet meer belast",
            Tone::Normal,
        ),
        kpi(
            "Mogelijke besparing later",
            plan.saving_eur,
            "als je die winst anders belast zou zien",
            Tone::of(plan.saving_eur),
        ),
        kpi(
            "Kosten nu",
            plan.cost_eur,
            "beurstaks, broker en koersverschil",
            Tone::of(-plan.cost_eur),
        ),
        kpi(
            "Gemiste extra vrijstelling",
            plan.lost_carry_eur,
            &format!("belasting die je er vanaf {} mee kon besparen", year + 1),
            Tone::of(-plan.lost_carry_eur),
        ),
        kpi(
            "Hoogstens over",
            plan.net_eur(),
            "besparing min kosten en gemiste vrijstelling",
            Tone::of(plan.net_eur()),
        ),
    ]
}

fn warnings(portfolio: &Portfolio, input: &PlanInput, plan: &Plan, quotes: &[Quote]) -> String {
    let mut notes = Vec::new();
    let planned = |id| plan.orders.iter().any(|o| o.instrument_id == id);
    let oldest = quotes
        .iter()
        .filter(|q| planned(q.instrument_id))
        .map(|q| q.at.with_timezone(&Local).date_naive())
        .min();
    if let Some(oldest) = oldest.filter(|d| (input.date - *d).num_days() > FRESH_DAYS) {
        notes.push(format!(
            "De oudste koers is van {}: werk de koersen bij voor je iets bestelt.",
            format::date(oldest)
        ));
    }
    let guessed = |i: &Instrument| planned(i.id) && i.exchange_tax.is_none();
    if portfolio.instruments.iter().any(guessed) {
        notes.push(
            "De beurstaks is geschat. Kijk het tarief na op je borderel en vul het in bij Beheer."
                .into(),
        );
    }
    if input.broker_fee_eur.is_zero() && !plan.orders.is_empty() {
        notes.push("Er zijn geen kosten van je broker ingevuld.".into());
    }
    notes.join("\n")
}

pub fn planned(portfolio: &Portfolio, input: &PlanInput, plan: &Plan, quotes: &[Quote]) -> Planned {
    let year = input.date.year();
    let (verdict, explanation) = match plan.break_even() {
        Some(chance) => (
            format!(
                "Dit loont enkel als je de kans op belasting later hoger schat dan {}",
                format::percent(chance * Decimal::ONE_HUNDRED, 0)
            ),
            "Dat is de kans dat je deze winst later neemt in een jaar waarin je boven je \
             vrijstelling uitkomt. Verkoop je later gespreid, telkens binnen je vrijstelling, dan \
             betaal je ook zonder dit plan geen belasting en ben je enkel de kosten kwijt."
                .into(),
        ),
        None => (
            format!("Verkopen en terugkopen loont in {year} niet"),
            "Geen enkele verkoop levert meer op dan ze kost, of je vrijstelling is al op.".into(),
        ),
    };
    let table = |columns: &[Column], rows| Table {
        columns: columns.to_vec(),
        rows,
        ..Table::default()
    };
    Planned {
        verdict,
        explanation,
        warnings: warnings(portfolio, input, plan, quotes),
        kpis: kpis(plan, year),
        orders: table(
            &ORDER_COLUMNS,
            plan.orders
                .iter()
                .map(|o| order_row(portfolio, o, quotes))
                .collect(),
        ),
        owners: table(
            &OWNER_COLUMNS,
            plan.owners
                .iter()
                .map(|o| owner_row(portfolio, o))
                .collect(),
        ),
        skipped: table(
            &SKIPPED_COLUMNS,
            plan.skipped
                .iter()
                .map(|s| skipped_row(portfolio, s))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures::{self, day};
    use rust_decimal_macros::dec;

    fn input(price: Decimal) -> PlanInput {
        PlanInput {
            date: day(2026, 12, 22),
            prices_eur: [(1, price)].into(),
            broker_fee_eur: dec!(1),
            spread: dec!(0),
            margin: dec!(0),
        }
    }

    #[test]
    fn shows_orders_costs_and_what_was_left_out() {
        let (portfolio, _) = fixtures::data();
        let input = input(dec!(900));
        let plan = plan_year_end(&portfolio, &input).unwrap();
        let shown = planned(&portfolio, &input, &plan, &[]);
        let cells = &shown.orders.rows[0].cells;
        assert_eq!(
            (cells[1].text.as_str(), cells[1].sub.as_str()),
            ("11", "van 11")
        );
        assert_eq!(cells[5].sub, "2 × 0,12 %, geschat");
        assert_eq!(shown.orders.columns.len(), cells.len());
        assert_eq!(shown.owners.columns.len(), shown.owners.rows[0].cells.len());
        assert!(shown.verdict.contains(" %"));
        assert!(shown.warnings.contains("geschat"));
    }

    #[test]
    fn says_when_it_does_not_pay() {
        let (portfolio, _) = fixtures::data();
        let input = input(dec!(100));
        let plan = plan_year_end(&portfolio, &input).unwrap();
        let shown = planned(&portfolio, &input, &plan, &[]);
        assert!(shown.verdict.contains("niet"));
        assert!(shown.orders.rows.is_empty());
        assert_eq!(
            shown.skipped.rows[0].cells[1].text,
            reason(SkipReason::NoGain)
        );
    }
}
