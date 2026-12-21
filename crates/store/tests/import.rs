use std::fs;
use std::path::{Path, PathBuf};

use meritax_core::{Currency, Side};
use meritax_store::{ImportReport, Result, Store, StoreError, import_transacties};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn sample_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/sample.json")
}

fn sample() -> String {
    fs::read_to_string(sample_path()).unwrap()
}

/// Imports `json` into a fresh in-memory database.
fn import(json: &str) -> (Store, Result<ImportReport>) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("transacties.json");
    fs::write(&path, json).unwrap();
    let mut store = Store::open_in_memory().unwrap();
    let result = import_transacties(&mut store, &path);
    assert_eq!(fs::read_to_string(&path).unwrap(), json);
    (store, result)
}

#[test]
fn the_sample_matches_the_numbers_worked_out_by_hand() {
    let (store, report) = import(&sample());
    let report = report.unwrap();
    assert!(report.all_ok(), "{report:?}");
    assert_eq!(report.needs_review, ["DEMO-3"]);
    let checks: Vec<_> = report
        .positions
        .iter()
        .map(|p| {
            assert_eq!(p.old_quantity, p.new_quantity);
            (
                p.isin.as_str(),
                p.new_quantity,
                p.old_cost_eur,
                p.new_cost_eur,
                p.fees_eur,
            )
        })
        .collect();
    let row = |isin, quantity: i64, old, new, fees| (isin, Decimal::from(quantity), old, new, fees);
    let mut sorted = checks.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        [
            // 10 x 100.25 + 5 x 104; the old page added the 2.62 fees
            row("XX0000000001", 15, dec!(1525.12), dec!(1522.50), dec!(2.62)),
            // 100 x 7.123, all bought before 2026
            row("XX0000000002", 100, dec!(712.3), dec!(712.3), dec!(0)),
            // no rate and unknown fees: the net amount
            row("XX0000000003", 20, dec!(853.02), dec!(853.02), dec!(0)),
        ]
    );

    let portfolio = store.portfolio().unwrap();
    assert_eq!(portfolio.persons.len(), 1);
    assert_eq!(portfolio.persons[0].name, "Ik");
    let brokers: Vec<_> = portfolio.accounts.iter().map(|a| &a.broker).collect();
    assert_eq!(brokers, ["Demobank", "Voorbeeldbank"]);
    assert_eq!(portfolio.instruments.len(), 3);
    assert_eq!(portfolio.instruments[0].name, "Demo World (Acc)");
    assert_eq!(portfolio.instruments[0].ter_pct, Some(dec!(0.2)));
    let close = portfolio.instruments[1].close_2025.as_ref().unwrap();
    assert_eq!(close.price_eur, dec!(7.123));
    assert_eq!(portfolio.instruments[2].close_2025, None);
    assert_eq!(portfolio.openings.len(), 2);
    assert_eq!(portfolio.openings[0].average_price_eur, Some(dec!(90)));
    assert_eq!(portfolio.trades.len(), 3);
    let usd = portfolio
        .trades
        .iter()
        .find(|t| t.currency == Currency::Usd)
        .unwrap();
    assert_eq!((usd.side, usd.fees_eur), (Side::Buy, None));
    assert_eq!(usd.net_eur, Some(dec!(853.02)));
    assert_eq!(store.allocations().unwrap().len(), 6);
    let quotes = store.quotes().unwrap();
    assert_eq!(quotes.len(), 3);
    assert_eq!(quotes[0].price_eur, dec!(110.5));
    assert_eq!(quotes[0].source, "import");
    assert_eq!(quotes[0].at.to_rfc3339(), "2026-06-30T00:00:00+00:00");
}

#[test]
fn a_byte_order_mark_is_accepted() {
    let (_, report) = import(&format!("\u{feff}{}", sample()));
    assert!(report.unwrap().all_ok());
}

#[test]
fn a_file_database_is_backed_up_and_the_source_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = Store::open(&folder.path().join("meritax.db")).unwrap();
    let before = fs::read(sample_path()).unwrap();
    import_transacties(&mut store, &sample_path()).unwrap();
    assert_eq!(fs::read(sample_path()).unwrap(), before);
    assert_eq!(
        fs::read_dir(folder.path().join("backups")).unwrap().count(),
        1
    );
}

#[test]
fn a_database_with_data_is_refused() {
    let (mut store, first) = import(&sample());
    first.unwrap();
    let before = store.portfolio().unwrap();
    let again = import_transacties(&mut store, &sample_path());
    assert!(matches!(again, Err(StoreError::NotEmpty)));
    assert_eq!(store.portfolio().unwrap(), before);
}

#[test]
fn a_quantity_mismatch_imports_nothing() {
    let json = sample().replacen("\"aantal\": 100,", "\"aantal\": 101,", 1);
    let (store, result) = import(&json);
    let Err(StoreError::ImportMismatch(message)) = result else {
        panic!("{result:?}");
    };
    assert!(message.contains("XX0000000002"), "{message}");
    assert!(!message.contains("XX0000000001"), "{message}");
    assert!(store.is_empty().unwrap());
    assert!(store.quotes().unwrap().is_empty());
    assert!(store.allocations().unwrap().is_empty());
}

#[test]
fn a_cost_difference_is_reported_not_refused() {
    let json = sample().replace(
        "\"fiscale_aanschafwaarde_eur\": 712.3,",
        "\"fiscale_aanschafwaarde_eur\": 700,",
    );
    let (store, report) = import(&json);
    let report = report.unwrap();
    assert!(!report.all_ok());
    assert_eq!(report.positions.iter().filter(|p| !p.ok).count(), 1);
    assert!(!store.is_empty().unwrap());
}

#[test]
fn a_position_sold_to_zero_is_checked_on_quantity() {
    let json = r#"{
      "etfs": [{"isin": "XX1", "naam": "One"}],
      "portefeuille": {"posities": [{
        "isin": "XX1", "broker": "B", "aantal": 0, "fiscale_aanschafwaarde_eur": 0,
        "transacties": [
          {"uitvoeringsdatum": "2026-01-05", "type": "aankoop", "aantal": 2,
           "prijs_per_stuk": 10, "prijs_munt": "EUR", "kosten_eur": 1},
          {"uitvoeringsdatum": "2026-02-05", "type": "verkoop", "aantal": 2,
           "prijs_per_stuk": 1.2e1, "prijs_munt": "EUR"}
        ]}]}
    }"#;
    let (store, report) = import(json);
    let report = report.unwrap();
    assert!(report.all_ok(), "{report:?}");
    assert_eq!(report.positions[0].new_quantity, dec!(0));
    assert_eq!(report.positions[0].fees_eur, dec!(0));
    assert_eq!(store.portfolio().unwrap().trades[1].price, dec!(12));
}

#[test]
fn bad_input_is_an_error_and_imports_nothing() {
    let cases = [
        "{".to_owned(),
        "{}".to_owned(),
        sample().replace("\"type\": \"aankoop\"", "\"type\": \"split\""),
        sample().replace("\"prijs_munt\": \"USD\"", "\"prijs_munt\": \"GBP\""),
        sample().replace("\"aantal\": 15,", "\"aantal\": \"15\","),
        sample().replace("2026-03-10", "10/03/2026"),
    ];
    for json in cases {
        let (store, result) = import(&json);
        assert!(matches!(result, Err(StoreError::Json(_))), "{result:?}");
        assert!(store.is_empty().unwrap());
    }
}
