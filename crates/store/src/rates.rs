//! The euro reference rates of the European Central Bank.

use std::collections::BTreeMap;

use chrono::{Days, NaiveDate};
use rust_decimal::Decimal;

use crate::PriceError;
use crate::prices::RATE_DAYS;

/// Dollars per euro, from a few days before `since`, so that a first day without a rate of its
/// own has the one before it.
pub(crate) fn url(since: NaiveDate) -> String {
    format!(
        "https://data-api.ecb.europa.eu/service/data/EXR/D.USD.EUR.SP00.A?startPeriod={}&detail=dataonly&format=csvdata",
        since - Days::new(RATE_DAYS)
    )
}

/// One rate per bank working day. Columns are found by name, as the ECB may add some.
pub(crate) fn parse(body: &str) -> Result<BTreeMap<NaiveDate, Decimal>, PriceError> {
    let unreadable = |what: &str| PriceError::Unreadable(what.to_owned());
    let mut lines = body.trim_start_matches('\u{feff}').lines();
    let header: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
    let column = |name: &str| {
        header
            .iter()
            .position(|h| h.trim() == name)
            .ok_or_else(|| unreadable("not a list of rates"))
    };
    let (day, value) = (column("TIME_PERIOD")?, column("OBS_VALUE")?);
    let mut rates = BTreeMap::new();
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let cells: Vec<&str> = line.split(',').map(str::trim).collect();
        let date = cells
            .get(day)
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .ok_or_else(|| unreadable("a rate has no date"))?;
        // a holiday can be listed without a number
        let rate = cells.get(value).and_then(|v| v.parse::<Decimal>().ok());
        if let Some(rate) = rate.filter(|r| *r > Decimal::ZERO) {
            rates.insert(date, rate);
        }
    }
    if rates.is_empty() {
        return Err(PriceError::NoData);
    }
    Ok(rates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    #[test]
    fn rates_are_read_by_column_name() {
        let body = "KEY,FREQ,CURRENCY,TIME_PERIOD,OBS_VALUE,TITLE\r\n\
                    EXR.D.USD.EUR.SP00.A,D,USD,2026-04-02,1.0815,\"US dollar, euro\"\r\n\
                    EXR.D.USD.EUR.SP00.A,D,USD,2026-04-03,NaN,x\r\n\
                    EXR.D.USD.EUR.SP00.A,D,USD,2026-04-07,1.09,x\r\n";
        let expected = [
            (day("2026-04-02"), dec!(1.0815)),
            (day("2026-04-07"), dec!(1.09)),
        ];
        assert_eq!(parse(body), Ok(expected.into()));
    }

    #[test]
    fn anything_else_is_an_error() {
        assert_eq!(parse("TIME_PERIOD,OBS_VALUE\n"), Err(PriceError::NoData));
        for body in ["", "<html>", "TIME_PERIOD,OBS_VALUE\nyesterday,1.1\n"] {
            assert!(matches!(parse(body), Err(PriceError::Unreadable(_))));
        }
    }

    #[test]
    fn the_request_starts_a_week_early() {
        assert!(url(day("2026-04-08")).contains("startPeriod=2026-04-01&"));
    }
}
