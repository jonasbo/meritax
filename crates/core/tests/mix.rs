use meritax_core::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn candidate(id: InstrumentId, price: Decimal, parts: &[Decimal]) -> Candidate {
    Candidate {
        instrument_id: id,
        price_eur: price,
        ter_pct: Some(dec!(0.2)),
        parts: parts.to_vec(),
    }
}

/// One candidate per group, all at 10 EUR.
fn pure() -> Vec<Candidate> {
    vec![
        candidate(1, dec!(10), &[dec!(1), dec!(0), dec!(0)]),
        candidate(2, dec!(10), &[dec!(0), dec!(1), dec!(0)]),
        candidate(3, dec!(10), &[dec!(0), dec!(0), dec!(1)]),
    ]
}

const TARGETS: [Decimal; 3] = [dec!(0.6), dec!(0.3), dec!(0.1)];

#[test]
fn a_large_enough_deposit_reaches_the_target() {
    let values = [dec!(700), dec!(200), dec!(0)];
    // group 1 may be 60%, so the total has to grow to 1166.67
    let needed = deposit_for_target(&values, &TARGETS).unwrap();
    assert_eq!(needed.round_dp(2), dec!(266.67));
    let plan = deposit_plan(&values, &TARGETS, &pure(), dec!(1100), 3).unwrap();
    assert_eq!(plan.values, [dec!(1200), dec!(600), dec!(200)]);
    let orders: Vec<_> = plan
        .orders
        .iter()
        .map(|o| (o.instrument_id, o.quantity))
        .collect();
    assert_eq!(orders, [(1, dec!(50)), (2, dec!(40)), (3, dec!(20))]);
    assert_eq!(plan.left_eur, dec!(0));
}

#[test]
fn a_small_deposit_goes_where_the_gap_is() {
    // group 1 is far above its target, so it gets nothing
    let values = [dec!(9000), dec!(900), dec!(100)];
    let plan = deposit_plan(&values, &TARGETS, &pure(), dec!(500), 3).unwrap();
    assert!(plan.orders.iter().all(|o| o.instrument_id != 1));
    assert_eq!(plan.orders[0].instrument_id, 2);
}

#[test]
fn the_number_of_orders_is_limited() {
    let values = [dec!(0); 3];
    let plan = deposit_plan(&values, &TARGETS, &pure(), dec!(1000), 2).unwrap();
    assert_eq!(plan.orders.len(), 2);
    let plan = deposit_plan(&values, &TARGETS, &pure(), dec!(1000), 1).unwrap();
    assert_eq!(plan.orders.len(), 1);
    assert_eq!(plan.orders[0].instrument_id, 1);
}

#[test]
fn one_fund_that_matches_beats_several() {
    let mut candidates = pure();
    candidates.push(candidate(4, dec!(10), &TARGETS));
    let plan = deposit_plan(&[dec!(0); 3], &TARGETS, &candidates, dec!(1000), 3).unwrap();
    assert_eq!(plan.orders.len(), 1);
    assert_eq!(plan.orders[0].instrument_id, 4);
}

#[test]
fn the_cheaper_of_two_equal_funds_wins() {
    let mut candidates = pure();
    let mut cheap = candidates[0].clone();
    cheap.instrument_id = 9;
    cheap.ter_pct = Some(dec!(0.05));
    candidates.push(cheap);
    let targets = [dec!(1), dec!(0), dec!(0)];
    let plan = deposit_plan(&[dec!(0); 3], &targets, &candidates, dec!(100), 3).unwrap();
    assert_eq!(plan.orders.len(), 1);
    assert_eq!(plan.orders[0].instrument_id, 9);
}

#[test]
fn only_whole_units_within_the_deposit() {
    let candidates = [
        candidate(1, dec!(103.37), &[dec!(0.7), dec!(0.3), dec!(0)]),
        candidate(2, dec!(38.9), &[dec!(0), dec!(0), dec!(1)]),
        candidate(3, dec!(5000), &[dec!(0), dec!(1), dec!(0)]),
    ];
    let values = [dec!(500), dec!(300), dec!(20)];
    let plan = deposit_plan(&values, &TARGETS, &candidates, dec!(750), 3).unwrap();
    let spent: Decimal = plan.orders.iter().map(|o| o.amount_eur).sum();
    assert_eq!(spent + plan.left_eur, dec!(750));
    assert!(plan.left_eur >= dec!(0) && plan.left_eur < dec!(38.9));
    for order in &plan.orders {
        assert_eq!(order.quantity, order.quantity.trunc());
        assert_ne!(order.instrument_id, 3);
    }
    let after: Decimal = plan.values.iter().sum();
    assert_eq!(after, dec!(820) + spent);
}

#[test]
fn nothing_affordable_gives_no_plan() {
    assert_eq!(
        deposit_plan(&[dec!(0); 3], &TARGETS, &pure(), dec!(5), 3),
        None
    );
    assert_eq!(
        deposit_plan(&[dec!(0); 3], &TARGETS, &[], dec!(500), 3),
        None
    );
}

#[test]
fn a_group_without_target_can_only_be_sold() {
    let targets = [dec!(1), dec!(0)];
    assert_eq!(deposit_for_target(&[dec!(10), dec!(1)], &targets), None);
    assert_eq!(
        deposit_for_target(&[dec!(10), dec!(0)], &targets),
        Some(dec!(0))
    );
}
