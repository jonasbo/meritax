use chrono::{Days, TimeDelta, TimeZone};
use meritax_store::{Store, StoreError};
use rust_decimal_macros::dec;

use super::*;
use crate::view::portfolio;
use crate::{errors, format};

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn joint() -> AccountInput {
    AccountInput {
        name: "Samen".into(),
        broker: " Demobank ".into(),
        first: Some(1),
        first_percent: "50".into(),
        second: Some(2),
        second_percent: "50".into(),
    }
}

fn etf() -> EtfInput {
    EtfInput {
        isin: " xx0000000017 ".into(),
        ticker: "DEMO.AS".into(),
        name: "Demo Wereld".into(),
        category: "Aandelen".into(),
        ter: "0,2".into(),
        holds_bonds: false,
        exchange_tax: Some(ExchangeTax::Middle),
        close: "100,50".into(),
        close_date: "31/12/2025".into(),
    }
}

#[test]
fn owners_add_up_to_a_hundred_percent() {
    let account = super::account(&joint(), 0).unwrap();
    assert_eq!(account.broker, "Demobank");
    assert_eq!(account.owners[0].share, dec!(0.5));
    let sole = AccountInput {
        second: None,
        first_percent: "100".into(),
        ..joint()
    };
    assert_eq!(
        super::account(&sole, 0).unwrap().owners[0].share,
        Decimal::ONE
    );
    let thirds = AccountInput {
        first_percent: "33,33".into(),
        second_percent: "66,67".into(),
        ..joint()
    };
    assert!(super::account(&thirds, 0).is_ok());

    let message = |input| super::account(&input, 0).unwrap_err();
    let short = AccountInput {
        second_percent: "40".into(),
        ..joint()
    };
    assert_eq!(
        message(short),
        "De aandelen moeten samen 100 % zijn, niet 90 %."
    );
    let twice = AccountInput {
        second: Some(1),
        ..joint()
    };
    assert!(message(twice).contains("verschillende"));
    let zero = AccountInput {
        first_percent: "0".into(),
        second_percent: "100".into(),
        ..joint()
    };
    assert!(message(zero).contains("groter dan 0"));
    let nobody = AccountInput {
        first: None,
        ..joint()
    };
    assert!(message(nobody).contains("eigenaar"));
    assert_eq!(remainder("30"), Some("70".into()));
    assert_eq!(remainder("100"), None);
}

#[test]
fn an_isin_is_checked_and_capitalised() {
    assert_eq!(isin("xx00000000a7"), Ok("XX00000000A7".into()));
    for bad in [
        "",
        "XX000000001",
        "X10000000017",
        "XX000000001X",
        "XX00000-0017",
        "XXé000000017",
    ] {
        assert!(isin(bad).is_err(), "{bad}");
    }
}

#[test]
fn an_etf_keeps_the_source_of_an_unchanged_closing_price() {
    let new = instrument(&etf(), None).unwrap();
    assert_eq!(new.isin, "XX0000000017");
    assert_eq!(new.ter_pct, Some(dec!(0.2)));
    assert_eq!(new.close_2025.as_ref().unwrap().source, MANUAL);

    let mut old = new;
    old.id = 4;
    old.close_2025.as_mut().unwrap().source = "beurs".into();
    let same = instrument(&etf(), Some(&old)).unwrap();
    assert_eq!(same, old);
    let other = EtfInput {
        close: "101".into(),
        ..etf()
    };
    let changed = instrument(&other, Some(&old)).unwrap();
    assert_eq!(changed.close_2025.unwrap().source, MANUAL);

    let bare = EtfInput {
        ticker: " ".into(),
        ter: String::new(),
        close: String::new(),
        close_date: String::new(),
        ..etf()
    };
    let bare = instrument(&bare, None).unwrap();
    assert_eq!(
        (bare.ticker, bare.ter_pct, bare.close_2025),
        (None, None, None)
    );
    let late = EtfInput {
        close_date: "02/01/2026".into(),
        ..etf()
    };
    assert!(instrument(&late, None).unwrap_err().contains("2025"));
}

#[test]
fn a_manual_price_is_timed_to_beat_older_ones() {
    let today = day(2026, 12, 21);
    let now = Utc.with_ymd_and_hms(2026, 12, 21, 14, 0, 0).unwrap();
    let of = |date: &str| quote(Some(1), "10", date, today, now);
    assert_eq!(of("21/12/2026").unwrap().at, now);
    assert_eq!(
        of("18/12/2026").unwrap().at,
        Utc.with_ymd_and_hms(2026, 12, 18, 23, 59, 59).unwrap()
    );
    assert!(of("22/12/2026").unwrap_err().contains("toekomst"));
    assert!(quote(None, "10", "21/12/2026", today, now).is_err());
    assert!(quote(Some(1), "0", "21/12/2026", today, now).is_err());
}

#[test]
fn tax_years_read_percentages() {
    let input = YearInput {
        year: "2027".into(),
        rate: "10".into(),
        exemption: "10000".into(),
        carry_slice: "1000".into(),
        carry_cap: "5000".into(),
    };
    let year = tax_year(&input).unwrap();
    assert_eq!((year.year, year.rate), (2027, dec!(0.1)));
    for bad in [
        YearInput {
            year: "2025".into(),
            ..input.clone()
        },
        YearInput {
            rate: "101".into(),
            ..input.clone()
        },
        YearInput {
            exemption: "-1".into(),
            ..input.clone()
        },
        YearInput {
            carry_cap: String::new(),
            ..input.clone()
        },
    ] {
        assert!(tax_year(&bad).is_err(), "{bad:?}");
    }
}

/// Empty start, a new ETF, a purchase and a manual price give a portfolio value.
#[test]
fn from_an_empty_database_to_a_value() {
    let mut store = Store::open_in_memory().unwrap();
    store.start_empty("An", "Effecten", "Demobank").unwrap();
    let etf = instrument(&etf(), None).unwrap();
    let id = store.add_instrument(&etf).unwrap();
    let account = store.portfolio().unwrap().accounts[0].id;
    store
        .add_trade(&Trade {
            id: 0,
            account_id: account,
            instrument_id: id,
            order_date: None,
            trade_date: day(2026, 3, 2),
            side: Side::Buy,
            quantity: dec!(4),
            price: dec!(110),
            currency: Currency::Eur,
            fx_rate: None,
            fees_eur: None,
            net_eur: None,
            tax_withheld_eur: None,
            reference: None,
        })
        .unwrap();

    // a price fetched earlier today loses from the one typed now
    let today = day(2026, 12, 21);
    let now = Utc.with_ymd_and_hms(2026, 12, 21, 14, 0, 0).unwrap();
    let fetched = Quote {
        instrument_id: id,
        price_eur: dec!(111),
        at: now - TimeDelta::hours(2),
        source: "yahoo".into(),
    };
    let typed = quote(Some(id), "120", &format::date(today), today, now).unwrap();
    let yesterday = today.checked_sub_days(Days::new(1)).unwrap();
    let past = quote(Some(id), "90", &format::date(yesterday), today, now).unwrap();
    store.save_quotes(&[fetched, typed, past]).unwrap();

    let data = store.portfolio().unwrap();
    let report = calculate(&data, 2026).unwrap();
    let quotes = store.quotes().unwrap();
    let holdings = portfolio::holdings(&data, &report, &quotes);
    assert_eq!(portfolio::totals(&holdings).value, dec!(480));
}

/// Wording the engine uses for mistakes a user can make; this fails when it changes.
#[test]
fn engine_messages_come_out_in_dutch() {
    let mut store = Store::open_in_memory().unwrap();
    store.start_empty("An", "Effecten", "Demobank").unwrap();
    let dutch = |result: Result<(), StoreError>, store: &Store| {
        let message = errors::store(&result.unwrap_err(), &store.portfolio().unwrap());
        assert!(!message.starts_with("Ongeldige gegevens ("), "{message}");
        message
    };
    let mut year = store.portfolio().unwrap().tax_years[0].clone();
    year.rate = dec!(2);
    let message = dutch(store.set_tax_year(&year), &store);
    assert!(message.contains("belastingjaar 2026"), "{message}");

    let mut etf = instrument(&etf(), None).unwrap();
    etf.close_2025.as_mut().unwrap().price_eur = Decimal::ZERO;
    let message = dutch(store.add_instrument(&etf).map(drop), &store);
    assert!(message.starts_with("Slotkoers 0"), "{message}");

    let etf_id = store
        .add_instrument(&instrument(&self::etf(), None).unwrap())
        .unwrap();
    let data = store.portfolio().unwrap();
    let sale = Trade {
        id: 0,
        account_id: data.accounts[0].id,
        instrument_id: etf_id,
        order_date: None,
        trade_date: day(2025, 6, 1),
        side: Side::Sell,
        quantity: Decimal::ONE,
        price: Decimal::ONE,
        currency: Currency::Eur,
        fx_rate: None,
        fees_eur: None,
        net_eur: None,
        tax_withheld_eur: None,
        reference: None,
    };
    let early = what_if(&data, sale.clone()).unwrap_err();
    assert!(errors::engine(&early, &data).contains("2026 of later"));
    let huge = Trade {
        side: Side::Buy,
        quantity: dec!(2000000000000),
        ..sale
    };
    let message = dutch(store.add_trade(&huge).map(drop), &store);
    assert!(message.starts_with("Aantal"), "{message}");
}

#[test]
fn a_split_needs_a_past_date_and_two_different_amounts() {
    let today = NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();
    let read = |day: &str, new: &str, old: &str| split(Some(1), day, new, old, today);
    let good = read("01/06/2026", "4", "1").unwrap();
    assert_eq!((good.new_units, good.old_units), (dec!(4), dec!(1)));
    assert!(split(None, "01/06/2026", "4", "1", today).is_err());
    assert!(
        read("02/07/2026", "4", "1")
            .unwrap_err()
            .contains("toekomst")
    );
    assert!(read("01/06/2026", "2", "2").is_err());
    assert!(read("01/06/2026", "0", "1").is_err());
}
