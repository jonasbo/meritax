mod common;

use common::*;
use meritax_core::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn taxable(gains: [Decimal; 3]) -> Vec<Decimal> {
    let mut book = Book::new();
    for (year, gain) in (2026..).zip(gains) {
        book.gain(year, gain);
    }
    let report = book.report(2028);
    (2026..=2028)
        .map(|y| year_of(&report, ANN, y).taxable_eur)
        .collect()
}

#[test]
fn carry_forward_tables() {
    let zero = dec!(0);
    assert_eq!(
        taxable([zero, dec!(1500), dec!(16000)]),
        [zero, zero, dec!(5500)]
    );
    assert_eq!(taxable([zero, zero, dec!(17500)]), [zero, zero, dec!(5500)]);
    assert_eq!(
        taxable([zero, dec!(5000), dec!(12500)]),
        [zero, zero, dec!(2500)]
    );
}

#[test]
fn circular_example_4() {
    let mut book = Book::new();
    let slices = [1000, 1020, 1040, 1060, 1080, 1100, 1120];
    for (year, slice) in (2027..).zip(slices) {
        let slice = Decimal::from(slice);
        book.tax_year(year, dec!(10000), slice, slice * dec!(5));
    }
    book.gain(2032, dec!(6000));

    let report = book.report(2033);
    let y2032 = year_of(&report, ANN, 2032);
    assert_eq!(y2032.carry_available, dec!(5500));
    assert_eq!(y2032.carry_used, dec!(5500));
    assert_eq!(y2032.exemption_used, dec!(500));
    assert_eq!(y2032.taxable_eur, dec!(0));
    assert_eq!(year_of(&report, ANN, 2033).carry_available, dec!(1420));
}

#[test]
fn pool_above_the_cap_is_kept() {
    let mut book = Book::new();
    book.tax_year(2027, dec!(10000), dec!(1000), dec!(1500));
    book.gain(2029, dec!(1500));
    let report = book.report(2030);
    assert_eq!(year_of(&report, ANN, 2029).carry_available, dec!(1500));
    // 3000 built up, 1500 used; 1500 stays plus 1000 new, capped at 1500.
    book.tax_year(2030, dec!(10000), dec!(1000), dec!(9000));
    assert_eq!(
        year_of(&book.report(2030), ANN, 2030).carry_available,
        dec!(2500)
    );
}

#[test]
fn every_person_and_year_is_listed_in_order() {
    let report = Book::new().report(2028);
    let keys: Vec<_> = report.years.iter().map(|y| (y.person_id, y.year)).collect();
    assert_eq!(
        keys,
        [
            (ANN, 2026),
            (ANN, 2027),
            (ANN, 2028),
            (BOB, 2026),
            (BOB, 2027),
            (BOB, 2028)
        ]
    );
}

#[test]
fn joint_account_is_split() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(100), dec!(100)).account_id = JOINT;
    let sale = book.sell("2026-02-05", dec!(100), dec!(400));
    sale.account_id = JOINT;
    sale.tax_withheld_eur = Some(dec!(3000));

    let report = book.report(2026);
    for person in [ANN, BOB] {
        let year = year_of(&report, person, 2026);
        assert_eq!(year.gains_eur, dec!(15000));
        assert_eq!(year.tax_eur, dec!(500));
        assert_eq!(year.withheld_eur, dec!(1500));
        assert_eq!(year.balance_eur, dec!(-1000));
    }
}

#[test]
fn tax_is_rounded_half_away_from_zero() {
    let mut book = Book::new();
    book.tax_year(2026, dec!(0), dec!(0), dec!(0));
    book.gain(2026, dec!(0.25));
    assert_eq!(year_of(&book.report(2026), ANN, 2026).tax_eur, dec!(0.03));
}

#[test]
fn bond_funds_are_left_out_but_their_withholding_counts() {
    let mut book = Book::new();
    book.0.instruments[0].holds_bonds = true;
    book.buy("2026-01-05", dec!(10), dec!(100));
    book.sell("2026-02-05", dec!(10), dec!(90)).tax_withheld_eur = Some(dec!(25));

    let report = book.report(2027);
    assert_eq!(report.sales[0].gain_eur, None);
    assert_eq!(report.sales[0].matches[0].gain_eur, dec!(-100));
    let year = year_of(&report, ANN, 2026);
    assert_eq!((year.gains_eur, year.losses_eur), (dec!(0), dec!(0)));
    assert_eq!(year.withheld_eur, dec!(25));
    assert_eq!(year.balance_eur, dec!(-25));
    assert!(year.incomplete);
    assert!(!year_of(&report, ANN, 2027).incomplete);
    assert!(!year_of(&report, BOB, 2026).incomplete);
}

#[test]
fn a_year_without_parameters_is_provisional() {
    let mut book = Book::new();
    book.tax_year(2028, dec!(20000), dec!(2000), dec!(9000));
    book.0.tax_years.reverse();
    let report = book.report(2029);
    let flags = |y| {
        let year = year_of(&report, ANN, y);
        (year.provisional, year.exemption)
    };
    assert_eq!(flags(2026), (false, dec!(10000)));
    assert_eq!(flags(2027), (true, dec!(10000)));
    assert_eq!(flags(2029), (true, dec!(20000)));

    book.0.tax_years.retain(|y| y.year == 2028);
    assert!(matches!(
        calculate(&book.0, 2029),
        Err(EngineError::Invalid(_))
    ));
}
