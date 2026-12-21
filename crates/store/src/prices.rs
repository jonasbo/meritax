use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{DateTime, Days, NaiveDate, NaiveTime, Utc};
use meritax_core::{Instrument, InstrumentId};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::Deserialize;
use thiserror::Error;

use crate::num::Num;
use crate::{Quote, Result};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PriceRefresh {
    pub quotes: Vec<Quote>,
    /// Daily closing prices since the requested date.
    pub closes: Vec<Close>,
    /// USD per EUR, if a price needed it.
    pub usd_per_eur: Option<Decimal>,
    /// One entry per instrument that failed.
    pub failures: Vec<PriceFailure>,
}

/// The closing price of one day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Close {
    pub instrument_id: InstrumentId,
    pub date: NaiveDate,
    pub price_eur: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceFailure {
    pub ticker: String,
    pub error: PriceError,
}

/// Why a price could not be had. Typed so that the app can explain it.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PriceError {
    #[error("{0}")]
    Download(String),
    #[error("unreadable answer: {0}")]
    Unreadable(String),
    #[error("no price data")]
    NoData,
    #[error("no price")]
    NoPrice,
    #[error("no price time")]
    NoTime,
    #[error("no currency")]
    NoCurrency,
    #[error("unsupported currency {0}")]
    Currency(String),
    #[error("no exchange rate: {0}")]
    Rate(Box<PriceError>),
    #[error("price out of range")]
    OutOfRange,
}

/// An exchange rate this many days old still covers weekends and holidays.
const RATE_DAYS: u64 = 7;

/// Fetches the current prices and the daily closes from `since` on from Yahoo Finance. Blocking, takes no `Store`, so the app can run it on a thread.
/// Sends ticker symbols only.
pub fn fetch_prices(instruments: &[Instrument], since: NaiveDate) -> Result<PriceRefresh> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent("Mozilla/5.0")
        .build()
        .into();
    let now = Utc::now();
    Ok(refresh(instruments, |ticker| {
        agent
            .get(chart_url(ticker, since, now))
            .call()
            .and_then(|mut response| response.body_mut().read_to_string())
            .map_err(|e| e.to_string())
    }))
}

fn chart_url(ticker: &str, since: NaiveDate, now: DateTime<Utc>) -> String {
    let encoded: String = ticker
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    // a few days extra, so that the first day has a price even after a holiday
    let from = (since - Days::new(RATE_DAYS)).and_time(NaiveTime::MIN);
    format!(
        "https://query1.finance.yahoo.com/v8/finance/chart/{encoded}?period1={}&period2={}&interval=1d",
        from.and_utc().timestamp(),
        now.timestamp()
    )
}

/// The refresh itself, with the download passed in so that tests need no network.
fn refresh(
    instruments: &[Instrument],
    download: impl Fn(&str) -> std::result::Result<String, String>,
) -> PriceRefresh {
    let fetch = |ticker: &str| {
        download(ticker)
            .map_err(PriceError::Download)
            .and_then(|body| parse_chart(&body))
    };
    let mut result = PriceRefresh::default();
    let mut dollar: Option<std::result::Result<Market, PriceError>> = None;
    for instrument in instruments {
        let Some(ticker) = instrument.ticker.as_deref() else {
            continue;
        };
        let quote = fetch(ticker).and_then(|market| {
            let (price, closes) = match market.currency.as_str() {
                "EUR" => (market.price, market.closes),
                "USD" => {
                    let fx = dollar
                        .get_or_insert_with(|| {
                            fetch("EURUSD=X").map_err(|e| PriceError::Rate(Box::new(e)))
                        })
                        .as_ref()
                        .map_err(Clone::clone)?;
                    result.usd_per_eur = Some(fx.price);
                    let price = market
                        .price
                        .checked_div(fx.price)
                        .ok_or(PriceError::OutOfRange)?;
                    (price, in_euro(&market.closes, &fx.closes))
                }
                other => return Err(PriceError::Currency(other.to_owned())),
            };
            result
                .closes
                .extend(closes.into_iter().map(|(date, price)| Close {
                    instrument_id: instrument.id,
                    date,
                    price_eur: rounded(price),
                }));
            Ok(Quote {
                instrument_id: instrument.id,
                price_eur: rounded(price),
                at: market.at,
                source: "yahoo".into(),
            })
        });
        match quote {
            Ok(quote) => result.quotes.push(quote),
            Err(error) => result.failures.push(PriceFailure {
                ticker: ticker.to_owned(),
                error,
            }),
        }
    }
    result
}

fn rounded(price: Decimal) -> Decimal {
    price.round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero)
}

/// Dollar closes at the rate of their own day. Days without a recent rate are dropped.
fn in_euro(closes: &Closes, rates: &Closes) -> Closes {
    closes
        .iter()
        .filter_map(|(date, price)| {
            let (_, rate) = rates
                .range(*date - Days::new(RATE_DAYS)..=*date)
                .next_back()?;
            Some((*date, price.checked_div(*rate)?))
        })
        .collect()
}

type Closes = BTreeMap<NaiveDate, Decimal>;

#[derive(Debug, PartialEq, Eq)]
struct Market {
    price: Decimal,
    currency: String,
    at: DateTime<Utc>,
    closes: Closes,
}

#[derive(Deserialize)]
struct Response {
    chart: Chart,
}

#[derive(Deserialize)]
struct Chart {
    result: Option<Vec<ChartResult>>,
}

#[derive(Deserialize)]
struct ChartResult {
    meta: Meta,
    #[serde(default)]
    timestamp: Vec<i64>,
    #[serde(default)]
    indicators: Indicators,
}

#[derive(Default, Deserialize)]
struct Indicators {
    #[serde(default)]
    quote: Vec<Candles>,
}

#[derive(Deserialize)]
struct Candles {
    #[serde(default)]
    close: Vec<Option<Num>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    regular_market_price: Option<Num>,
    currency: Option<String>,
    regular_market_time: Option<i64>,
    /// Seconds to add to UTC for the exchange's local time.
    #[serde(default)]
    gmtoffset: i64,
}

fn parse_chart(body: &str) -> std::result::Result<Market, PriceError> {
    let response: Response =
        serde_json::from_str(body).map_err(|e| PriceError::Unreadable(e.to_string()))?;
    let result = response
        .chart
        .result
        .and_then(|r| r.into_iter().next())
        .ok_or(PriceError::NoData)?;
    let closes = closes(&result);
    let meta = result.meta;
    let price = meta
        .regular_market_price
        .map(|n| n.0)
        .filter(|p| *p > Decimal::ZERO)
        .ok_or(PriceError::NoPrice)?;
    let at = meta
        .regular_market_time
        .and_then(|t| DateTime::from_timestamp(t, 0))
        .ok_or(PriceError::NoTime)?;
    Ok(Market {
        price,
        currency: meta.currency.ok_or(PriceError::NoCurrency)?,
        at,
        closes,
    })
}

/// One close per trading day, on the exchange's own date. Days without a price are left out.
fn closes(result: &ChartResult) -> Closes {
    let Some(candles) = result.indicators.quote.first() else {
        return Closes::new();
    };
    result
        .timestamp
        .iter()
        .zip(&candles.close)
        .filter_map(|(at, close)| {
            let local = at.checked_add(result.meta.gmtoffset)?;
            let date = DateTime::from_timestamp(local, 0)?.date_naive();
            let price = close.as_ref()?.0;
            (price > Decimal::ZERO).then_some((date, price))
        })
        .collect()
}

#[cfg(test)]
#[path = "prices_tests.rs"]
mod tests;
