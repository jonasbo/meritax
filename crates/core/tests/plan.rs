mod common;

use common::*;
use meritax_core::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn free(prices: &[(InstrumentId, Decimal)]) -> PlanInput {
    PlanInput {
        date: date("2026-12-22"),
        prices_eur: prices.iter().copied().collect(),
        broker_fee_eur: dec!(0),
        spread: dec!(0),
        margin: dec!(0),
    }
}

/// Executes the plan: what the owners pay this year.
fn tax_after(book: &Book, plan: &Plan) -> Decimal {
    let mut after = book.0.clone();
    for (side, order) in plan
        .orders
        .iter()
        .flat_map(|o| [(Side::Sell, o), (Side::Buy, o)])
    {
        let id = after.trades.len() as TradeId + 1;
        let mut t = trade(id, side, "2026-12-22", order.quantity, order.price_eur);
        t.account_id = order.account_id;
        t.instrument_id = order.instrument_id;
        after.trades.push(t);
    }
    let report = calculate(&after, 2026).expect("planned trades");
    let net = |report: &Report| -> Decimal {
        report
            .years
            .iter()
            .map(|y| y.gains_eur - y.losses_eur)
            .sum()
    };
    let before = calculate(&book.0, 2026).expect("trades so far");
    let gain = net(&report) - net(&before);
    assert_eq!(gain.round_dp(8), plan.gain_eur.round_dp(8));
    report.years.iter().map(|y| y.tax_eur).sum()
}

#[test]
fn fills_the_exemption_and_not_more() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(1000), dec!(100));
    let plan = plan_year_end(&book.0, &free(&[(FUND, dec!(130))])).unwrap();
    assert_eq!(plan.orders[0].quantity, dec!(333));
    assert_eq!(plan.gain_eur, dec!(9990));
    assert_eq!(tax_after(&book, &plan), dec!(0));
    // 333 × 130 × 0.12%, rounded, twice
    assert_eq!(plan.cost_eur, dec!(103.90));
    // the 1000 that would have moved to 2027, at 10%
    assert_eq!(plan.lost_carry_eur, dec!(100));
    assert_eq!(plan.saving_eur, dec!(999));
    assert_eq!(plan.net_eur(), dec!(795.10));
    assert_eq!(plan.break_even(), Some(dec!(103.90) / dec!(899)));
}

#[test]
fn earlier_gains_and_losses_change_the_room() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(1000), dec!(100));
    book.sell("2026-02-05", dec!(100), dec!(140));
    let plan = plan_year_end(&book.0, &free(&[(FUND, dec!(200))])).unwrap();
    assert_eq!(plan.owners[0].room_eur, dec!(6000));
    assert_eq!(plan.gain_eur, dec!(6000));
    // the first sale had already used it up
    assert_eq!(plan.lost_carry_eur, dec!(0));

    let mut book = Book::new();
    book.buy("2026-01-05", dec!(1000), dec!(100));
    book.sell("2026-02-05", dec!(100), dec!(80));
    let plan = plan_year_end(&book.0, &free(&[(FUND, dec!(200))])).unwrap();
    assert_eq!(plan.gain_eur, dec!(12000));
    assert_eq!(tax_after(&book, &plan), dec!(0));
}

#[test]
fn a_joint_account_uses_both_exemptions() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(1000), dec!(100)).account_id = JOINT;
    book.sell("2026-02-05", dec!(100), dec!(140)).account_id = JOINT;
    book.buy("2026-01-05", dec!(1000), dec!(100));
    let plan = plan_year_end(&book.0, &free(&[(FUND, dec!(200))])).unwrap();
    // each owner had 2000 of gains, and the joint account must come first to reach both
    for owner in &plan.owners {
        assert_eq!((owner.room_eur, owner.gain_eur), (dec!(8000), dec!(8000)));
    }
    assert_eq!(tax_after(&book, &plan), dec!(0));
}

#[test]
fn oldest_units_first_even_when_they_lose() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(10), dec!(200));
    book.buy("2026-02-05", dec!(500), dec!(100));
    let plan = plan_year_end(&book.0, &free(&[(FUND, dec!(150))])).unwrap();
    // 10 units lose 500, then 210 units gain 10500
    assert_eq!(plan.orders[0].quantity, dec!(220));
    assert_eq!(plan.gain_eur, dec!(10000));
    assert_eq!(tax_after(&book, &plan), dec!(0));
}

#[test]
fn takes_the_cheapest_gain_first() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(1000), dec!(100));
    book.buy("2026-01-05", dec!(1000), dec!(100)).instrument_id = OTHER;
    // twice the gain per unit for OTHER, but at eleven times the tax rate
    book.0.instruments[1].exchange_tax = Some(ExchangeTax::High);
    let plan = plan_year_end(&book.0, &free(&[(FUND, dec!(150)), (OTHER, dec!(200))])).unwrap();
    assert_eq!(plan.orders.len(), 1);
    assert_eq!(plan.orders[0].instrument_id, FUND);
    assert_eq!(plan.skipped[0].reason, SkipReason::NoRoom);
}

#[test]
fn the_margin_keeps_a_rise_free_of_tax() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(1000), dec!(100));
    let mut input = free(&[(FUND, dec!(130))]);
    input.margin = dec!(0.02);
    let mut plan = plan_year_end(&book.0, &input).unwrap();
    assert_eq!(plan.orders[0].quantity, dec!(306));
    plan.orders[0].price_eur = dec!(132.6);
    plan.gain_eur = dec!(306) * dec!(32.6);
    assert_eq!(tax_after(&book, &plan), dec!(0));
}

#[test]
fn small_gains_are_not_worth_it() {
    let mut book = Book::new();
    // 900 of gain only moves an exemption that would have been carried over anyway
    book.buy("2026-01-05", dec!(90), dec!(100));
    let plan = plan_year_end(&book.0, &free(&[(FUND, dec!(110))])).unwrap();
    assert!(plan.orders.is_empty());
    assert_eq!(plan.skipped[0].reason, SkipReason::TooCostly);
    assert_eq!(plan.break_even(), None);
    assert_eq!(plan.net_eur(), dec!(0));

    // fixed costs above the saving
    let mut input = free(&[(FUND, dec!(150))]);
    input.broker_fee_eur = dec!(300);
    let plan = plan_year_end(&book.0, &input).unwrap();
    assert_eq!(plan.skipped[0].reason, SkipReason::TooCostly);
}

#[test]
fn explains_what_it_leaves_out() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(100), dec!(100));
    let reason = |book: &Book, prices: &[(InstrumentId, Decimal)]| {
        plan_year_end(&book.0, &free(prices)).unwrap().skipped[0].reason
    };
    assert_eq!(reason(&book, &[]), SkipReason::NoPrice);
    assert_eq!(reason(&book, &[(FUND, dec!(90))]), SkipReason::NoGain);
    book.0.instruments[0].holds_bonds = true;
    assert_eq!(reason(&book, &[(FUND, dec!(200))]), SkipReason::HoldsBonds);

    let mut old = Book::new();
    old.buy("2025-01-05", dec!(100), dec!(50));
    old.0.instruments[0].close_2025 = None;
    assert_eq!(reason(&old, &[(FUND, dec!(200))]), SkipReason::NoClose2025);
}

#[test]
fn rejects_dates_it_cannot_plan() {
    let mut book = Book::new();
    book.buy("2026-12-23", dec!(1), dec!(100));
    assert!(plan_year_end(&book.0, &free(&[])).is_err());
    let mut input = free(&[]);
    input.date = date("2025-12-22");
    assert!(plan_year_end(&Book::new().0, &input).is_err());
}

#[test]
fn whole_units_only_and_never_more_than_held() {
    let mut book = Book::new();
    book.buy("2026-01-05", dec!(10.5), dec!(100));
    book.buy("2026-02-05", dec!(10.25), dec!(110));
    let plan = plan_year_end(&book.0, &free(&[(FUND, dec!(900))])).unwrap();
    let order = &plan.orders[0];
    assert!(order.quantity.fract().is_zero() && order.quantity <= order.held);
    assert_eq!(tax_after(&book, &plan), dec!(0));
}

#[test]
fn guesses_the_stock_exchange_tax() {
    let guess = |name: &str| {
        let mut fund = instrument(FUND);
        fund.name = name.into();
        fund.exchange_tax_or_guess()
    };
    assert_eq!(guess("Demo Physical Gold ETC"), (ExchangeTax::Middle, true));
    assert_eq!(guess("Demo Silver"), (ExchangeTax::Middle, true));
    assert_eq!(guess("Demo Gold Miners"), (ExchangeTax::Low, true));
    assert_eq!(guess("Demo Goldman World"), (ExchangeTax::Low, true));
    let mut fund = instrument(FUND);
    fund.exchange_tax = Some(ExchangeTax::High);
    assert_eq!(fund.exchange_tax_or_guess(), (ExchangeTax::High, false));
    assert_eq!(ExchangeTax::Low.on(dec!(1000)), dec!(1.20));
    assert_eq!(ExchangeTax::Middle.on(dec!(1000000)), dec!(1600));
}

/// Whatever the portfolio, executing the plan costs no tax and never looks like a loss.
#[test]
fn invented_portfolios_stay_free_of_tax() {
    let mut seed = 42_u32;
    let mut next = |below: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        Decimal::from((seed >> 16) % below + 1)
    };
    let mut planned = 0;
    for _ in 0..300 {
        let mut book = Book::new();
        for (account, fund) in [(SOLO, FUND), (JOINT, FUND), (SOLO, OTHER), (JOINT, OTHER)] {
            for day in ["2024-05-06", "2026-03-04", "2026-05-06"] {
                let bought = book.buy(day, next(300) / dec!(4), next(250));
                bought.account_id = account;
                bought.instrument_id = fund;
            }
        }
        let mut input = free(&[(FUND, next(400)), (OTHER, next(400))]);
        input.broker_fee_eur = next(10);
        input.spread = dec!(0.001);
        let plan = plan_year_end(&book.0, &input).unwrap();
        assert_eq!(tax_after(&book, &plan), dec!(0));
        assert!(plan.net_eur() >= dec!(0));
        planned += usize::from(!plan.orders.is_empty());
    }
    assert!(planned > 100);
}
