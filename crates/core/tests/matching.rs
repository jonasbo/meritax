mod common;

use common::*;
use meritax_core::*;
use rust_decimal_macros::dec;

#[test]
fn published_fifo_example_with_a_loss_in_another_fund() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(100), dec!(100));
    book.buy("2026-02-05", dec!(100), dec!(120));
    book.buy("2026-03-05", dec!(100), dec!(150));
    book.sell("2026-04-05", dec!(150), dec!(200));
    book.buy("2026-01-05", dec!(100), dec!(90)).instrument_id = OTHER;
    book.sell("2026-05-05", dec!(100), dec!(50)).instrument_id = OTHER;

    let report = book.report(2026);
    let sale = &report.sales[0];
    assert_eq!(sale.proceeds_eur, dec!(30000));
    assert_eq!(
        sale.matches
            .iter()
            .map(|m| m.cost_eur)
            .sum::<rust_decimal::Decimal>(),
        dec!(16000)
    );
    assert_eq!(sale.gain_eur, Some(dec!(14000)));
    assert_eq!(report.sales[1].gain_eur, Some(dec!(-4000)));

    let ann = year_of(&report, ANN, 2026);
    assert_eq!(ann.gains_eur, dec!(14000));
    assert_eq!(ann.losses_eur, dec!(4000));
    assert_eq!(ann.exemption_used, dec!(10000));
    assert_eq!(ann.taxable_eur, dec!(0));
    assert_eq!(ann.tax_eur, dec!(0));

    let position = &report.positions[0];
    assert_eq!(position.quantity, dec!(150));
    assert_eq!(position.tax_cost_eur, Some(dec!(21000)));
    assert_eq!(position.purchase_cost_eur, Some(dec!(21000)));
}

#[test]
fn sale_spanning_old_and_new_lots() {
    let mut book = Book::new();
    book.buy("2025-06-01", dec!(10), dec!(80));
    book.buy("2026-02-01", dec!(10), dec!(110));
    book.sell("2027-01-10", dec!(15), dec!(130));

    let report = book.report(2027);
    let matches = &report.sales[0].matches;
    assert_eq!(matches[0].basis, CostBasis::Close2025);
    assert_eq!(matches[0].cost_eur, dec!(1000));
    assert_eq!(matches[0].proceeds_eur, dec!(1300));
    assert_eq!(matches[1].basis, CostBasis::Purchase);
    assert_eq!(matches[1].cost_eur, dec!(550));
    assert_eq!(matches[1].acquired, Some(date("2026-02-01")));
    assert_eq!(report.sales[0].gain_eur, Some(dec!(400)));
}

#[test]
fn proceeds_parts_add_up_exactly() {
    let mut book = Book::new();
    for _ in 0..3 {
        book.buy("2026-02-01", dec!(1), dec!(10));
    }
    let sale = book.sell("2026-03-01", dec!(3), dec!(10));
    sale.currency = Currency::Usd;
    sale.fx_rate = Some(dec!(0.9));

    let sale = &book.report(2026).sales[0];
    let parts: rust_decimal::Decimal = sale.matches.iter().map(|m| m.proceeds_eur).sum();
    assert_eq!(parts, sale.proceeds_eur);
}

#[test]
fn sales_before_2026_consume_units_without_a_result() {
    let mut book = Book::new();
    book.opening(dec!(5), None);
    book.buy("2025-01-01", dec!(5), dec!(90));
    book.sell("2025-02-01", dec!(7), dec!(95));

    let report = book.report(2026);
    assert!(report.sales.is_empty());
    assert_eq!(report.positions[0].quantity, dec!(3));
    assert_eq!(report.positions[0].purchase_cost_eur, Some(dec!(270)));
}

#[test]
fn fifo_is_separate_per_account() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(10), dec!(50));
    book.buy("2026-02-05", dec!(10), dec!(70)).account_id = JOINT;
    book.sell("2026-03-05", dec!(10), dec!(80)).account_id = JOINT;

    let report = book.report(2026);
    assert_eq!(report.sales[0].gain_eur, Some(dec!(100)));
    assert_eq!(report.positions.len(), 1);
    assert_eq!(report.positions[0].account_id, SOLO);

    book.sell("2026-04-05", dec!(1), dec!(80)).account_id = JOINT;
    assert_eq!(calculate(&book.0, 2026), Err(EngineError::Oversold(4)));
}

#[test]
fn same_day_buy_comes_before_sell_and_later_buys_do_not_count() {
    let mut book = Book::new();
    book.sell("2026-03-01", dec!(5), dec!(12));
    book.buy("2026-03-01", dec!(5), dec!(10));
    assert_eq!(book.report(2026).sales[0].gain_eur, Some(dec!(10)));

    book.0.trades[1].trade_date = date("2026-03-02");
    assert_eq!(calculate(&book.0, 2026), Err(EngineError::Oversold(1)));
}

#[test]
fn fees_do_not_change_the_gain() {
    let mut book = Book::new();
    let buy = book.buy("2026-01-05", dec!(10), dec!(100));
    buy.fees_eur = Some(dec!(12));
    buy.net_eur = Some(dec!(1012));
    let sale = book.sell("2026-02-05", dec!(10), dec!(150));
    sale.fees_eur = Some(dec!(15));
    sale.net_eur = Some(dec!(1485));

    assert_eq!(book.report(2026).sales[0].gain_eur, Some(dec!(500)));
}

#[test]
fn dollars_with_a_rate() {
    let mut book = Book::new();
    let buy = book.buy("2026-01-05", dec!(10), dec!(110));
    buy.currency = Currency::Usd;
    buy.fx_rate = Some(dec!(1.1));
    let sale = book.sell("2026-02-05", dec!(10), dec!(150));
    sale.currency = Currency::Usd;
    sale.fx_rate = Some(dec!(1.25));

    let sale = &book.report(2026).sales[0];
    assert_eq!(sale.proceeds_eur, dec!(1200));
    assert_eq!(sale.gain_eur, Some(dec!(200)));
    assert!(!sale.estimated);
}

#[test]
fn dollars_without_a_rate_are_estimated_from_the_net_amount() {
    let mut book = Book::new();
    let buy = book.buy("2026-01-05", dec!(10), dec!(110));
    buy.currency = Currency::Usd;
    buy.net_eur = Some(dec!(1010));
    buy.fees_eur = Some(dec!(10));
    let report = book.report(2026);
    assert!(report.positions[0].estimated);
    assert_eq!(report.positions[0].tax_cost_eur, Some(dec!(1000)));

    let sale = book.sell("2026-02-05", dec!(10), dec!(150));
    sale.currency = Currency::Usd;
    sale.net_eur = Some(dec!(1190));
    sale.fees_eur = Some(dec!(10));
    let sale = &book.report(2026).sales[0];
    assert_eq!(sale.proceeds_eur, dec!(1200));
    assert_eq!(sale.gain_eur, Some(dec!(200)));
    assert!(sale.estimated);

    book.0.trades[1].net_eur = None;
    assert_eq!(calculate(&book.0, 2026), Err(EngineError::MissingRate(2)));
    book.0.trades[0].net_eur = None;
    assert_eq!(calculate(&book.0, 2026), Err(EngineError::MissingRate(1)));
}

#[test]
fn missing_close_only_fails_a_taxable_sale() {
    let mut book = Book::new();
    book.0.instruments[0].close_2025 = None;
    book.opening(dec!(5), Some(dec!(90)));
    let report = book.report(2026);
    assert_eq!(report.positions[0].tax_cost_eur, None);
    assert_eq!(report.positions[0].purchase_cost_eur, Some(dec!(450)));

    book.sell("2026-02-05", dec!(1), dec!(150));
    assert_eq!(
        calculate(&book.0, 2026),
        Err(EngineError::MissingClose2025("XX0000000001".into()))
    );
}
