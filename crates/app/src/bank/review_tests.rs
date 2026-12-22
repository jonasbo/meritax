use super::*;
use crate::bank::sheet;
use crate::view::fixtures::{self, day};

const HEAD: &str =
    "Datum;Type;ISIN;Naam;Aantal;Koers;Munt;Wisselkoers;Kosten;Beurstaks;Netto;Referentie\n";

fn run_with(text: &str, change: impl FnOnce(&mut Mapping, &mut Decisions)) -> Review {
    let sheet = sheet::parse(text.as_bytes().to_vec()).unwrap();
    let mut mapping = Mapping::guess(&sheet);
    let mut decisions = Decisions {
        account: Some(1),
        ..Decisions::default()
    };
    change(&mut mapping, &mut decisions);
    let (portfolio, _) = fixtures::data();
    let rates = |date| (date == day(2026, 4, 7)).then_some(dec!(1.25));
    review(
        &sheet,
        &mapping,
        &decisions,
        &portfolio,
        &rates,
        day(2026, 12, 22),
    )
}

fn run(rows: &str) -> Review {
    run_with(&format!("{HEAD}{rows}"), |_, _| {})
}

fn only(review: &Review) -> &Row {
    assert_eq!(review.rows.len(), 1, "{review:?}");
    &review.rows[0]
}

const PLAIN: &str = "05/03/2026;Koop;XX0000000001;Demo;10;104,50;EUR;;2,00;1,25;1048,25;R-1\n";

#[test]
fn reads_a_purchase() {
    let review = run(PLAIN);
    let row = only(&review);
    assert_eq!((row.status, row.included, row.line), (Status::New, true, 2));
    let trade = &review.trades[0];
    assert_eq!(trade.trade_date, day(2026, 3, 5));
    assert_eq!((trade.quantity, trade.price), (dec!(10), dec!(104.5)));
    assert_eq!(trade.fees_eur, Some(dec!(3.25)));
    assert_eq!(trade.net_eur, Some(dec!(1048.25)));
    assert_eq!(trade.reference.as_deref(), Some("R-1"));
    assert_eq!((trade.account_id, trade.instrument_id), (1, 1));
    assert_eq!(review.problem, None);
}

#[test]
fn other_rows_are_counted_not_dropped_in_silence() {
    let review = run(&format!(
        "{PLAIN}06/03/2026;Dividend;XX0000000001;Demo;;;EUR;;;;5;\n\
         07/03/2026;Dividend;XX0000000001;Demo;;;EUR;;;;5;\n"
    ));
    assert_eq!(review.other, [("Dividend".to_string(), 2)]);
    assert_eq!(review.trades.len(), 1);
}

#[test]
fn fees_follow_from_the_net_amount() {
    let buy = run("05/03/2026;Koop;XX0000000001;;10;100,00;EUR;;;;1003,20;\n");
    assert_eq!(buy.trades[0].fees_eur, Some(dec!(3.2)));
    let sale = run("05/07/2026;Verkoop;XX0000000001;;2;100,00;EUR;;;;197,00;\n");
    assert_eq!(sale.trades[0].fees_eur, Some(dec!(3)));
    // the gross amount says nothing about fees
    let gross = run("05/03/2026;Koop;XX0000000001;;10;100,00;EUR;;;;1000,00;\n");
    assert_eq!(gross.trades[0].fees_eur, None);
    let gross = run("05/03/2026;Koop;XX0000000001;;10;100,00;EUR;;3;;1000,00;\n");
    assert_eq!(gross.trades[0].net_eur, Some(dec!(1003)));
}

#[test]
fn a_wrong_amount_is_held_back() {
    let review = run("05/03/2026;Koop;XX0000000001;;10;1,045;EUR;;;;1045,00;\n");
    let row = only(&review);
    assert_eq!((row.status, row.included), (Status::Doubtful, false));
    assert!(row.note.contains("aantal × prijs"), "{}", row.note);
    assert!(review.trades.is_empty());
}

#[test]
fn a_row_can_be_switched_on_and_off() {
    let review = run_with(&format!("{HEAD}{PLAIN}"), |_, d| {
        d.rows.insert(2, false);
    });
    assert!(review.trades.is_empty());
    let odd = "05/03/2026;Koop;XX0000000001;;10;1,045;EUR;;;;1045,00;\n";
    let review = run_with(&format!("{HEAD}{odd}"), |_, d| {
        d.rows.insert(2, true);
    });
    assert_eq!(review.trades.len(), 1);
}

#[test]
fn recorded_trades_are_recognised_once_each() {
    // the portfolio holds one purchase of 5 on 03/02/2026
    let row = "03/02/2026;Koop;XX0000000001;;5;110,00;EUR;;;;;\n";
    let review = run(&format!("{row}{row}"));
    let statuses: Vec<_> = review.rows.iter().map(|r| r.status).collect();
    assert_eq!(statuses, [Status::Known, Status::New]);
    assert_eq!(review.trades.len(), 1);
}

#[test]
fn a_known_reference_with_other_units_is_doubtful() {
    let review = run("09/09/2026;Koop;XX0000000001;;7;110,00;EUR;;;;;demo\n");
    assert_eq!(only(&review).status, Status::Doubtful);
}

#[test]
fn old_purchases_may_be_in_the_opening_position() {
    let review = run("03/02/2025;Koop;XX0000000001;;5;90,00;EUR;;;;;\n");
    let row = only(&review);
    assert_eq!((row.status, row.included), (Status::Doubtful, false));
    assert!(row.note.contains("beginpositie"));
}

#[test]
fn an_unknown_security_waits_for_a_choice() {
    let row = "05/03/2026;Koop;XX0000000099;Demo Nieuw;10;10,00;EUR;;;;;\n";
    let review = run(row);
    assert_eq!(only(&review).status, Status::Unmatched);
    assert_eq!(review.unknown[0].name, "Demo Nieuw");
    assert!(review.trades.is_empty());

    let text = format!("{HEAD}{row}");
    let added = run_with(&text, |_, d| {
        d.securities.insert("XX0000000099".into(), Choice::Add);
    });
    assert_eq!(added.instruments[0].isin, "XX0000000099");
    assert_eq!(added.trades[0].instrument_id, added.instruments[0].id);
    assert_eq!(added.problem, None);

    let linked = run_with(&text, |_, d| {
        d.securities
            .insert("XX0000000099".into(), Choice::Existing(2));
    });
    assert_eq!(linked.trades[0].instrument_id, 2);
    assert!(linked.instruments.is_empty());
}

#[test]
fn matches_a_name_or_ticker_without_an_isin() {
    for name in ["demo world", "DEMO1"] {
        let review = run(&format!("05/03/2026;Koop;;{name};10;104,50;EUR;;;;;\n"));
        assert_eq!(review.trades[0].instrument_id, 1, "{name}");
    }
}

#[test]
fn signs_tell_purchases_from_sales() {
    let head = "Datum;ISIN;Aantal;Koers;Netto\n";
    let sides = |rows: &str| -> Vec<Side> {
        let review = run_with(&format!("{head}{rows}"), |_, _| {});
        review
            .rows
            .iter()
            .map(|r| r.trade.as_ref().unwrap().side)
            .collect()
    };
    let signed = "05/03/2026;XX0000000001;10;104,50;\n06/04/2026;XX0000000001;-2;104,50;\n";
    assert_eq!(sides(signed), [Side::Buy, Side::Sell]);
    let paid = "05/03/2026;XX0000000001;10;104,50;-1045\n06/04/2026;XX0000000001;2;104,50;209\n";
    assert_eq!(sides(paid), [Side::Buy, Side::Sell]);

    let unsigned = format!("{head}05/03/2026;XX0000000001;10;104,50;1045\n");
    let review = run_with(&unsigned, |_, _| {});
    assert_eq!(only(&review).status, Status::Unreadable);
    let review = run_with(&unsigned, |m, _| m.set(Part::Side, 1));
    assert_eq!(review.trades[0].side, Side::Buy);
}

#[test]
fn dollars_keep_their_rate_the_right_way_round() {
    let rate = |rate: &str| {
        let row = format!("05/03/2026;Koop;XX0000000001;;10;50,00;USD;{rate};;;;\n");
        run(&row)
    };
    assert_eq!(rate("1,25").trades[0].fx_rate, Some(dec!(1.25)));
    let turned = rate("0,8");
    assert_eq!(turned.trades[0].fx_rate, Some(dec!(1.25)));
    assert!(only(&turned).note.contains("omgekeerd"));
    let without = rate("");
    assert!(without.problem.unwrap().contains("Wisselkoers"));
    let net = run("05/03/2026;Koop;XX0000000001;;10;50,00;USD;;;;500,00;\n");
    assert!(only(&net).note.contains("USD"));
}

#[test]
fn unreadable_rows_say_why() {
    for (row, word) in [
        ("99/99/2026;Koop;XX0000000001;;1;1,00;EUR;;;;;\n", "datum"),
        ("05/03/2026;Koop;XX0000000001;;;1,00;EUR;;;;;\n", "Aantal"),
        ("05/03/2026;Koop;XX0000000001;;1;1,00;GBP;;;;;\n", "GBP"),
        ("05/03/2026;Koop;FOUT;;1;1,00;EUR;;;;;\n", "ISIN"),
        ("05/03/2026;Koop;;;1;1,00;EUR;;;;;\n", "ISIN"),
        (
            "05/03/2026;Koop;XX0000000001;;1;1.234;EUR;;;;;\n",
            "decimaalteken",
        ),
    ] {
        let review = run(row);
        let row = only(&review);
        assert_eq!(row.status, Status::Unreadable, "{word}");
        assert!(row.note.contains(word), "{}", row.note);
    }
}

#[test]
fn selling_more_than_held_blocks_the_import() {
    let review = run("05/07/2026;Verkoop;XX0000000001;;1000;100,00;EUR;;;;;\n");
    let problem = review.problem.unwrap();
    assert!(problem.contains("de verkoop van 05/07/2026"), "{problem}");
}

#[test]
fn asks_for_what_is_missing() {
    let text = "Datum;Aantal;Iets\n05/03/2026;1;x\n";
    let problem = run_with(text, |_, _| {}).problem.unwrap();
    assert!(problem.contains("Prijs per stuk") && problem.contains("ISIN"));
    let problem = run_with(&format!("{HEAD}{PLAIN}"), |_, d| d.account = None).problem;
    assert!(problem.unwrap().contains("rekening"));
}

#[test]
fn the_official_rate_makes_a_dollar_row_complete() {
    let row = |date| format!("{date};Koop;XX0000000001;;10;50,00;USD;;;;;\n");
    let known = run(&row("07/04/2026"));
    assert_eq!(known.problem, None);
    assert!(only(&known).note.contains("ECB: 1,25"));
    // the store looks the rate up itself, so that it can still be corrected
    assert_eq!(known.trades[0].fx_rate, None);
    let unknown = run(&row("08/04/2026"));
    assert!(unknown.problem.unwrap().contains("Wisselkoers"));
}
