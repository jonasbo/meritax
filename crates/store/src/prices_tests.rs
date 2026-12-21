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
        instrument(5, Some("GBP.L")),
        instrument(6, Some("USD2")),
    ];
    let asked = RefCell::new(Vec::new());
    let result = refresh(&instruments, |ticker| {
        asked.borrow_mut().push(ticker.to_owned());
        match ticker {
            "EUR.AS" => Ok(chart("10.00005", "EUR")),
            "USD1" => Ok(chart("50", "USD")),
            "USD2" => Ok(chart("100", "USD")),
            "GBP.L" => Ok(chart("1", "GBp")),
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
    assert_eq!(result.usd_per_eur, Some(dec!(1.25)));
    let failures: Vec<_> = result
        .failures
        .iter()
        .map(|f| format!("{}: {}", f.ticker, f.error))
        .collect();
    assert_eq!(
        failures,
        ["DOWN: timeout", "GBP.L: unsupported currency GBp"]
    );
    let rate_requests = asked.borrow().iter().filter(|t| *t == "EURUSD=X").count();
    assert_eq!(rate_requests, 1);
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
    assert_eq!(result.usd_per_eur, None);
}

#[test]
fn tickers_are_url_encoded() {
    assert_eq!(
        chart_url("EURUSD=X"),
        "https://query1.finance.yahoo.com/v8/finance/chart/EURUSD%3DX?range=1d&interval=1d"
    );
    assert!(chart_url("a/b?").contains("/a%2Fb%3F?"));
}
