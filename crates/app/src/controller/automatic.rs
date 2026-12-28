//! When prices are updated by themselves, for the window and for the widget on the phone. Both
//! keep the times in the database, so that neither asks again for what the other just got.

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use meritax_core::Instrument;
use meritax_store::{PriceRefresh, Store, StoreError, next_change};

use super::Data;

pub(super) const AUTOMATIC: &str = "prices.automatic";
pub(super) const INTERVAL: &str = "prices.interval";
/// When this device last asked for prices, also if that failed.
const ASKED: &str = "prices.asked";
/// Up to when the stored prices are known to be right. Shared with the phone, like the prices.
const CHECKED: &str = "quotes.checked";

const DEFAULT_MINUTES: u32 = 15;
/// Yahoo blocks those who ask too often, so not below 15 minutes.
const MINUTES: std::ops::RangeInclusive<u32> = 15..=1440;

pub(super) fn parse_minutes(text: &str) -> Result<u32, String> {
    let minutes = text.trim().parse().ok().filter(|m| MINUTES.contains(m));
    minutes.ok_or_else(|| {
        let (low, high) = (MINUTES.start(), MINUTES.end());
        format!("Vul een geheel aantal minuten in, van {low} tot {high}.")
    })
}

fn saved(store: &Store, key: &str) -> Option<String> {
    // a failure to read shows up elsewhere
    store.setting(key).ok().flatten()
}

pub(super) fn is_on(store: &Store) -> bool {
    saved(store, AUTOMATIC).is_none_or(|v| v != "0")
}

pub(super) fn minutes(store: &Store) -> u32 {
    saved(store, INTERVAL)
        .and_then(|text| parse_minutes(&text).ok())
        .unwrap_or(DEFAULT_MINUTES)
}

/// The next automatic update, and what to ask for if it is due.
pub(super) struct Check {
    pub at: DateTime<Utc>,
    pub instruments: Vec<Instrument>,
}

impl Check {
    pub fn is_due(&self, now: DateTime<Utc>) -> bool {
        self.at <= now
    }
}

/// A stored time, unless it is in the future: that comes from a clock that was wrong.
fn time(store: &Store, key: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let at = DateTime::parse_from_rfc3339(&saved(store, key)?).ok()?;
    Some(at.to_utc()).filter(|at| *at <= now)
}

/// Whether newer prices are due and not here yet: they are loading, or could not be had. Not if
/// the user turned automatic updates off.
pub(super) fn is_outdated(store: &Store, data: &Data, now: DateTime<Utc>) -> bool {
    if !is_on(store) {
        return false;
    }
    let checked = time(store, CHECKED, now);
    let interval = TimeDelta::minutes(minutes(store).into());
    if checked.is_some_and(|at| now < at + interval) {
        return false;
    }
    // one that never had a price does not make the others old
    data.portfolio
        .instruments
        .iter()
        .filter(|i| data.quotes.iter().any(|q| q.instrument_id == i.id))
        .filter_map(|i| i.ticker.as_deref())
        .any(|ticker| checked.is_none_or(|at| next_change(ticker, at, now) <= now))
}

/// `None` if there is nothing to update or the user turned it off.
pub(super) fn next_check(store: &Store, data: &Data, now: DateTime<Utc>) -> Option<Check> {
    if data.empty || !is_on(store) {
        return None;
    }
    let checked = time(store, CHECKED, now);
    let interval = TimeDelta::minutes(minutes(store).into());
    let ready = checked
        .max(time(store, ASKED, now))
        .map_or(now, |at| at + interval);

    let changes = |instrument: &Instrument| {
        let ticker = instrument.ticker.as_deref()?;
        let priced = data.quotes.iter().any(|q| q.instrument_id == instrument.id);
        Some(match checked {
            Some(checked) if priced => next_change(ticker, checked, now),
            _ => now,
        })
    };
    let instruments = &data.portfolio.instruments;
    let first = instruments.iter().filter_map(changes).min()?;
    Some(Check {
        at: first.max(ready),
        instruments: instruments
            .iter()
            .filter(|i| changes(i).is_some_and(|at| at <= now))
            .cloned()
            .collect(),
    })
}

/// Has to be called before asking for prices.
pub(super) fn asking(store: &mut Store, now: DateTime<Utc>) -> Result<(), StoreError> {
    store.save_setting(ASKED, &now.to_rfc3339_opts(SecondsFormat::Secs, true))
}

/// Forgets when prices were asked for, after other data came in.
pub(super) fn ask_again(store: &mut Store) -> Result<(), StoreError> {
    store.save_setting(ASKED, "")
}

/// Saves the answer. Instruments that failed keep their old price.
pub(super) fn save(store: &mut Store, refresh: &PriceRefresh) -> Result<(), StoreError> {
    store.save_refresh(refresh)?;
    match saved(store, ASKED) {
        // without any price there was no connection, so then it has to be tried again
        Some(asked) if !refresh.quotes.is_empty() => store.save_setting(CHECKED, &asked),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures;
    use chrono::TimeZone;
    use meritax_store::Quote;
    use rust_decimal_macros::dec;

    #[test]
    fn the_interval_is_at_least_fifteen_minutes() {
        assert_eq!(parse_minutes(" 15 "), Ok(15));
        assert_eq!(parse_minutes("1440"), Ok(1440));
        for text in ["14", "0", "-20", "15,5", "", "1441"] {
            assert!(parse_minutes(text).is_err(), "{text}");
        }
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(minutes(&store), DEFAULT_MINUTES);
        // a value from elsewhere can't make it ask more often
        store.save_setting(INTERVAL, "1").unwrap();
        assert_eq!(minutes(&store), DEFAULT_MINUTES);
        store.save_setting(INTERVAL, "60").unwrap();
        assert_eq!(minutes(&store), 60);
    }

    #[test]
    fn prices_are_asked_for_when_they_can_have_changed() {
        let mut store = Store::open_in_memory().unwrap();
        let mut data = Data {
            portfolio: fixtures::data().0,
            ..Data::default()
        };
        data.quotes = data
            .portfolio
            .instruments
            .iter()
            .map(|i| Quote {
                instrument_id: i.id,
                price_eur: dec!(1),
                at: DateTime::UNIX_EPOCH,
                source: String::new(),
            })
            .collect();
        // Friday 15 January 2027; Amsterdam is an hour ahead
        let at = |day, hour, minute| {
            let time = Utc.with_ymd_and_hms(2027, 1, day, hour, minute, 0);
            time.unwrap()
        };
        let next = |store: &Store, data: &Data, now| next_check(store, data, now).unwrap();

        let friday = at(15, 15, 0);
        let check = next(&store, &data, friday);
        assert!(check.is_due(friday));
        assert_eq!(check.instruments.len(), data.portfolio.instruments.len());

        // no connection: not again right away
        asking(&mut store, friday).unwrap();
        save(&mut store, &PriceRefresh::default()).unwrap();
        assert_eq!(next(&store, &data, friday).at, at(15, 15, 15));
        assert!(is_outdated(&store, &data, friday));
        store.save_setting(CHECKED, "2027-01-15T15:00:00Z").unwrap();
        assert_eq!(next(&store, &data, at(15, 15, 10)).at, at(15, 15, 15));
        assert!(!is_outdated(&store, &data, at(15, 15, 10)));
        assert!(is_outdated(&store, &data, at(15, 15, 15)));

        // the closing price is still to come, and then nothing until Monday
        let saturday = at(16, 12, 0);
        assert!(next(&store, &data, saturday).is_due(saturday));
        store.save_setting(CHECKED, "2027-01-16T12:00:00Z").unwrap();
        let sunday = at(17, 12, 0);
        assert_eq!(next(&store, &data, sunday).at, at(18, 8, 0));
        assert!(!is_outdated(&store, &data, sunday));
        assert!(is_outdated(&store, &data, at(18, 8, 0)));

        // a new ETF has no price yet
        let new = data.quotes.pop().unwrap().instrument_id;
        let check = next(&store, &data, sunday);
        assert!(check.is_due(sunday));
        assert_eq!(check.instruments.len(), 1);
        assert_eq!(check.instruments[0].id, new);
        assert!(!is_outdated(&store, &data, sunday));

        store.save_setting(AUTOMATIC, "0").unwrap();
        assert!(next_check(&store, &data, sunday).is_none());
        assert!(!is_outdated(&store, &data, at(18, 8, 0)));
    }
}
