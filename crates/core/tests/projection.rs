mod common;

use common::*;
use meritax_core::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn start(account_id: AccountId, value: Decimal, cost: Decimal) -> AccountStart {
    AccountStart {
        account_id,
        value_eur: value,
        cost_eur: cost,
    }
}

fn plan(monthly: Decimal, yearly_return: Decimal, years: u32) -> SavingsPlan {
    SavingsPlan {
        monthly_eur: monthly,
        yearly_return,
        years,
    }
}

fn run(book: &Book, starts: &[AccountStart], plan: SavingsPlan) -> Vec<ProjectedYear> {
    let sales = book.report(2026).sales;
    project(&book.0, &sales, starts, &plan, date("2026-12-22")).unwrap()
}

#[test]
fn grows_and_adds_deposits() {
    let book = Book::new();
    let starts = [start(SOLO, dec!(1000), dec!(1000))];
    let years = run(&book, &starts, plan(dec!(0), dec!(0.1), 2));
    assert_eq!(years.len(), 3);
    assert_eq!(years[0].value_eur, dec!(1000));
    assert_eq!(years[2].value_eur, dec!(1210));
    assert_eq!(years[2].date, date("2028-12-22"));

    let flat = run(&book, &starts, plan(dec!(100), dec!(0), 1));
    assert_eq!(flat[1].value_eur, dec!(2200));
    assert_eq!(flat[1].invested_eur, dec!(2200));

    // a deposit grows until the end of the year, so by less than the full 10%
    let saved = run(&book, &starts, plan(dec!(100), dec!(0.1), 1));
    assert!(saved[1].value_eur > dec!(2300) && saved[1].value_eur < dec!(2420));
}

#[test]
fn taxes_the_gain_above_the_exemption() {
    let book = Book::new();
    // 30000 gain today: 10000 exempt, no carried exemption yet in 2026
    let starts = [start(SOLO, dec!(50000), dec!(20000))];
    let years = run(&book, &starts, plan(dec!(0), dec!(0), 6));
    assert_eq!(years[0].tax_eur, dec!(2000));
    assert_eq!(years[0].after_tax_eur(), dec!(48000));
    // one unused slice of 1000 per year, and at most 5000
    assert_eq!(years[1].tax_eur, dec!(1900));
    assert_eq!(years[5].tax_eur, dec!(1500));
    assert_eq!(years[6].tax_eur, dec!(1500));
}

#[test]
fn both_owners_use_their_exemption() {
    let book = Book::new();
    let joint = [start(JOINT, dec!(50000), dec!(20000))];
    assert_eq!(
        run(&book, &joint, plan(dec!(0), dec!(0), 0))[0].tax_eur,
        dec!(1000)
    );
}

#[test]
fn earlier_sales_of_the_year_use_up_the_exemption() {
    let mut book = Book::new();
    book.gain(2026, dec!(12000));
    let starts = [start(SOLO, dec!(5000), dec!(4000))];
    let years = run(&book, &starts, plan(dec!(0), dec!(0), 1));
    // only the extra tax counts, not the 200 already due
    assert_eq!(years[0].tax_eur, dec!(100));
    assert_eq!(years[1].tax_eur, dec!(0));
}

#[test]
fn deposits_are_no_gain() {
    let book = Book::new();
    let starts = [
        start(SOLO, dec!(0), dec!(0)),
        start(JOINT, dec!(0), dec!(0)),
    ];
    let years = run(&book, &starts, plan(dec!(5000), dec!(0), 3));
    assert_eq!(years[3].value_eur, dec!(180000));
    assert_eq!(years[3].tax_eur, dec!(0));
}

#[test]
fn a_loss_costs_no_tax_and_nonsense_is_refused() {
    let book = Book::new();
    let starts = [start(SOLO, dec!(50000), dec!(20000))];
    let years = run(&book, &starts, plan(dec!(0), dec!(-0.5), 3));
    assert_eq!(years[3].value_eur, dec!(6250));
    assert_eq!(years[3].tax_eur, dec!(0));
    for bad in [
        plan(dec!(0), dec!(-1), 1),
        plan(dec!(0), dec!(0.1), 61),
        plan(dec!(-1), dec!(0), 1),
    ] {
        assert!(project(&book.0, &[], &starts, &bad, date("2026-12-22")).is_err());
    }
}
