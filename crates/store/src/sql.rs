//! How decimals, dates and enums are written to and read from the database.

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use meritax_core::{Currency, ExchangeTax, Side};
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Row, ToSql};
use rust_decimal::Decimal;

/// Decimal as canonical text.
pub(crate) struct Dec(pub Decimal);
/// ISO date.
pub(crate) struct Day(pub NaiveDate);
/// RFC 3339 in UTC, fixed width so that text order is time order.
pub(crate) struct Stamp(pub DateTime<Utc>);
pub(crate) struct Cur(pub Currency);
pub(crate) struct Dir(pub Side);
/// Stock exchange tax as its rate in percent.
pub(crate) struct Tob(pub ExchangeTax);

fn parse<T, E>(value: ValueRef<'_>, f: impl FnOnce(&str) -> Result<T, E>) -> FromSqlResult<T>
where
    E: std::error::Error + Send + Sync + 'static,
{
    f(value.as_str()?).map_err(|e| FromSqlError::Other(Box::new(e)))
}

fn unknown<T>(what: &str, value: &str) -> FromSqlResult<T> {
    Err(FromSqlError::Other(
        format!("unknown {what} '{value}'").into(),
    ))
}

impl ToSql for Dec {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        self.0.normalize().to_string().to_sql(to)
    }
}

impl FromSql for Dec {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        parse(value, Decimal::from_str_exact).map(Dec)
    }
}

impl ToSql for Day {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        self.0.format("%Y-%m-%d").to_string().to_sql(to)
    }
}

impl FromSql for Day {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        parse(value, |s| NaiveDate::parse_from_str(s, "%Y-%m-%d")).map(Day)
    }
}

impl ToSql for Stamp {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        self.0
            .to_rfc3339_opts(SecondsFormat::Nanos, true)
            .to_sql(to)
    }
}

impl FromSql for Stamp {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        parse(value, DateTime::parse_from_rfc3339).map(|at| Stamp(at.to_utc()))
    }
}

impl ToSql for Cur {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        match self.0 {
            Currency::Eur => "EUR",
            Currency::Usd => "USD",
        }
        .to_sql(to)
    }
}

impl FromSql for Cur {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "EUR" => Ok(Cur(Currency::Eur)),
            "USD" => Ok(Cur(Currency::Usd)),
            other => unknown("currency", other),
        }
    }
}

impl ToSql for Dir {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        match self.0 {
            Side::Buy => "buy",
            Side::Sell => "sell",
        }
        .to_sql(to)
    }
}

impl FromSql for Dir {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "buy" => Ok(Dir(Side::Buy)),
            "sell" => Ok(Dir(Side::Sell)),
            other => unknown("side", other),
        }
    }
}

impl ToSql for Tob {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        match self.0 {
            ExchangeTax::Low => "0.12",
            ExchangeTax::Middle => "0.35",
            ExchangeTax::High => "1.32",
        }
        .to_sql(to)
    }
}

impl FromSql for Tob {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "0.12" => Ok(Tob(ExchangeTax::Low)),
            "0.35" => Ok(Tob(ExchangeTax::Middle)),
            "1.32" => Ok(Tob(ExchangeTax::High)),
            other => unknown("stock exchange tax", other),
        }
    }
}

pub(crate) fn dec(row: &Row<'_>, column: &str) -> rusqlite::Result<Decimal> {
    row.get::<_, Dec>(column).map(|d| d.0)
}

pub(crate) fn opt_dec(row: &Row<'_>, column: &str) -> rusqlite::Result<Option<Decimal>> {
    Ok(row.get::<_, Option<Dec>>(column)?.map(|d| d.0))
}
