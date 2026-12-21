use std::time::Duration;

use chrono::{DateTime, Utc};
use meritax_core::Instrument;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::Deserialize;
use thiserror::Error;

use crate::num::Num;
use crate::{Quote, Result};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PriceRefresh {
    pub quotes: Vec<Quote>,
    /// USD per EUR, if a price needed it.
    pub usd_per_eur: Option<Decimal>,
    /// One entry per instrument that failed.
    pub failures: Vec<PriceFailure>,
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

/// Fetches prices from Yahoo Finance. Blocking, takes no `Store`, so the app can run it on a thread.
/// Sends ticker symbols only.
pub fn fetch_prices(instruments: &[Instrument]) -> Result<PriceRefresh> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent("Mozilla/5.0")
        .build()
        .into();
    Ok(refresh(instruments, |ticker| {
        agent
            .get(chart_url(ticker))
            .call()
            .and_then(|mut response| response.body_mut().read_to_string())
            .map_err(|e| e.to_string())
    }))
}

fn chart_url(ticker: &str) -> String {
    let encoded: String = ticker
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("https://query1.finance.yahoo.com/v8/finance/chart/{encoded}?range=1d&interval=1d")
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
    let mut rate: Option<std::result::Result<Decimal, PriceError>> = None;
    for instrument in instruments {
        let Some(ticker) = instrument.ticker.as_deref() else {
            continue;
        };
        let quote = fetch(ticker).and_then(|market| {
            let price = match market.currency.as_str() {
                "EUR" => market.price,
                "USD" => {
                    let usd_per_eur = rate
                        .get_or_insert_with(|| {
                            fetch("EURUSD=X")
                                .map(|fx| fx.price)
                                .map_err(|e| PriceError::Rate(Box::new(e)))
                        })
                        .clone()?;
                    result.usd_per_eur = Some(usd_per_eur);
                    market
                        .price
                        .checked_div(usd_per_eur)
                        .ok_or(PriceError::OutOfRange)?
                }
                other => return Err(PriceError::Currency(other.to_owned())),
            };
            Ok(Quote {
                instrument_id: instrument.id,
                price_eur: price.round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero),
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

#[derive(Debug, PartialEq, Eq)]
struct Market {
    price: Decimal,
    currency: String,
    at: DateTime<Utc>,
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
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    regular_market_price: Option<Num>,
    currency: Option<String>,
    regular_market_time: Option<i64>,
}

fn parse_chart(body: &str) -> std::result::Result<Market, PriceError> {
    let response: Response =
        serde_json::from_str(body).map_err(|e| PriceError::Unreadable(e.to_string()))?;
    let meta = response
        .chart
        .result
        .and_then(|r| r.into_iter().next())
        .ok_or(PriceError::NoData)?
        .meta;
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
    })
}

#[cfg(test)]
#[path = "prices_tests.rs"]
mod tests;
