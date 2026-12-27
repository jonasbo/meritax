//! When stock exchanges are open, so that prices are only asked for when they can change.
//!
//! The holidays follow the calendars of Euronext and Deutsche Börse for 2026 and 2027. A holiday
//! that is missing here costs a few needless requests, but one too many hides a day of prices.
//! So when in doubt, an exchange counts as open.

use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveTime, TimeDelta, TimeZone, Utc, Weekday};
use chrono_tz::{America::New_York, Europe, Tz};

/// Yahoo shows most European prices 15 minutes late.
const DELAY: TimeDelta = TimeDelta::minutes(20);

/// Longer than any exchange stays closed.
const LONGEST_BREAK: u32 = 14;

struct Exchange {
    zone: Tz,
    open: NaiveTime,
    /// With the closing auction.
    close: NaiveTime,
    /// Closed on these days of the year, as month and day.
    holidays: &'static [(u32, u32)],
    /// Closed this many days after Easter Sunday.
    around_easter: &'static [i64],
}

const fn time(hour: u32, minute: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(hour, minute, 0).expect("a valid time")
}

const EURONEXT: &[(u32, u32)] = &[(1, 1), (5, 1), (12, 25), (12, 26)];
const GERMANY: &[(u32, u32)] = &[(1, 1), (5, 1), (12, 24), (12, 25), (12, 26), (12, 31)];
const COMMON: &[(u32, u32)] = &[(1, 1), (12, 25), (12, 26)];
const GOOD_FRIDAY_AND_MONDAY: &[i64] = &[-2, 1];

/// The exchange of a Yahoo ticker, by what follows the last point.
fn exchange(ticker: &str) -> Exchange {
    let european = |zone, open, close, holidays| Exchange {
        zone,
        open,
        close,
        holidays,
        around_easter: GOOD_FRIDAY_AND_MONDAY,
    };
    let suffix = ticker.rsplit_once('.').map(|(_, suffix)| suffix);
    match suffix.map(str::to_ascii_uppercase).as_deref() {
        None => Exchange {
            zone: New_York,
            open: time(9, 30),
            close: time(16, 0),
            holidays: &[(1, 1), (12, 25)],
            around_easter: &[-2],
        },
        // Amsterdam, Brussels, Paris, Milan and Madrid
        Some("AS" | "BR" | "PA" | "MI" | "MC") => {
            european(Europe::Brussels, time(9, 0), time(17, 40), EURONEXT)
        }
        Some("LS") => european(Europe::Lisbon, time(8, 0), time(16, 40), EURONEXT),
        // Yahoo leaves out Xetra's early and late trading
        Some("DE") => european(Europe::Berlin, time(9, 0), time(17, 40), GERMANY),
        Some("F") => european(Europe::Berlin, time(8, 0), time(22, 0), GERMANY),
        // Stuttgart, Munich, Düsseldorf, Hamburg, Berlin and Hanover
        Some("SG" | "MU" | "DU" | "HM" | "BE" | "HA") => {
            european(Europe::Berlin, time(7, 30), time(23, 0), COMMON)
        }
        Some("SW") => european(Europe::Zurich, time(9, 0), time(17, 40), COMMON),
        Some("L") => european(Europe::London, time(8, 0), time(16, 40), COMMON),
        // not known here: closed only in the weekend
        Some(_) => Exchange {
            zone: Tz::UTC,
            open: NaiveTime::MIN,
            close: time(23, 40),
            holidays: &[],
            around_easter: &[],
        },
    }
}

/// Easter Sunday in the Gregorian calendar, by the anonymous algorithm.
fn easter(year: i32) -> Option<NaiveDate> {
    let a = year % 19;
    let (b, c) = (year / 100, year % 100);
    let g = (8 * b + 13) / 25;
    let h = (19 * a + b - b / 4 - g + 15) % 30;
    let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    NaiveDate::from_ymd_opt(year, u32::try_from(n / 31).ok()?, 1)?
        .checked_add_days(Days::new(u64::try_from(n % 31).ok()?))
}

impl Exchange {
    fn trades_on(&self, day: NaiveDate) -> bool {
        let easter = easter(day.year()).map(|easter| (day - easter).num_days());
        !matches!(day.weekday(), Weekday::Sat | Weekday::Sun)
            && !self.holidays.contains(&(day.month(), day.day()))
            && !easter.is_some_and(|days| self.around_easter.contains(&days))
    }

    /// From when until when prices change on this day.
    fn session(&self, day: NaiveDate) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        let at = |time| {
            let local = self.zone.from_local_datetime(&day.and_time(time));
            local.earliest().map(|at| at.to_utc())
        };
        if !self.trades_on(day) {
            return None;
        }
        Some((at(self.open)?, at(self.close)? + DELAY))
    }
}

/// The first moment, not before `now`, at which the price of `ticker` can differ from how it
/// was at `checked`: now, or when its exchange opens again.
pub fn next_change(ticker: &str, checked: DateTime<Utc>, now: DateTime<Utc>) -> DateTime<Utc> {
    let exchange = exchange(ticker);
    let longest = TimeDelta::days(LONGEST_BREAK.into());
    // a time in the future comes from a clock that was wrong
    let checked = checked.min(now).max(now - longest);
    let first = checked.with_timezone(&exchange.zone).date_naive();
    first
        .iter_days()
        .take(2 * LONGEST_BREAK as usize)
        .filter_map(|day| exchange.session(day))
        .find(|(_, end)| *end > checked)
        .map_or(now, |(start, _)| start.max(now))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A time in Brussels.
    fn at(day: u32, month: u32, hour: u32, minute: u32) -> DateTime<Utc> {
        let local = Europe::Brussels.with_ymd_and_hms(2027, month, day, hour, minute, 0);
        local.unwrap().to_utc()
    }

    #[test]
    fn prices_change_while_the_exchange_is_open() {
        // a Tuesday
        let (checked, now) = (at(12, 1, 10, 0), at(12, 1, 10, 15));
        assert_eq!(next_change("DEMO.AS", checked, now), now);
        // New York opens at 15:30 here
        assert_eq!(next_change("DEMO", checked, now), at(12, 1, 15, 30));
        // London opens at 9:00 here
        let early = at(12, 1, 8, 50);
        assert_eq!(next_change("DEMO.L", early, early), at(12, 1, 9, 0));
    }

    #[test]
    fn nights_and_weekends_need_one_last_check() {
        // checked before the closing price was known
        let evening = at(15, 1, 20, 0);
        assert_eq!(next_change("DEMO.AS", at(15, 1, 17, 45), evening), evening);
        // after that nothing changes until Monday
        let monday = at(18, 1, 9, 0);
        assert_eq!(next_change("DEMO.AS", evening, at(15, 1, 20, 15)), monday);
        assert_eq!(next_change("DEMO.DE", evening, at(17, 1, 12, 0)), monday);
        // prices from before a long absence
        let sunday = at(17, 1, 12, 0);
        assert_eq!(next_change("DEMO.AS", at(3, 1, 12, 0), sunday), sunday);
        assert_eq!(next_change("DEMO.AS", DateTime::UNIX_EPOCH, sunday), sunday);
    }

    #[test]
    fn holidays_count_as_closed() {
        // Good Friday is 26 March and Easter Monday the 29th
        let thursday = at(25, 3, 23, 30);
        let tuesday = at(30, 3, 9, 0);
        assert_eq!(next_change("DEMO.BR", thursday, thursday), tuesday);
        assert_eq!(next_change("DEMO", thursday, thursday), at(29, 3, 15, 30));
        // Xetra is closed on the 24th, Paris only in the afternoon
        let before = at(23, 12, 23, 30);
        assert_eq!(next_change("DEMO.PA", before, before), at(24, 12, 9, 0));
        assert_eq!(next_change("DEMO.DE", before, before), at(27, 12, 9, 0));
    }

    #[test]
    fn an_unknown_exchange_is_closed_in_the_weekend_only() {
        let night = at(13, 1, 3, 0);
        assert_eq!(next_change("DEMO.XX", at(13, 1, 2, 0), night), night);
        let saturday = at(16, 1, 12, 0);
        assert_eq!(
            next_change("DEMO.XX", saturday, saturday),
            at(18, 1, 1, 0) // midnight in London
        );
    }

    #[test]
    fn easter_is_known() {
        for (year, month, day) in [(2026, 4, 5), (2027, 3, 28), (2028, 4, 16), (2038, 4, 25)] {
            assert_eq!(easter(year), NaiveDate::from_ymd_opt(year, month, day));
        }
    }
}
