//! Invented data for the view tests. The report is written out, not calculated.

use chrono::{NaiveDate, Utc};
use meritax_core::*;
use meritax_store::{Allocation, Quote};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

pub fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn instrument(id: i64, name: &str, ter: Decimal) -> Instrument {
    Instrument {
        id,
        isin: format!("XX000000000{id}"),
        ticker: Some(format!("DEMO{id}.AS")),
        name: name.into(),
        category: "Equity".into(),
        ter_pct: Some(ter),
        holds_bonds: false,
        exchange_tax: None,
        close_2025: Some(Close2025 {
            price_eur: dec!(100),
            date: day(2025, 12, 31),
            source: "voorbeeld".into(),
        }),
    }
}

fn trade(id: i64, side: Side, date: NaiveDate, quantity: Decimal) -> Trade {
    Trade {
        id,
        account_id: 1,
        instrument_id: 1,
        order_date: None,
        trade_date: date,
        side,
        quantity,
        price: dec!(110),
        currency: Currency::Eur,
        fx_rate: None,
        fees_eur: Some(dec!(1.30)),
        net_eur: None,
        tax_withheld_eur: None,
        reference: Some("DEMO".into()),
    }
}

/// Two positions: 11 units of ETF 1 (after selling 4) and 2 of ETF 2.
pub fn data() -> (Portfolio, Report) {
    let portfolio = Portfolio {
        persons: vec![Person {
            id: 1,
            name: "An".into(),
        }],
        accounts: vec![Account {
            id: 1,
            name: "Effecten".into(),
            broker: "Demobank".into(),
            owners: vec![OwnerShare {
                person_id: 1,
                share: Decimal::ONE,
            }],
        }],
        instruments: vec![
            instrument(1, "Demo World", dec!(0.2)),
            instrument(2, "Demo Other", dec!(0.5)),
        ],
        trades: vec![
            trade(1, Side::Buy, day(2026, 2, 3), dec!(5)),
            trade(2, Side::Sell, day(2026, 6, 1), dec!(4)),
        ],
        openings: vec![OpeningPosition {
            id: 1,
            account_id: 1,
            instrument_id: 1,
            quantity: dec!(10),
            average_price_eur: Some(dec!(90)),
        }],
        splits: Vec::new(),
        tax_years: vec![TaxYear {
            year: 2026,
            rate: dec!(0.10),
            exemption: dec!(10000),
            carry_slice: dec!(1000),
            carry_cap: dec!(5000),
        }],
    };
    let position = |instrument_id, quantity, tax, purchase| PositionCost {
        account_id: 1,
        instrument_id,
        quantity,
        tax_cost_eur: Some(tax),
        purchase_cost_eur: Some(purchase),
        estimated: false,
    };
    let report = Report {
        positions: vec![
            position(1, dec!(11), dec!(1150), dec!(1090)),
            position(2, dec!(2), dec!(200), dec!(180)),
        ],
        sales: vec![SaleResult {
            trade_id: 2,
            account_id: 1,
            instrument_id: 1,
            date: day(2026, 6, 1),
            quantity: dec!(4),
            proceeds_eur: dec!(440),
            matches: vec![LotMatch {
                acquired: None,
                quantity: dec!(4),
                proceeds_eur: dec!(440),
                cost_eur: dec!(400),
                gain_eur: dec!(40),
                basis: CostBasis::Close2025,
            }],
            gain_eur: Some(dec!(40)),
            tax_withheld_eur: dec!(0),
            estimated: false,
        }],
        years: vec![PersonYear {
            person_id: 1,
            year: 2027,
            gains_eur: dec!(12000),
            losses_eur: dec!(500),
            carry_available: dec!(1000),
            carry_used: dec!(1000),
            exemption: dec!(10000),
            exemption_used: dec!(10000),
            taxable_eur: dec!(500),
            tax_eur: dec!(50),
            withheld_eur: dec!(80),
            balance_eur: dec!(-30),
            provisional: true,
            incomplete: true,
        }],
    };
    (portfolio, report)
}

/// Only ETF 1 has a quote.
pub fn quotes() -> Vec<Quote> {
    vec![Quote {
        instrument_id: 1,
        price_eur: dec!(120),
        at: Utc::now(),
        source: "yahoo".into(),
    }]
}

pub fn allocations() -> Vec<Allocation> {
    let allocation = |instrument_id, country: &str, region: &str, pct| Allocation {
        instrument_id,
        country: country.into(),
        region: region.into(),
        pct,
    };
    vec![
        allocation(1, "Verenigde Staten", "Noord-Amerika", dec!(75)),
        allocation(1, "Frankrijk", "Europa", dec!(25)),
        allocation(2, "China", "Groeimarkten", dec!(100)),
    ]
}
