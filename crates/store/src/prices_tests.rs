use std::cell::RefCell;

use rust_decimal_macros::dec;

use super::*;

fn chart(price: &str, currency: &str) -> String {
    format!(
        r#"{{"chart":{{"result":[{{"meta":{{"currency":"{currency}","symbol":"X",
            "regularMarketPrice":{price},"regularMarketTime":1782900000}}}}],"error":null}}}}"#
    )
}

fn instrument(id: i64, ticker: Option<&str>) -> Instrument {
    Instrument {
        id,
        isin: format!("XX{id}"),
        ticker: ticker.map(str::to_owned),
        name: "Test".into(),
        category: String::new(),
        ter_pct: None,
        holds_bonds: false,
        exchange_tax: None,
        close_2025: None,
    }
}

#[test]
fn prices_are_parsed_exactly() {
    let market = parse_chart(&chart("110.123456789012345", "EUR")).unwrap();
    assert_eq!(market.price, dec!(110.123456789012345));
    assert_eq!(market.currency, "EUR");
    assert_eq!(market.at, DateTime::from_timestamp(1782900000, 0).unwrap());
}

#[test]
fn missing_data_is_an_error() {
    for body in [
        "",
        "<html>",
        r#"{"chart":{"result":null,"error":{"code":"Not Found"}}}"#,
        r#"{"chart":{"result":[]}}"#,
        r#"{"chart":{"result":[{"meta":{"currency":"EUR","regularMarketTime":1}}]}}"#,
        r#"{"chart":{"result":[{"meta":{"currency":"EUR","regularMarketPrice":1}}]}}"#,
        r#"{"chart":{"result":[{"meta":{"regularMarketPrice":1,"regularMarketTime":1}}]}}"#,
    ] {
        assert!(parse_chart(body).is_err(), "{body}");
    }
    assert!(parse_chart(&chart("0", "EUR")).is_err());
}

#[test]
fn a_refresh_converts_dollars_and_keeps_going_after_failures() {
    let instruments = [
        instrument(1, Some("EUR.AS")),
        instrument(2, None),
        instrument(3, Some("DOWN")),
        instrument(4, Some("USD1")),
        instrument(5, Some("CHF.SW")),
        instrument(6, Some("USD2")),
    ];
    let asked = RefCell::new(Vec::new());
    let result = refresh(&instruments, |ticker| {
        asked.borrow_mut().push(ticker.to_owned());
        match ticker {
            "EUR.AS" => Ok(chart("10.00005", "EUR")),
            "USD1" => Ok(chart("50", "USD")),
            "USD2" => Ok(chart("100", "USD")),
            "CHF.SW" => Ok(chart("1", "CHF")),
            "EURUSD=X" => Ok(chart("1.25", "USD")),
            _ => Err("timeout".into()),
        }
    });
    let prices: Vec<_> = result
        .quotes
        .iter()
        .map(|q| (q.instrument_id, q.price_eur))
        .collect();
    assert_eq!(prices, [(1, dec!(10.0001)), (4, dec!(40)), (6, dec!(80))]);
    assert!(result.quotes.iter().all(|q| q.source == "yahoo"));
    let failures: Vec<_> = result
        .failures
        .iter()
        .map(|f| format!("{}: {}", f.ticker, f.error))
        .collect();
    assert_eq!(
        failures,
        ["DOWN: timeout", "CHF.SW: unsupported currency CHF"]
    );
    let rate_requests = asked.borrow().iter().filter(|t| *t == "EURUSD=X").count();
    assert_eq!(rate_requests, 1);
}

#[test]
fn pounds_and_pence_share_one_rate() {
    let instruments = [
        instrument(1, Some("PENCE.L")),
        instrument(2, Some("POUND.L")),
    ];
    let asked = RefCell::new(Vec::new());
    let result = refresh(&instruments, |ticker| {
        asked.borrow_mut().push(ticker.to_owned());
        Ok(match ticker {
            "EURGBP=X" => chart_with_closes("GBP", "[0.8,null,0.75]"),
            "PENCE.L" => chart_with_closes("GBp", "[400,800,1200]"),
            _ => chart_with_closes("GBP", "[4,8,12]"),
        })
    });
    assert!(result.failures.is_empty());
    let prices = |id| -> Vec<_> {
        let closes = result.closes.iter().filter(|c| c.instrument_id == id);
        closes.map(|c| c.price_eur).collect()
    };
    // 6 January has no rate and takes the one of the 5th
    assert_eq!(prices(1), [dec!(5), dec!(10), dec!(16)]);
    assert_eq!(prices(1), prices(2));
    // both charts put the current price at 12: pence for one, pounds for the other
    let current: Vec<_> = result.quotes.iter().map(|q| q.price_eur).collect();
    assert_eq!(current, [dec!(0.01), dec!(1)]);
    assert_eq!(*asked.borrow(), ["PENCE.L", "EURGBP=X", "POUND.L"]);
}

#[test]
fn a_missing_rate_fails_only_dollar_prices() {
    let instruments = [
        instrument(1, Some("A")),
        instrument(2, Some("B")),
        instrument(3, Some("C")),
    ];
    let result = refresh(&instruments, |ticker| match ticker {
        "A" | "B" => Ok(chart("50", "USD")),
        "C" => Ok(chart("7", "EUR")),
        _ => Err("HTTP 404".into()),
    });
    assert_eq!(result.quotes.len(), 1);
    assert_eq!(result.failures.len(), 2);
}

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

/// Closes for 5, 6 and 7 January 2026; Yahoo gives the time the exchange opened.
fn chart_with_closes(currency: &str, closes: &str) -> String {
    format!(
        r#"{{"chart":{{"result":[{{"meta":{{"currency":"{currency}","gmtoffset":3600,
            "regularMarketPrice":12,"regularMarketTime":1767776400}},
            "timestamp":[1767600000,1767686400,1767776400],
            "indicators":{{"quote":[{{"close":{closes}}}]}}}}]}}}}"#
    )
}

#[test]
fn closes_get_the_date_of_the_exchange() {
    let market = parse_chart(&chart_with_closes("EUR", "[10.5,null,12]")).unwrap();
    let expected = [
        (day("2026-01-05"), dec!(10.5)),
        (day("2026-01-07"), dec!(12)),
    ];
    assert_eq!(market.closes, Closes::from(expected));

    // midnight in London during summer time is still the day before in UTC
    let summer = r#"{"chart":{"result":[{"meta":{"currency":"USD","gmtoffset":3600,
        "regularMarketPrice":1.1,"regularMarketTime":1782860400},
        "timestamp":[1782860400],"indicators":{"quote":[{"close":[1.1]}]}}]}}"#;
    let market = parse_chart(summer).unwrap();
    assert_eq!(market.closes.keys().next(), Some(&day("2026-07-01")));
}

#[test]
fn dollar_closes_use_the_rate_of_their_own_day() {
    let result = refresh(&[instrument(1, Some("USD1"))], |ticker| {
        Ok(match ticker {
            "EURUSD=X" => chart_with_closes("USD", "[1.25,null,1.2]"),
            _ => chart_with_closes("USD", "[10,20,24]"),
        })
    });
    let closes: Vec<_> = result.closes.iter().map(|c| c.price_eur).collect();
    // 6 January has no rate and takes the one of the 5th
    assert_eq!(closes, [dec!(8), dec!(16), dec!(20)]);
}

#[test]
fn urls_hold_the_encoded_ticker_and_the_period() {
    let now = DateTime::from_timestamp(1782900000, 0).unwrap();
    assert_eq!(
        chart_url("EURUSD=X", day("2026-01-08"), now),
        "https://query1.finance.yahoo.com/v8/finance/chart/EURUSD%3DX?period1=1767225600&period2=1782900000&interval=1d&events=split"
    );
    assert!(chart_url("a/b?", day("2026-01-08"), now).contains("/a%2Fb%3F?"));
}

#[test]
fn splits_come_with_the_closes() {
    let split = |at: i64, new: &str, old: &str| {
        format!(r#""{at}":{{"date":{at},"numerator":{new},"denominator":{old},"splitRatio":"x"}}"#)
    };
    // the second one is not a split at all
    let events = [
        split(1767776400, "4.0", "1.0"),
        split(1767600000, "1", "1"),
        split(1767686400, "1", "10"),
    ]
    .join(",");
    let body = chart_with_closes("EUR", "[10,10,10]").replace(
        r#""indicators""#,
        &format!(r#""events":{{"splits":{{{events}}}}},"indicators""#),
    );
    let result = refresh(&[instrument(7, Some("A"))], |_| Ok(body.clone()));
    let split = |date: &str, new_units, old_units| Split {
        instrument_id: 7,
        date: day(date),
        new_units,
        old_units,
    };
    assert_eq!(
        result.splits,
        [
            split("2026-01-06", dec!(1), dec!(10)),
            split("2026-01-07", dec!(4), dec!(1))
        ]
    );
}
