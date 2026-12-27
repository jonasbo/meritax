//! What the widget on the phone's home screen shows. It works on the database without a window,
//! so also while the app is closed.

use std::path::Path;

use chrono::{DateTime, Datelike, Local, Utc};
use meritax_store::{Store, StoreError, fetch_prices};

use super::{Data, automatic, share, today};
use crate::format::DASH;
use crate::view::Tone;
use crate::view::charts::{signed_eur, signed_percent};
use crate::view::portfolio::{day_result, newest_quote};

/// The day's result, ready to show.
#[derive(Debug, PartialEq)]
pub struct Glance {
    pub percent: String,
    pub amount: String,
    /// The time of the prices, or their day if that is not today.
    pub time: String,
    pub tone: Tone,
    /// Seconds until prices can be updated: 0 when it is time, `None` if never.
    pub wait: Option<u64>,
}

fn open(path: &Path) -> Result<(Store, Data), String> {
    let store = Store::open(path).map_err(|e| e.to_string())?;
    let mut data = Data::default();
    data.read(&store)?;
    Ok((store, data))
}

fn time(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let (at, now) = (at.with_timezone(&Local), now.with_timezone(&Local));
    if at.date_naive() == now.date_naive() {
        return at.format("%H:%M").to_string();
    }
    let days = ["ma", "di", "wo", "do", "vr", "za", "zo"];
    let day = days[at.weekday().num_days_from_monday() as usize];
    format!("{day} {}", at.format("%d/%m"))
}

fn show(store: &Store, data: &Data, now: DateTime<Utc>) -> Glance {
    let newest = newest_quote(&data.quotes);
    let result = day_result(&data.days, newest.map(|at| at.date_naive()));
    let check = automatic::next_check(store, data, now);
    Glance {
        percent: result
            .as_ref()
            .map_or(DASH.into(), |day| signed_percent(day.fraction)),
        amount: match &result {
            Some(day) => signed_eur(day.gain_eur),
            None if data.empty => "niet gekoppeld".into(),
            None => "geen koersen".into(),
        },
        time: newest.map_or(String::new(), |at| time(at, now)),
        tone: result.map_or(Tone::Normal, |day| Tone::of(day.gain_eur)),
        wait: check.map(|check| {
            let wait = (check.at - now).num_milliseconds().max(0) as u64;
            wait.div_ceil(1000)
        }),
    }
}

/// Reads the database at `path`. The error is only for a log.
pub fn glance(path: &Path) -> Result<Glance, String> {
    let (store, data) = open(path)?;
    Ok(show(&store, &data, Utc::now()))
}

/// The file that the PC shares, if the phone is linked.
pub fn shared_file(path: &Path) -> Option<String> {
    let store = Store::open(path).ok()?;
    share::sharing(&store).map(|(file, _)| file)
}

/// Takes over what the PC shared, if it could be read, and updates the prices if that is due.
/// Can take a while.
pub fn refresh(path: &Path, shared: Option<Vec<u8>>) -> Result<(), String> {
    let (mut store, mut data) = open(path)?;
    // the app itself explains it when this fails
    if shared.is_some_and(|content| share::take_over(&mut store, None, &content).unwrap_or(false)) {
        data.read(&store)?;
    }
    let now = Utc::now();
    let Some(check) = automatic::next_check(&store, &data, now).filter(|c| c.is_due(now)) else {
        return Ok(());
    };
    let message = |e: StoreError| e.to_string();
    automatic::asking(&mut store, now).map_err(message)?;
    let since = data.days.first().map_or_else(today, |day| day.date);
    let refresh = fetch_prices(&check.instruments, since, None);
    automatic::save(&mut store, &refresh).map_err(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn prices_of_another_day_show_that_day() {
        let at = |day, hour| {
            let time = Local.with_ymd_and_hms(2027, 1, day, hour, 5, 0);
            time.unwrap().to_utc()
        };
        assert_eq!(time(at(15, 14), at(15, 16)), "14:05");
        assert_eq!(time(at(15, 14), at(17, 9)), "vr 15/01");
    }

    #[test]
    fn an_empty_database_says_what_to_do() {
        let store = Store::open_in_memory().unwrap();
        let mut data = Data::default();
        data.read(&store).unwrap();
        let glance = show(&store, &data, Utc::now());
        assert_eq!(glance.percent, DASH);
        assert_eq!(glance.amount, "niet gekoppeld");
        assert_eq!(glance.wait, None);
    }
}
