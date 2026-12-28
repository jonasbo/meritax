mod common;

use common::*;
use meritax_core::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn prices(points: &[(InstrumentId, &str, Decimal)]) -> Prices {
    let mut prices = Prices::new();
    for (id, day, price) in points {
        prices.entry(*id).or_default().insert(date(day), *price);
    }
    prices
}

fn on<'a>(days: &'a [DayValue], day: &str) -> &'a DayValue {
    days.iter()
        .find(|d| d.date == date(day))
        .expect("day in series")
}

#[test]
fn value_follows_prices_and_invested_follows_trades() {
    let mut book = Book::new();
    book.buy("2026-03-02", dec!(10), dec!(100));
    book.sell("2026-03-05", dec!(4), dec!(120));
    let known = prices(&[
        (FUND, "2026-03-02", dec!(101)),
        (FUND, "2026-03-04", dec!(110)),
    ]);
    let days = growth(&book.0, &known, date("2026-03-06")).unwrap();

    assert_eq!(days.len(), 5);
    assert_eq!(days[0].date, date("2026-03-02"));
    assert_eq!(days[0].value_eur, dec!(1010));
    // no price on the 3rd: the last one still counts, and is recent
    assert_eq!(on(&days, "2026-03-03").value_eur, dec!(1010));
    assert!(!on(&days, "2026-03-03").estimated);
    // the sale price fills in for the missing close
    let sold = on(&days, "2026-03-05");
    assert_eq!(sold.value_eur, dec!(720));
    assert_eq!(sold.flow_eur, dec!(-480));
    assert_eq!(sold.invested_eur, dec!(520));
}

#[test]
fn old_units_start_the_series_at_the_end_of_2025() {
    let mut book = Book::new();
    book.opening(dec!(10), Some(dec!(80)));
    book.buy("2025-06-02", dec!(5), dec!(90));
    let days = growth(&book.0, &Prices::new(), date("2026-01-20")).unwrap();
    assert_eq!(days[0].date, date("2025-12-31"));
    assert_eq!(days[0].value_eur, dec!(1500));
    assert_eq!(days[0].invested_eur, dec!(1250));
    // the 2025 close is recent for a week, and an estimate after that
    assert!(!on(&days, "2026-01-07").estimated);
    assert!(on(&days, "2026-01-08").estimated);
    assert_eq!(on(&days, "2026-01-08").stale_eur, dec!(1500));
}

#[test]
fn returns_ignore_money_added_and_taken_out() {
    let mut book = Book::new();
    book.buy("2026-03-02", dec!(10), dec!(100));
    book.buy("2026-03-03", dec!(90), dec!(110));
    book.sell("2026-03-04", dec!(50), dec!(121));
    let known = prices(&[
        (FUND, "2026-03-02", dec!(100)),
        (FUND, "2026-03-03", dec!(110)),
        (FUND, "2026-03-04", dec!(121)),
        (FUND, "2026-03-05", dec!(60.5)),
    ]);
    let days = growth(&book.0, &known, date("2026-03-05")).unwrap();
    let result = performance(&days);
    assert_eq!(result.returns.len(), 4);
    assert_eq!(result.returns[0], dec!(0));
    // 1000 + 9900 invested on the 3rd became 11000
    assert_eq!(result.returns[1].round_dp(6), dec!(0.009174));
    // from there prices rise 10% and then halve
    let third = (Decimal::ONE + result.returns[1]) * dec!(1.1) - Decimal::ONE;
    assert_eq!(result.returns[2].round_dp(8), third.round_dp(8));
    // value 3025, bought 10900, sold 6050
    assert_eq!(result.gain_eur, dec!(-1825));
}

#[test]
fn an_instrument_without_any_price_is_left_out() {
    let mut book = Book::new();
    book.0.instruments[0].close_2025 = None;
    book.opening(dec!(10), Some(dec!(80)));
    let days = growth(&book.0, &Prices::new(), date("2026-01-02")).unwrap();
    assert!(
        days.iter()
            .all(|d| d.value_eur.is_zero() && d.invested_eur.is_zero())
    );
    let known = prices(&[(FUND, "2026-01-02", dec!(90))]);
    let days = growth(&book.0, &known, date("2026-01-02")).unwrap();
    assert_eq!(days[0].value_eur, dec!(900));
    assert!(days[0].estimated);
    assert!(!days[2].estimated);
}

#[test]
fn a_portfolio_without_holdings_has_no_series() {
    let days = growth(&Book::new().0, &Prices::new(), date("2026-01-02")).unwrap();
    assert!(days.is_empty());
    assert_eq!(performance(&days), Performance::default());
}

#[test]
fn a_position_counts_from_its_purchase() {
    let mut book = Book::new();
    book.buy("2026-03-02", dec!(10), dec!(100));
    book.buy("2026-03-04", dec!(10), dec!(105));
    let known = prices(&[
        (FUND, "2026-03-02", dec!(102)),
        (FUND, "2026-03-04", dec!(110)),
    ]);
    let positions = position_growth(&book.0, &known, date("2026-03-04")).unwrap();
    assert_eq!(positions.len(), 1);
    let days = positions.values().next().unwrap();
    assert_eq!(days[0].date, date("2026-03-01"));
    assert_eq!(days[0].value_eur, dec!(0));
    // on the day of the first purchase: 1020 for 1000
    let first = performance(&days[..2]);
    assert_eq!(first.gain_eur, dec!(20));
    assert_eq!(first.returns[1], dec!(0.02));
    // worth 2200, paid 2050
    assert_eq!(performance(days).gain_eur, dec!(150));
}

#[test]
fn positions_add_up_to_the_portfolio() {
    let mut book = Book::new();
    book.opening(dec!(10), Some(dec!(80)));
    book.buy("2026-01-05", dec!(5), dec!(90));
    // the same fund on another account, bought and partly sold
    let mut other = book.0.trades[0].clone();
    other.id += 100;
    other.account_id += 1;
    let mut sale = other.clone();
    sale.id += 1;
    sale.side = Side::Sell;
    sale.quantity = dec!(2);
    sale.trade_date = date("2026-01-07");
    book.0.trades.extend([other, sale]);
    let known = prices(&[
        (FUND, "2026-01-05", dec!(95)),
        (FUND, "2026-01-08", dec!(97)),
    ]);
    let until = date("2026-01-08");
    let whole = growth(&book.0, &known, until).unwrap();
    let positions = position_growth(&book.0, &known, until).unwrap();
    assert_eq!(positions.len(), 2);
    for day in &whole {
        let values = positions.values().flatten().filter(|d| d.date == day.date);
        let (value, flow) = values.fold((dec!(0), dec!(0)), |(value, flow), d| {
            (value + d.value_eur, flow + d.flow_eur)
        });
        assert_eq!((value, flow), (day.value_eur, day.flow_eur), "{}", day.date);
    }
}
