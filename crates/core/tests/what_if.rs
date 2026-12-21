mod common;

use common::*;
use meritax_core::*;
use rust_decimal_macros::dec;

#[test]
fn compares_the_owners_tax_and_leaves_the_input_alone() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(300), dec!(100)).account_id = JOINT;
    let first = book.sell("2026-02-05", dec!(100), dec!(300));
    first.account_id = JOINT;
    let original = book.0.clone();

    let mut sale = trade(1, Side::Sell, "2026-03-05", dec!(100), dec!(300));
    sale.account_id = JOINT;
    let result = what_if(&book.0, sale).expect("what-if");

    // Each owner: 10000 gain before (no tax), 20000 after (1000 tax).
    assert_eq!(result.tax_before_eur, dec!(0));
    assert_eq!(result.tax_after_eur, dec!(2000));
    assert_eq!(result.sale.trade_id, 3);
    assert_eq!(result.sale.gain_eur, Some(dec!(20000)));
    assert_eq!(result.years_after.len(), 2);
    assert_eq!(book.0, original);
}

#[test]
fn rejects_buys_and_old_dates() {
    let book = Book::new();
    for sale in [
        trade(1, Side::Buy, "2026-03-05", dec!(1), dec!(1)),
        trade(1, Side::Sell, "2025-12-31", dec!(1), dec!(1)),
    ] {
        assert!(matches!(
            what_if(&book.0, sale),
            Err(EngineError::Invalid(_))
        ));
    }
    let too_much = trade(1, Side::Sell, "2026-03-05", dec!(1), dec!(1));
    assert_eq!(what_if(&book.0, too_much), Err(EngineError::Oversold(1)));
}
