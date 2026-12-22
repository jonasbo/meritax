mod common;

use common::*;
use meritax_core::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn split(book: &mut Book, day: &str, new_units: Decimal, old_units: Decimal) {
    book.0.splits.push(Split {
        instrument_id: FUND,
        date: date(day),
        new_units,
        old_units,
    });
}

#[test]
fn a_split_multiplies_units_and_keeps_the_cost() {
    let mut book = Book::new();
    book.buy("2026-02-02", dec!(10), dec!(90));
    book.buy("2026-06-02", dec!(3), dec!(31));
    split(&mut book, "2026-06-01", dec!(3), dec!(1));
    let report = book.report(2026);
    assert_eq!(report.positions[0].quantity, dec!(33));
    assert_eq!(report.positions[0].purchase_cost_eur, Some(dec!(993)));
    assert_eq!(report.positions[0].tax_cost_eur, Some(dec!(993)));
}

#[test]
fn a_purchase_on_the_day_of_the_split_is_in_new_units() {
    let mut book = Book::new();
    book.buy("2026-06-01", dec!(3), dec!(30));
    split(&mut book, "2026-06-01", dec!(3), dec!(1));
    assert_eq!(book.report(2026).positions[0].quantity, dec!(3));
}

#[test]
fn sales_before_and_after_a_split_use_their_own_units() {
    let mut book = Book::new();
    book.buy("2026-02-02", dec!(10), dec!(90));
    book.sell("2026-03-02", dec!(4), dec!(100));
    split(&mut book, "2026-06-01", dec!(3), dec!(1));
    book.sell("2026-07-01", dec!(18), dec!(40));
    let report = book.report(2026);
    assert_eq!(report.sales[0].gain_eur, Some(dec!(40)));
    // the 6 units left cost 540 and became 18
    assert_eq!(report.sales[1].gain_eur, Some(dec!(180)));
    assert!(report.positions.is_empty());

    book.sell("2026-07-02", dec!(1), dec!(40));
    assert_eq!(calculate(&book.0, 2026), Err(EngineError::Oversold(4)));
}

#[test]
fn the_2025_close_follows_a_later_split() {
    let mut book = Book::new();
    book.opening(dec!(10), Some(dec!(80)));
    split(&mut book, "2025-03-03", dec!(5), dec!(1));
    split(&mut book, "2026-06-01", dec!(4), dec!(1));
    book.sell("2026-07-01", dec!(20), dec!(30));
    let report = book.report(2026);
    // the opening was counted after the split of 2025
    assert_eq!(report.sales[0].matches[0].cost_eur, dec!(500));
    assert_eq!(report.sales[0].gain_eur, Some(dec!(100)));
    assert_eq!(report.positions[0].quantity, dec!(20));
    assert_eq!(report.positions[0].tax_cost_eur, Some(dec!(500)));
    assert_eq!(report.positions[0].purchase_cost_eur, Some(dec!(400)));
}

#[test]
fn the_historical_average_follows_every_split() {
    let mut book = Book::new();
    // 10 at 240 become 20 at 120, and 20 at 130 follow: 125 on average
    book.buy("2024-02-01", dec!(10), dec!(240));
    split(&mut book, "2025-02-03", dec!(2), dec!(1));
    book.buy("2025-05-02", dec!(20), dec!(130));
    split(&mut book, "2026-06-01", dec!(5), dec!(1));
    book.sell("2026-07-01", dec!(10), dec!(28));
    let sale = &book.report(2026).sales[0];
    assert_eq!(sale.matches[0].basis, CostBasis::HistoricalAverage);
    assert_eq!(sale.gain_eur, Some(dec!(30)));
}

#[test]
fn a_reverse_split_can_be_sold_as_shown() {
    let mut book = Book::new();
    book.buy("2026-02-02", dec!(10), dec!(3));
    book.buy("2026-02-03", dec!(10), dec!(3));
    split(&mut book, "2026-06-01", dec!(1), dec!(3));
    let held = book.report(2026).positions[0].quantity;
    assert_eq!(held, dec!(6.666666));
    book.sell("2026-07-01", held, dec!(9));
    assert!(book.report(2026).positions.is_empty());
}

#[test]
fn growth_does_not_jump_at_a_split() {
    let mut book = Book::new();
    book.opening(dec!(2), None);
    book.buy("2026-03-02", dec!(10), dec!(100));
    split(&mut book, "2026-03-04", dec!(4), dec!(1));
    book.sell("2026-03-05", dec!(8), dec!(25));
    let closes = [("2026-03-02", 25), ("2026-03-03", 25), ("2026-03-04", 25)];
    let closes = closes.map(|(day, price)| (date(day), Decimal::from(price)));
    let prices = Prices::from([(FUND, closes.into())]);
    let days = growth(&book.0, &prices, date("2026-03-05")).unwrap();
    assert_eq!(days[0].value_eur, dec!(200));
    let last: Vec<_> = days[days.len() - 4..].iter().map(|d| d.value_eur).collect();
    assert_eq!(last, [dec!(1200), dec!(1200), dec!(1200), dec!(1000)]);
    assert!(performance(&days).gain_eur.is_zero());
}

#[test]
fn units_before_a_split_count_what_was_held_the_day_before() {
    let mut book = Book::new();
    book.opening(dec!(2), None);
    book.buy("2026-03-02", dec!(10), dec!(100));
    book.sell("2026-03-05", dec!(3), dec!(100));
    split(&mut book, "2026-04-01", dec!(4), dec!(1));
    book.buy("2026-06-01", dec!(7), dec!(25));
    let before = |day| book.0.units_before(FUND, date(day));
    assert_eq!(before("2026-06-01"), dec!(36));
    // neither the split of that day nor an opening from after it counts
    assert_eq!(before("2026-04-01"), dec!(9));
    assert_eq!(before("2025-06-02"), dec!(0));
}

#[test]
fn impossible_splits_are_errors() {
    let refused = |splits: &[(&str, Decimal, Decimal)]| {
        let mut book = Book::new();
        book.buy("2026-01-02", dec!(1_000_000_000), dec!(1));
        for (day, new, old) in splits {
            split(&mut book, day, *new, *old);
        }
        matches!(calculate(&book.0, 2026), Err(EngineError::Invalid(_)))
    };
    let day = "2026-06-01";
    assert!(refused(&[(day, dec!(0), dec!(1))]));
    assert!(refused(&[(day, dec!(1), dec!(0.5))]));
    assert!(refused(&[(day, dec!(2), dec!(1)), (day, dec!(2), dec!(1))]));
    assert!(refused(&[
        (day, dec!(10000), dec!(1)),
        ("2026-07-01", dec!(2), dec!(1))
    ]));
    // more units than any trade may have
    assert!(refused(&[(day, dec!(10000), dec!(1))]));
    assert!(!refused(&[(day, dec!(3), dec!(2))]));
}
