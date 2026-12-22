use chrono::{NaiveDate, TimeDelta, TimeZone, Utc};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use super::*;

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn instrument_value() -> Instrument {
    Instrument {
        id: 0,
        isin: "XX0000000009".into(),
        ticker: Some("T.AS".into()),
        name: "Test".into(),
        category: "Equity".into(),
        ter_pct: Some(dec!(0.12)),
        holds_bonds: false,
        exchange_tax: None,
        close_2025: Some(Close2025 {
            price_eur: dec!(100.123456789012345678),
            date: day(2025, 12, 30),
            source: "test".into(),
        }),
    }
}

/// A person, an account and an instrument.
fn seed(store: &mut Store) -> (AccountId, InstrumentId) {
    let person = insert_person(&store.conn, "Ik").unwrap();
    let account = Account {
        id: 0,
        name: "A".into(),
        broker: "B".into(),
        owners: vec![OwnerShare {
            person_id: person,
            share: Decimal::ONE,
        }],
    };
    let account = insert_account(&store.conn, &account).unwrap();
    let instrument = store.add_instrument(&instrument_value()).unwrap();
    (account, instrument)
}

fn buy(account_id: AccountId, instrument_id: InstrumentId, quantity: Decimal) -> Trade {
    Trade {
        id: 0,
        account_id,
        instrument_id,
        order_date: Some(day(2026, 1, 4)),
        trade_date: day(2026, 1, 5),
        side: Side::Buy,
        quantity,
        price: dec!(101.000000000000000001),
        currency: Currency::Eur,
        fx_rate: None,
        fees_eur: Some(dec!(0)),
        net_eur: Some(dec!(1010.55)),
        tax_withheld_eur: None,
        reference: Some("R".into()),
    }
}

fn sell(account: AccountId, instrument: InstrumentId, quantity: Decimal) -> Trade {
    Trade {
        side: Side::Sell,
        trade_date: day(2026, 2, 5),
        ..buy(account, instrument, quantity)
    }
}

fn file_db() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("sub").join("meritax.db");
    (folder, path)
}

#[test]
fn new_database_has_only_the_2026_parameters() {
    let store = Store::open_in_memory().unwrap();
    assert!(store.is_empty().unwrap());
    assert_eq!(
        store.portfolio().unwrap().tax_years,
        [TaxYear {
            year: 2026,
            rate: dec!(0.10),
            exemption: dec!(10000),
            carry_slice: dec!(1000),
            carry_cap: dec!(5000),
        }]
    );
    assert_eq!(store.backup().unwrap(), None);
}

#[test]
fn every_table_survives_reopening() {
    let (_folder, path) = file_db();
    let mut store = Store::open(&path).unwrap();
    let (account, instrument) = seed(&mut store);
    let mut trade = buy(account, instrument, dec!(10.5));
    trade.currency = Currency::Usd;
    trade.tax_withheld_eur = Some(dec!(0.01));
    trade.id = store.add_trade(&trade).unwrap();
    let opening = OpeningPosition {
        id: 1,
        account_id: account,
        instrument_id: instrument,
        quantity: dec!(3),
        average_price_eur: Some(dec!(90.0000000000000001)),
    };
    insert_opening(&store.conn, &opening).unwrap();
    let allocation = Allocation {
        instrument_id: instrument,
        country: "Japan".into(),
        region: "Azië".into(),
        pct: dec!(33.333333333333333333),
    };
    insert_allocation(&store.conn, &allocation).unwrap();
    let old = Quote {
        instrument_id: instrument,
        price_eur: dec!(1),
        at: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap(),
        source: "manual".into(),
    };
    let new = Quote {
        price_eur: dec!(110.1234),
        at: old.at + TimeDelta::milliseconds(500),
        source: "yahoo".into(),
        ..old.clone()
    };
    store.save_quotes(&[new.clone(), old]).unwrap();
    let year = TaxYear {
        year: 2027,
        rate: dec!(0.1),
        exemption: dec!(10123.45),
        carry_slice: dec!(1010),
        carry_cap: dec!(5050),
    };
    store.set_tax_year(&year).unwrap();
    store
        .save_fx_rate(Currency::Usd, trade.trade_date, dec!(1.0871), "ecb")
        .unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    assert!(!store.is_empty().unwrap());
    let portfolio = store.portfolio().unwrap();
    assert_eq!(portfolio.persons[0].name, "Ik");
    assert_eq!(portfolio.accounts[0].owners[0].share, Decimal::ONE);
    let mut expected = instrument_value();
    expected.id = instrument;
    assert_eq!(portfolio.instruments, [expected]);
    // The rate of the trade date is filled in.
    trade.fx_rate = Some(dec!(1.0871));
    assert_eq!(portfolio.trades, [trade]);
    assert_eq!(portfolio.openings, [opening]);
    assert_eq!(portfolio.tax_years[1], year);
    assert_eq!(store.allocations().unwrap(), [allocation]);
    assert_eq!(store.quotes().unwrap(), [new]);
}

#[test]
fn own_rate_wins_over_the_saved_one() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, instrument) = seed(&mut store);
    let mut trade = buy(account, instrument, dec!(1));
    trade.currency = Currency::Usd;
    trade.fx_rate = Some(dec!(1.2));
    store
        .save_fx_rate(Currency::Usd, trade.trade_date, dec!(1.1), "ecb")
        .unwrap();
    store.add_trade(&trade).unwrap();
    assert_eq!(
        store.portfolio().unwrap().trades[0].fx_rate,
        Some(dec!(1.2))
    );
    let eur = store.save_fx_rate(Currency::Eur, trade.trade_date, dec!(1), "x");
    assert!(matches!(eur, Err(StoreError::Invalid(_))));
}

#[test]
fn trades_can_be_changed_and_removed() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, instrument) = seed(&mut store);
    let id = store
        .add_trade(&buy(account, instrument, dec!(10)))
        .unwrap();
    let mut changed = buy(account, instrument, dec!(7));
    changed.id = id;
    store.update_trade(&changed).unwrap();
    assert_eq!(store.portfolio().unwrap().trades, [changed.clone()]);
    store.delete_trade(id).unwrap();
    assert!(store.portfolio().unwrap().trades.is_empty());
    assert!(matches!(
        store.delete_trade(id),
        Err(StoreError::NotFound("trade", _))
    ));
    assert!(matches!(
        store.update_trade(&changed),
        Err(StoreError::NotFound("trade", _))
    ));
}

#[test]
fn overselling_is_rolled_back() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, instrument) = seed(&mut store);
    let bought = store
        .add_trade(&buy(account, instrument, dec!(10)))
        .unwrap();
    store
        .add_trade(&sell(account, instrument, dec!(10)))
        .unwrap();
    let before = store.portfolio().unwrap();

    let oversold = |result: Result<()>| {
        assert!(matches!(
            result,
            Err(StoreError::Engine(EngineError::Oversold(_)))
        ));
    };
    oversold(
        store
            .add_trade(&sell(account, instrument, dec!(1)))
            .map(drop),
    );
    let mut smaller = buy(account, instrument, dec!(5));
    smaller.id = bought;
    oversold(store.update_trade(&smaller));
    oversold(store.delete_trade(bought));
    assert_eq!(store.portfolio().unwrap(), before);
}

#[test]
fn foreign_keys_are_enforced() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, instrument) = seed(&mut store);
    for trade in [
        buy(account + 1, instrument, dec!(1)),
        buy(account, instrument + 1, dec!(1)),
    ] {
        assert!(matches!(store.add_trade(&trade), Err(StoreError::Db(_))));
    }
    let quote = Quote {
        instrument_id: instrument + 1,
        price_eur: dec!(1),
        at: Utc::now(),
        source: "manual".into(),
    };
    assert!(store.save_quotes(&[quote]).is_err());
    assert!(store.add_instrument(&instrument_value()).is_err());
}

#[test]
fn malformed_stored_values_are_errors() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, instrument) = seed(&mut store);
    store.add_trade(&buy(account, instrument, dec!(1))).unwrap();
    for (bad, good) in [
        ("quantity = 'ten'", "quantity = '1'"),
        ("trade_date = '05/01/2026'", "trade_date = '2026-01-05'"),
    ] {
        let set = |value: &str| {
            let sql = format!("UPDATE trade SET {value}");
            store.conn.execute(&sql, []).unwrap();
        };
        set(bad);
        assert!(matches!(store.portfolio(), Err(StoreError::Db(_))));
        set(good);
    }
    assert!(store.portfolio().is_ok());
}

#[test]
fn backups_are_readable_and_never_overwritten() {
    let (_folder, path) = file_db();
    let mut store = Store::open(&path).unwrap();
    seed(&mut store);
    let first = store.backup().unwrap().unwrap();
    let second = store.backup().unwrap().unwrap();
    assert_ne!(first, second);
    assert_eq!(first.parent().unwrap(), path.with_file_name("backups"));
    let copy = Store::open(&first).unwrap();
    assert_eq!(copy.portfolio().unwrap(), store.portfolio().unwrap());
}

#[test]
fn a_newer_schema_is_refused_untouched() {
    let (_folder, path) = file_db();
    drop(Store::open(&path).unwrap());
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", 99).unwrap();
    drop(conn);
    let before = fs::read(&path).unwrap();
    assert!(matches!(
        Store::open(&path),
        Err(StoreError::NewerSchema(99))
    ));
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn an_upgrade_is_backed_up_first() {
    let (_folder, path) = file_db();
    let store = Store::open_with(&path, &MIGRATIONS[..1]).unwrap();
    // written as version 1 did, before later columns existed
    store
        .conn
        .execute_batch(
            "INSERT INTO instrument (isin, ticker, name, category, ter_pct, holds_bonds,
                 close_price_eur, close_date, close_source)
             VALUES ('XX0000000009', 'T.AS', 'Test', 'Equity', '0.12', 0,
                 '100.123456789012345678', '2025-12-30', 'test');",
        )
        .unwrap();
    drop(store);
    let backups = path.with_file_name("backups");
    assert!(!backups.exists());

    let next = MIGRATIONS;
    let upgraded = Store::open(&path).unwrap();
    let expected = Instrument {
        id: 1,
        ..instrument_value()
    };
    assert_eq!(upgraded.portfolio().unwrap().instruments, [expected]);
    assert!(upgraded.prices().unwrap().is_empty());
    drop(upgraded);
    let saved: Vec<_> = fs::read_dir(&backups).unwrap().collect();
    assert_eq!(saved.len(), 1);
    let old = Connection::open(saved[0].as_ref().unwrap().path()).unwrap();
    assert_eq!(schema::state(&old, next).unwrap(), schema::State::Outdated);
    let now = Connection::open(&path).unwrap();
    assert_eq!(schema::state(&now, next).unwrap(), schema::State::Current);
}

#[test]
fn default_path_ends_in_the_app_folder() {
    let path = default_path().unwrap();
    assert!(path.ends_with(Path::new("meritax").join("meritax.db")));
}

fn owners(shares: &[(PersonId, Decimal)]) -> Vec<OwnerShare> {
    shares
        .iter()
        .map(|&(person_id, share)| OwnerShare { person_id, share })
        .collect()
}

fn invalid_data<T: std::fmt::Debug>(result: Result<T>) {
    assert!(
        matches!(result, Err(StoreError::Engine(_))),
        "expected the engine to refuse: {result:?}"
    );
}

#[test]
fn persons_and_accounts_can_be_added_and_changed() {
    let mut store = Store::open_in_memory().unwrap();
    let an = store.add_person("An").unwrap();
    let bart = store.add_person("Bart").unwrap();
    store.rename_person(bart, "Bert").unwrap();
    let mut account = Account {
        id: 0,
        name: "Samen".into(),
        broker: "Demobank".into(),
        owners: owners(&[(an, dec!(0.5)), (bart, dec!(0.5))]),
    };
    account.id = store.add_account(&account).unwrap();
    let portfolio = store.portfolio().unwrap();
    assert_eq!(portfolio.persons[1].name, "Bert");
    assert_eq!(portfolio.accounts, [account.clone()]);

    account.name = "Alleen".into();
    account.broker = "Voorbeeldbank".into();
    account.owners = owners(&[(bart, Decimal::ONE)]);
    store.update_account(&account).unwrap();
    assert_eq!(store.portfolio().unwrap().accounts, [account]);
}

#[test]
fn bad_accounts_and_names_change_nothing() {
    let mut store = Store::open_in_memory().unwrap();
    let an = store.add_person("An").unwrap();
    let mut account = Account {
        id: 0,
        name: "A".into(),
        broker: "Demobank".into(),
        owners: owners(&[(an, Decimal::ONE)]),
    };
    account.id = store.add_account(&account).unwrap();
    let before = store.portfolio().unwrap();

    let half = Account {
        owners: owners(&[(an, dec!(0.5))]),
        ..account.clone()
    };
    invalid_data(store.add_account(&half));
    invalid_data(store.update_account(&half));
    let nobody = Account {
        owners: Vec::new(),
        ..account.clone()
    };
    invalid_data(store.update_account(&nobody));
    let stranger = Account {
        owners: owners(&[(an + 7, Decimal::ONE)]),
        ..account.clone()
    };
    assert!(store.update_account(&stranger).is_err());
    let unnamed = Account {
        name: " ".into(),
        ..account.clone()
    };
    assert!(matches!(
        store.update_account(&unnamed),
        Err(StoreError::Blank)
    ));
    assert!(matches!(store.add_person(""), Err(StoreError::Blank)));
    let missing = Account {
        id: account.id + 1,
        ..account
    };
    assert!(matches!(
        store.update_account(&missing),
        Err(StoreError::NotFound("account", _))
    ));
    assert!(matches!(
        store.rename_person(an + 1, "X"),
        Err(StoreError::NotFound("person", _))
    ));
    assert_eq!(store.portfolio().unwrap(), before);
}

#[test]
fn starting_empty_works_once() {
    let mut store = Store::open_in_memory().unwrap();
    assert!(matches!(
        store.start_empty("An", "Effecten", ""),
        Err(StoreError::Blank)
    ));
    assert!(store.is_empty().unwrap());
    store.start_empty("An", "Effecten", "Demobank").unwrap();
    let portfolio = store.portfolio().unwrap();
    assert_eq!(portfolio.persons[0].name, "An");
    assert_eq!(
        portfolio.accounts[0].owners,
        owners(&[(portfolio.persons[0].id, Decimal::ONE)])
    );
    assert!(matches!(
        store.start_empty("Bart", "B", "Demobank"),
        Err(StoreError::NotEmpty)
    ));
}

#[test]
fn instruments_can_be_changed() {
    let mut store = Store::open_in_memory().unwrap();
    let (_, id) = seed(&mut store);
    let changed = Instrument {
        id,
        isin: "XX0000000017".into(),
        ticker: None,
        name: "Other".into(),
        category: "Bonds".into(),
        ter_pct: None,
        holds_bonds: true,
        exchange_tax: Some(ExchangeTax::High),
        close_2025: Some(Close2025 {
            price_eur: dec!(7.5),
            date: day(2025, 12, 31),
            source: "manual".into(),
        }),
    };
    store.update_instrument(&changed).unwrap();
    assert_eq!(
        store.portfolio().unwrap().instruments,
        std::slice::from_ref(&changed)
    );
    let cleared = Instrument {
        close_2025: None,
        ..changed.clone()
    };
    store.update_instrument(&cleared).unwrap();
    assert_eq!(store.portfolio().unwrap().instruments, [cleared]);

    let second = store.add_instrument(&instrument_value()).unwrap();
    let clash = Instrument {
        id: second,
        ..changed.clone()
    };
    assert!(matches!(
        store.update_instrument(&clash),
        Err(StoreError::DuplicateIsin(_))
    ));
    assert!(matches!(
        store.add_instrument(&changed),
        Err(StoreError::DuplicateIsin(_))
    ));
    let missing = Instrument {
        id: second + 1,
        isin: "XX0000000025".into(),
        ..changed
    };
    assert!(matches!(
        store.update_instrument(&missing),
        Err(StoreError::NotFound("instrument", _))
    ));
}

#[test]
fn an_instrument_change_the_engine_refuses_is_rolled_back() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, instrument) = seed(&mut store);
    let old = Trade {
        order_date: None,
        trade_date: day(2025, 3, 3),
        ..buy(account, instrument, dec!(2))
    };
    store.add_trade(&old).unwrap();
    store
        .add_trade(&sell(account, instrument, dec!(1)))
        .unwrap();
    let before = store.portfolio().unwrap();

    let mut changed = before.instruments[0].clone();
    changed.close_2025 = None;
    invalid_data(store.update_instrument(&changed));
    changed.close_2025 = Some(Close2025 {
        price_eur: dec!(0),
        date: day(2025, 12, 31),
        source: "manual".into(),
    });
    invalid_data(store.update_instrument(&changed));
    invalid_data(store.add_instrument(&Instrument {
        isin: "XX0000000017".into(),
        ..changed
    }));
    assert_eq!(store.portfolio().unwrap(), before);
}

#[test]
fn tax_years_are_checked() {
    let mut store = Store::open_in_memory().unwrap();
    let before = store.portfolio().unwrap();
    let mut year = before.tax_years[0].clone();
    year.rate = dec!(1.5);
    invalid_data(store.set_tax_year(&year));
    year.rate = dec!(0.1);
    year.exemption = dec!(-1);
    invalid_data(store.set_tax_year(&year));
    year.year = 2025;
    assert!(matches!(
        store.set_tax_year(&year),
        Err(StoreError::TaxYearOutOfRange(2025))
    ));
    assert_eq!(store.portfolio().unwrap(), before);
}

#[test]
fn an_exchange_rate_the_engine_refuses_is_not_saved() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, instrument) = seed(&mut store);
    let trade = Trade {
        currency: Currency::Usd,
        fx_rate: None,
        ..buy(account, instrument, dec!(1))
    };
    store.add_trade(&trade).unwrap();
    let before = store.portfolio().unwrap();
    invalid_data(store.save_fx_rate(Currency::Usd, trade.trade_date, dec!(1e-9), "x"));
    assert_eq!(store.portfolio().unwrap(), before);
}

#[test]
fn daily_prices_prefer_closes_but_end_with_the_newest_quote() {
    let mut store = Store::open_in_memory().unwrap();
    let id = store.add_instrument(&instrument_value()).unwrap();
    let day = |d| day(2026, 1, d);
    let quote = |d, price| Quote {
        instrument_id: id,
        price_eur: price,
        at: day(d).and_hms_opt(15, 0, 0).unwrap().and_utc(),
        source: "yahoo".into(),
    };
    let close = |d, price| Close {
        instrument_id: id,
        date: day(d),
        price_eur: price,
    };
    let quotes = [quote(5, dec!(1)), quote(6, dec!(2)), quote(8, dec!(4))];
    store.save_quotes(&quotes).unwrap();
    store.save_closes(&[close(6, dec!(20))]).unwrap();
    store
        .save_closes(&[close(6, dec!(21)), close(8, dec!(41))])
        .unwrap();
    let prices = store.prices().unwrap();
    let expected = [(day(5), dec!(1)), (day(6), dec!(21)), (day(8), dec!(4))];
    assert_eq!(prices[&id], expected.into());
}

#[test]
fn imported_trades_go_in_together_or_not_at_all() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, known) = seed(&mut store);
    let before = store.portfolio().unwrap();
    let new = Instrument {
        id: -1,
        isin: "XX0000000077".into(),
        ..instrument_value()
    };
    let trades = [buy(account, known, dec!(1)), buy(account, -1, dec!(2))];
    let oversold = Trade {
        side: Side::Sell,
        ..buy(account, -1, dec!(3))
    };
    let mut refused = trades.to_vec();
    refused.push(oversold);
    invalid_data(store.import_trades(std::slice::from_ref(&new), &refused));
    assert_eq!(store.portfolio().unwrap(), before);

    store.import_trades(&[new], &trades).unwrap();
    let after = store.portfolio().unwrap();
    assert_eq!(after.trades.len(), before.trades.len() + 2);
    let added = after.instruments.last().unwrap();
    assert_eq!(added.isin, "XX0000000077");
    let units = |id| -> Decimal {
        let trades = after.trades.iter().filter(|t| t.instrument_id == id);
        trades.map(|t| t.quantity).sum()
    };
    assert_eq!(units(added.id), dec!(2));
}

fn target(region: &str, pct: Decimal) -> Target {
    Target {
        region: region.into(),
        pct,
    }
}

#[test]
fn the_target_mix_is_replaced_as_a_whole() {
    let mut store = Store::open_in_memory().unwrap();
    assert!(store.targets().unwrap().is_empty());
    let first = [target("Europa", dec!(60)), target("Goud", dec!(40))];
    store.save_targets(&first).unwrap();
    let second = [target("Goud", dec!(12.5)), target("Europa", dec!(87.5))];
    store.save_targets(&second).unwrap();
    assert_eq!(store.targets().unwrap(), second);
    for bad in [
        vec![target("Europa", dec!(99))],
        vec![target("A", dec!(101)), target("B", dec!(-1))],
    ] {
        assert!(matches!(
            store.save_targets(&bad),
            Err(StoreError::Invalid(_))
        ));
    }
    assert_eq!(store.targets().unwrap(), second);
}

#[test]
fn skipped_instruments_and_settings_are_remembered() {
    let mut store = Store::open_in_memory().unwrap();
    let (_, instrument) = seed(&mut store);
    store.set_skipped(instrument, true).unwrap();
    store.set_skipped(instrument, true).unwrap();
    assert_eq!(store.skipped().unwrap(), [instrument]);
    store.set_skipped(instrument, false).unwrap();
    assert!(store.skipped().unwrap().is_empty());

    assert_eq!(store.setting("a").unwrap(), None);
    store.save_setting("a", "1").unwrap();
    store.save_setting("a", "2").unwrap();
    assert_eq!(store.setting("a").unwrap(), Some("2".into()));
}

#[test]
fn an_unchanged_region_keeps_its_countries() {
    let mut store = Store::open_in_memory().unwrap();
    let (_, instrument) = seed(&mut store);
    let part = |country: &str, region: &str, pct| Allocation {
        instrument_id: instrument,
        country: country.into(),
        region: region.into(),
        pct,
    };
    let old = [
        part("Frankrijk", "Europa", dec!(20)),
        part("Spanje", "Europa", dec!(10)),
        part("China", "Groeimarkten", dec!(70)),
    ];
    for allocation in &old {
        insert_allocation(&store.conn, allocation).unwrap();
    }
    let split = [
        target("Europa", dec!(30)),
        target("Groeimarkten", dec!(60)),
        target("Goud", dec!(10)),
        target("Zilver", dec!(0)),
    ];
    store.set_split(instrument, &split).unwrap();
    let expected = [
        old[0].clone(),
        old[1].clone(),
        part(UNKNOWN_COUNTRY, "Groeimarkten", dec!(60)),
        part(UNKNOWN_COUNTRY, "Goud", dec!(10)),
    ];
    assert_eq!(store.allocations().unwrap(), expected);
}

fn split(instrument_id: InstrumentId, date: NaiveDate, new_units: Decimal) -> Split {
    Split {
        instrument_id,
        date,
        new_units,
        old_units: Decimal::ONE,
    }
}

#[test]
fn a_reported_split_waits_for_an_answer_and_adjusts_old_quotes() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, id) = seed(&mut store);
    store.add_trade(&buy(account, id, dec!(10))).unwrap();
    let at = |d: NaiveDate| d.and_hms_opt(15, 0, 0).unwrap().and_utc();
    let quote = |date, price_eur| Quote {
        instrument_id: id,
        price_eur,
        at: at(date),
        source: "yahoo".into(),
    };
    let close = |date, price_eur| Close {
        instrument_id: id,
        date,
        price_eur,
    };
    store
        .save_quotes(&[quote(day(2026, 1, 9), dec!(120))])
        .unwrap();
    // a day that the refresh no longer has
    store
        .save_closes(&[close(day(2026, 1, 7), dec!(110))])
        .unwrap();

    let refresh = PriceRefresh {
        splits: vec![split(id, day(2026, 3, 2), dec!(4))],
        closes: vec![close(day(2026, 1, 8), dec!(29))],
        ..PriceRefresh::default()
    };
    store.save_refresh(&refresh).unwrap();
    let stored = store.splits().unwrap().remove(0);
    assert!(!stored.applied && !stored.answered);
    assert!(store.portfolio().unwrap().splits.is_empty());
    // the prices are those of the new units either way
    assert_eq!(store.quotes().unwrap()[0].price_eur, dec!(30));
    let expected = [(day(2026, 1, 8), dec!(29)), (day(2026, 1, 9), dec!(30))];
    assert_eq!(store.prices().unwrap()[&id], expected.into());

    // another refresh keeps the question open, and later the answer
    store.save_refresh(&refresh).unwrap();
    assert_eq!(store.splits().unwrap(), std::slice::from_ref(&stored));
    for applied in [true, false] {
        store
            .update_split(stored.id, &stored.split, applied)
            .unwrap();
        store.save_refresh(&refresh).unwrap();
        let split = store.splits().unwrap().remove(0);
        assert!(split.answered);
        assert_eq!(split.applied, applied);
        let in_use = store.portfolio().unwrap().splits.len();
        assert_eq!(in_use, usize::from(applied));
        assert_eq!(store.prices().unwrap()[&id], expected.into());
    }
}

#[test]
fn a_split_that_the_sales_contradict_cannot_be_applied() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, id) = seed(&mut store);
    store.add_trade(&buy(account, id, dec!(10))).unwrap();
    store.add_trade(&sell(account, id, dec!(9))).unwrap();
    let mut reverse = split(id, day(2026, 1, 20), dec!(1));
    reverse.old_units = dec!(5);
    let refresh = PriceRefresh {
        splits: vec![reverse.clone()],
        ..PriceRefresh::default()
    };
    store.save_refresh(&refresh).unwrap();
    let stored = store.splits().unwrap().remove(0);
    assert!(matches!(
        store.update_split(stored.id, &reverse, true),
        Err(StoreError::Engine(EngineError::Oversold(_)))
    ));
    // so the question stays
    assert_eq!(store.splits().unwrap(), [stored]);
}

#[test]
fn yahoo_takes_over_a_split_typed_a_few_days_off() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, id) = seed(&mut store);
    store.add_trade(&buy(account, id, dec!(10))).unwrap();
    let typed = split(id, day(2026, 3, 4), dec!(4));
    store.add_split(&typed).unwrap();
    assert!(matches!(
        store.add_split(&typed),
        Err(StoreError::DuplicateSplit(_))
    ));
    // Yahoo did not adjust its closes for a split it does not report
    let close = Close {
        instrument_id: id,
        date: day(2026, 1, 8),
        price_eur: dec!(116),
    };
    store.save_closes(std::slice::from_ref(&close)).unwrap();
    assert_eq!(store.prices().unwrap()[&id][&close.date], dec!(29));

    let refresh = PriceRefresh {
        splits: vec![split(id, day(2026, 3, 2), dec!(4))],
        ..PriceRefresh::default()
    };
    store.save_refresh(&refresh).unwrap();
    let splits = store.splits().unwrap();
    assert_eq!(splits.len(), 1);
    assert_eq!(splits[0].split, refresh.splits[0]);
    assert_eq!(splits[0].source, "yahoo");
    assert!(splits[0].applied && splits[0].answered);
    store.delete_split(splits[0].id).unwrap();
    assert!(store.splits().unwrap().is_empty());
}

#[test]
fn official_rates_cover_holidays_and_replace_other_ones() {
    let mut store = Store::open_in_memory().unwrap();
    let (account, id) = seed(&mut store);
    let trade = Trade {
        currency: Currency::Usd,
        // Easter Monday: New York trades, the ECB has no rate
        trade_date: day(2026, 4, 6),
        ..buy(account, id, dec!(1))
    };
    store.add_trade(&trade).unwrap();
    let date = trade.trade_date;
    let usd = Currency::Usd;
    assert_eq!(store.rate_days(date).unwrap(), [date]);
    assert!(store.rate_days(day(2026, 4, 5)).unwrap().is_empty());
    assert!(store.needs_rate(usd, date).unwrap());

    store.save_fx_rate(usd, date, dec!(1.5), "yahoo").unwrap();
    assert_eq!(store.fx_rate(usd, date).unwrap(), Some(dec!(1.5)));
    assert!(store.needs_rate(usd, date).unwrap());

    let rates = |days: &[(NaiveDate, Decimal)]| PriceRefresh {
        rates: days.iter().copied().collect(),
        ..PriceRefresh::default()
    };
    store
        .save_refresh(&rates(&[(day(2026, 4, 2), dec!(1.08))]))
        .unwrap();
    assert_eq!(
        store.portfolio().unwrap().trades[0].fx_rate,
        Some(dec!(1.08))
    );
    // without a later rate, the one of the day itself may still come
    assert!(store.needs_rate(usd, date).unwrap());
    store
        .save_refresh(&rates(&[(day(2026, 4, 7), dec!(1.09))]))
        .unwrap();
    assert!(!store.needs_rate(usd, date).unwrap());
    assert_eq!(store.fx_rate(usd, date).unwrap(), Some(dec!(1.08)));
    // too far from any rate
    assert_eq!(store.fx_rate(usd, day(2026, 4, 20)).unwrap(), None);
}

#[test]
fn only_the_last_download_of_a_day_is_kept() {
    let mut store = Store::open_in_memory().unwrap();
    let id = store.add_instrument(&instrument_value()).unwrap();
    let quote = |d, hour, source: &str| Quote {
        instrument_id: id,
        price_eur: Decimal::from(hour),
        at: day(2026, 1, d).and_hms_opt(hour, 0, 0).unwrap().and_utc(),
        source: source.into(),
    };
    for q in [
        quote(5, 16, "yahoo"),
        quote(6, 9, "manual"),
        quote(6, 10, "yahoo"),
        quote(6, 11, "yahoo"),
    ] {
        store.save_quotes(&[q]).unwrap();
    }
    let mut statement = store.conn.prepare("SELECT at FROM price ORDER BY at");
    let hours: Vec<String> = statement
        .as_mut()
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|at| at.unwrap()[8..13].to_string())
        .collect();
    assert_eq!(hours, ["05T16", "06T09", "06T11"]);
}
