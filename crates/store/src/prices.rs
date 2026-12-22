use std::collections::{BTreeMap, HashMap};
use std::thread;
use std::time::Duration;

use chrono::{DateTime, Days, NaiveDate, NaiveTime, Utc};
use meritax_core::{Instrument, InstrumentId, Split};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::Deserialize;
use thiserror::Error;

use crate::num::Num;
use crate::{Quote, rates};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PriceRefresh {
    pub quotes: Vec<Quote>,
    /// Daily closing prices since the requested date.
    pub closes: Vec<Close>,
    /// Splits since the requested date. `closes` are already adjusted for them.
    pub splits: Vec<Split>,
    /// Official rates in USD per EUR.
    pub rates: BTreeMap<NaiveDate, Decimal>,
    /// Why the rates could not be had.
    pub rates_failure: Option<PriceError>,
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
    #[error("no exchange rate for {0}: {1}")]
    Rate(&'static str, Box<PriceError>),
    #[error("price out of range")]
    OutOfRange,
}

const PRICE_TIMEOUT: Duration = Duration::from_secs(10);
const RATES_TIMEOUT: Duration = Duration::from_secs(60);

/// An exchange rate this many days old still covers weekends and holidays.
pub(crate) const RATE_DAYS: u64 = 7;

/// Fetches the current prices, and the daily closes and splits from `since` on, from Yahoo
/// Finance, and the official dollar rates from `rates_since` on from the ECB. Blocking, takes no
/// `Store`, so the app can run it on a thread. Sends ticker symbols and those two dates only.
pub fn fetch_prices(
    instruments: &[Instrument],
    since: NaiveDate,
    rates_since: Option<NaiveDate>,
) -> PriceRefresh {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .user_agent("Mozilla/5.0")
        .build()
        .into();
    let now = Utc::now();
    let download = &|url: String, timeout| {
        agent
            .get(url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .call()
            .and_then(|mut response| response.body_mut().read_to_string())
            .map_err(|e| e.to_string())
    };
    thread::scope(|scope| {
        // side by side, as the ECB can take half a minute to answer
        let rates = rates_since.map(|since| {
            scope.spawn(move || {
                download(rates::url(since), RATES_TIMEOUT)
                    .map_err(PriceError::Download)
                    .and_then(|body| rates::parse(&body))
            })
        });
        let mut result = refresh(instruments, |ticker| {
            download(chart_url(ticker, since, now), PRICE_TIMEOUT)
        });
        match rates.map(|rates| rates.join()) {
            None => {}
            Some(Ok(Ok(rates))) => result.rates = rates,
            Some(Ok(Err(error))) => result.rates_failure = Some(error),
            Some(Err(_)) => result.rates_failure = Some(PriceError::NoData),
        }
        result
    })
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
        "https://query1.finance.yahoo.com/v8/finance/chart/{encoded}?period1={}&period2={}&interval=1d&events=split",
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
    let mut rates: HashMap<&str, std::result::Result<Market, PriceError>> = HashMap::new();
    for instrument in instruments {
        let Some(ticker) = instrument.ticker.as_deref() else {
            continue;
        };
        let quote = fetch(ticker).and_then(|market| {
            let (price, closes) = if market.currency == "EUR" {
                (market.price, market.closes)
            } else {
                let (currency, parts) = main_currency(&market.currency)
                    .ok_or_else(|| PriceError::Currency(market.currency.clone()))?;
                let fx = rates
                    .entry(currency)
                    .or_insert_with(|| {
                        fetch(&format!("EUR{currency}=X"))
                            .map_err(|e| PriceError::Rate(currency, Box::new(e)))
                    })
                    .as_ref()
                    .map_err(Clone::clone)?;
                let price =
                    converted(market.price, fx.price, parts).ok_or(PriceError::OutOfRange)?;
                (price, in_euro(&market.closes, &fx.closes, parts))
            };
            result
                .closes
                .extend(closes.into_iter().map(|(date, price)| Close {
                    instrument_id: instrument.id,
                    date,
                    price_eur: rounded(price),
                }));
            result
                .splits
                .extend(market.splits.into_iter().map(|s| Split {
                    instrument_id: instrument.id,
                    ..s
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

/// The currency to look up a rate for, and how many of the quoted unit go into one of it.
/// London quotes many funds in pence, which Yahoo writes as `GBp`.
fn main_currency(quoted: &str) -> Option<(&'static str, Decimal)> {
    match quoted {
        "USD" => Some(("USD", Decimal::ONE)),
        "GBP" => Some(("GBP", Decimal::ONE)),
        "GBp" | "GBX" => Some(("GBP", Decimal::ONE_HUNDRED)),
        _ => None,
    }
}

/// `rate` is in the main currency per euro.
fn converted(price: Decimal, rate: Decimal, parts: Decimal) -> Option<Decimal> {
    price.checked_div(rate.checked_mul(parts)?)
}

/// Closes at the rate of their own day. Days without a recent rate are dropped.
fn in_euro(closes: &Closes, rates: &Closes, parts: Decimal) -> Closes {
    closes
        .iter()
        .filter_map(|(date, price)| {
            let (_, rate) = rates
                .range(*date - Days::new(RATE_DAYS)..=*date)
                .next_back()?;
            Some((*date, converted(*price, *rate, parts)?))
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
    /// Without their instrument.
    splits: Vec<Split>,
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
    #[serde(default)]
    events: Events,
}

#[derive(Default, Deserialize)]
struct Events {
    /// By the time of the split.
    #[serde(default)]
    splits: HashMap<String, SplitEvent>,
}

#[derive(Deserialize)]
struct SplitEvent {
    date: i64,
    numerator: Num,
    denominator: Num,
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
    let splits = splits(&result);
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
        splits,
    })
}

fn local_date(at: i64, meta: &Meta) -> Option<NaiveDate> {
    let local = at.checked_add(meta.gmtoffset)?;
    Some(DateTime::from_timestamp(local, 0)?.date_naive())
}

fn splits(result: &ChartResult) -> Vec<Split> {
    let mut splits: Vec<Split> = result
        .events
        .splits
        .values()
        .filter_map(|s| {
            let (new_units, old_units) = (s.numerator.0, s.denominator.0);
            let usable = Decimal::ONE..=Decimal::from(10_000);
            (usable.contains(&new_units) && usable.contains(&old_units) && new_units != old_units)
                .then_some(Split {
                    instrument_id: 0,
                    date: local_date(s.date, &result.meta)?,
                    new_units,
                    old_units,
                })
        })
        .collect();
    splits.sort_by_key(|s| s.date);
    splits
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
            let date = local_date(*at, &result.meta)?;
            let price = close.as_ref()?.0;
            (price > Decimal::ZERO).then_some((date, price))
        })
        .collect()
}

#[cfg(test)]
#[path = "prices_tests.rs"]
mod tests;
