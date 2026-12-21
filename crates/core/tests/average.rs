//! The historical average purchase price. The 2025 close is 100.

mod common;

use common::*;
use meritax_core::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

/// Holds 10 units with the given average and sells them.
fn sell(average: Decimal, day: &str, price: Decimal) -> LotMatch {
    let mut book = Book::new();
    book.opening(dec!(10), Some(average));
    book.sell(day, dec!(10), price);
    book.report(2031).sales[0].matches[0].clone()
}

#[test]
fn a_higher_average_lowers_the_gain_through_2030() {
    let matched = sell(dec!(120), "2030-12-31", dec!(150));
    assert_eq!(matched.basis, CostBasis::HistoricalAverage);
    assert_eq!(matched.cost_eur, dec!(1200));
    assert_eq!(matched.gain_eur, dec!(300));
}

#[test]
fn the_gain_is_floored_at_zero() {
    let matched = sell(dec!(180), "2026-05-01", dec!(150));
    assert_eq!(matched.basis, CostBasis::HistoricalAverage);
    assert_eq!(matched.cost_eur, dec!(1800));
    assert_eq!(matched.gain_eur, dec!(0));
}

#[test]
fn it_never_changes_a_loss_or_a_zero_gain() {
    let loss = sell(dec!(120), "2026-05-01", dec!(90));
    assert_eq!(loss.basis, CostBasis::Close2025);
    assert_eq!(loss.gain_eur, dec!(-100));

    let flat = sell(dec!(120), "2026-05-01", dec!(100));
    assert_eq!(flat.basis, CostBasis::Close2025);
    assert_eq!(flat.gain_eur, dec!(0));
}

#[test]
fn a_lower_average_is_ignored() {
    let matched = sell(dec!(60), "2026-05-01", dec!(150));
    assert_eq!(matched.basis, CostBasis::Close2025);
    assert_eq!(matched.gain_eur, dec!(500));
}

#[test]
fn it_is_unavailable_from_2031() {
    let matched = sell(dec!(120), "2031-01-01", dec!(150));
    assert_eq!(matched.basis, CostBasis::Close2025);
    assert_eq!(matched.gain_eur, dec!(500));
}

#[test]
fn it_covers_all_purchases_before_2026() {
    let mut book = Book::new();
    book.opening(dec!(10), Some(dec!(130)));
    book.buy("2025-03-01", dec!(30), dec!(110));
    book.buy("2026-03-01", dec!(10), dec!(500));
    book.sell("2026-05-01", dec!(10), dec!(150));
    // (10*130 + 30*110) / 40 = 115
    let sale = &book.report(2026).sales[0];
    assert_eq!(sale.matches[0].cost_eur, dec!(1150));
    assert_eq!(sale.gain_eur, Some(dec!(350)));
}

#[test]
fn one_unknown_price_rules_it_out() {
    let mut book = Book::new();
    book.opening(dec!(10), Some(dec!(130)));
    book.opening(dec!(10), None);
    book.sell("2026-05-01", dec!(10), dec!(150));
    let report = book.report(2026);
    assert_eq!(report.sales[0].matches[0].basis, CostBasis::Close2025);
    assert_eq!(report.positions[0].purchase_cost_eur, None);
    assert_eq!(report.positions[0].tax_cost_eur, Some(dec!(1000)));
}
