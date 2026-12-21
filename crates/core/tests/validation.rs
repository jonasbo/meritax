mod common;

use common::*;
use meritax_core::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn rejected(change: impl FnOnce(&mut Portfolio)) -> EngineError {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(1), dec!(1));
    change(&mut book.0);
    calculate(&book.0, 2026).expect_err("should be rejected")
}

#[test]
fn owner_shares_must_add_up_to_one() {
    let error = rejected(|p| p.accounts[1].owners[0].share = dec!(0.4));
    assert_eq!(error, EngineError::OwnerShares("Joint".into()));
}

#[test]
fn bad_values_are_errors_not_panics() {
    let changes: [fn(&mut Portfolio); 9] = [
        |p| p.trades[0].quantity = dec!(0),
        |p| p.trades[0].price = dec!(-1),
        |p| p.trades[0].price = Decimal::MAX,
        |p| p.trades[0].fx_rate = Some(dec!(0)),
        |p| p.trades[0].account_id = 99,
        |p| p.trades[0].instrument_id = 99,
        |p| p.accounts[0].owners[0].person_id = 99,
        |p| p.trades.push(p.trades[0].clone()),
        |p| p.tax_years[0].rate = Decimal::MAX,
    ];
    for change in changes {
        assert!(matches!(rejected(change), EngineError::Invalid(_)));
    }
}

#[test]
fn the_year_must_be_in_range() {
    let book = Book::new();
    for year in [2025, i32::MAX] {
        assert!(matches!(
            calculate(&book.0, year),
            Err(EngineError::Invalid(_))
        ));
    }
}
