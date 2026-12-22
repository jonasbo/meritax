//! Builds small invented portfolios.
#![allow(dead_code)] // Each test file uses its own part.

use chrono::NaiveDate;
use meritax_core::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

pub const ANN: PersonId = 1;
pub const BOB: PersonId = 2;
pub const SOLO: AccountId = 1;
pub const JOINT: AccountId = 2;
pub const FUND: InstrumentId = 1;
pub const OTHER: InstrumentId = 2;

pub fn date(text: &str) -> NaiveDate {
    text.parse().expect("test date")
}

pub struct Book(pub Portfolio);

impl Book {
    /// Ann owns SOLO, Ann and Bob share JOINT. Both funds closed 2025 at 100.
    pub fn new() -> Self {
        let owner = |person_id, share| OwnerShare { person_id, share };
        let account = |id, name: &str, owners| Account {
            id,
            name: name.into(),
            broker: "Test Bank".into(),
            owners,
        };
        let person = |id, name: &str| Person {
            id,
            name: name.into(),
        };
        let mut book = Book(Portfolio {
            persons: vec![person(ANN, "Ann"), person(BOB, "Bob")],
            accounts: vec![
                account(SOLO, "Solo", vec![owner(ANN, dec!(1))]),
                account(
                    JOINT,
                    "Joint",
                    vec![owner(ANN, dec!(0.5)), owner(BOB, dec!(0.5))],
                ),
            ],
            instruments: vec![instrument(FUND), instrument(OTHER)],
            ..Portfolio::default()
        });
        book.tax_year(2026, dec!(10000), dec!(1000), dec!(5000));
        book
    }

    pub fn tax_year(&mut self, year: i32, exemption: Decimal, slice: Decimal, cap: Decimal) {
        self.0.tax_years.retain(|y| y.year != year);
        self.0.tax_years.push(TaxYear {
            year,
            rate: dec!(0.10),
            exemption,
            carry_slice: slice,
            carry_cap: cap,
        });
    }

    pub fn buy(&mut self, day: &str, quantity: Decimal, price: Decimal) -> &mut Trade {
        self.trade(Side::Buy, day, quantity, price)
    }

    pub fn sell(&mut self, day: &str, quantity: Decimal, price: Decimal) -> &mut Trade {
        self.trade(Side::Sell, day, quantity, price)
    }

    /// A EUR trade of FUND on SOLO; change the returned trade for anything else.
    fn trade(&mut self, side: Side, day: &str, quantity: Decimal, price: Decimal) -> &mut Trade {
        let id = self.0.trades.len() as TradeId + 1;
        self.0.trades.push(trade(id, side, day, quantity, price));
        self.0.trades.last_mut().expect("just pushed")
    }

    pub fn opening(&mut self, quantity: Decimal, average: Option<Decimal>) {
        let id = self.0.openings.len() as OpeningId + 1;
        self.0.openings.push(OpeningPosition {
            id,
            account_id: SOLO,
            instrument_id: FUND,
            quantity,
            average_price_eur: average,
        });
    }

    /// Buys and sells on the same day for a gain (or loss) of `amount`.
    pub fn gain(&mut self, year: i32, amount: Decimal) {
        if amount.is_zero() {
            return;
        }
        let (paid, got) = if amount > dec!(0) {
            (dec!(1), dec!(2))
        } else {
            (dec!(2), dec!(1))
        };
        let day = format!("{year}-06-01");
        self.buy(&day, amount.abs(), paid);
        self.sell(&day, amount.abs(), got);
    }

    pub fn report(&self, until_year: i32) -> Report {
        calculate(&self.0, until_year).expect("valid portfolio")
    }
}

pub fn trade(id: TradeId, side: Side, day: &str, quantity: Decimal, price: Decimal) -> Trade {
    Trade {
        id,
        account_id: SOLO,
        instrument_id: FUND,
        order_date: None,
        trade_date: date(day),
        side,
        quantity,
        price,
        currency: Currency::Eur,
        fx_rate: None,
        fees_eur: None,
        net_eur: None,
        tax_withheld_eur: None,
        reference: None,
    }
}

pub fn instrument(id: InstrumentId) -> Instrument {
    Instrument {
        id,
        isin: format!("XX000000000{id}"),
        ticker: None,
        name: format!("Fund {id}"),
        category: "Equity".into(),
        ter_pct: None,
        holds_bonds: false,
        exchange_tax: None,
        close_2025: Some(Close2025 {
            price_eur: dec!(100),
            date: date("2025-12-31"),
            source: "test".into(),
        }),
    }
}

pub fn year_of(report: &Report, person: PersonId, year: i32) -> &PersonYear {
    report
        .years
        .iter()
        .find(|y| y.person_id == person && y.year == year)
        .expect("person year")
}
