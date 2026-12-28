//! What the widget on the phone's home screen shows. It works on the database without a window,
//! so also while the app is closed.

use std::path::Path;

use chrono::{DateTime, Utc};
use meritax_store::{Store, StoreError, fetch_prices};

use super::{Data, automatic, share, today};
use crate::format::DASH;
use crate::view::Tone;
use crate::view::charts::{signed_percent, signed_whole_eur};
use crate::view::portfolio::{day_result, newest_quote};

/// The day's result, ready to show.
#[derive(Debug, PartialEq)]
pub struct Glance {
    pub percent: String,
    pub amount: String,
    pub tone: Tone,
    /// Newer prices are due, so this shows dashes instead of old figures.
    pub outdated: bool,
    /// Seconds until prices can be updated: 0 when it is time, `None` if never.
    pub wait: Option<u64>,
}

fn open(path: &Path) -> Result<(Store, Data), String> {
    let store = Store::open(path).map_err(|e| e.to_string())?;
    let mut data = Data::default();
    data.read(&store)?;
    Ok((store, data))
}

fn show(store: &Store, data: &Data, now: DateTime<Utc>) -> Glance {
    let newest = newest_quote(&data.quotes);
    let result = day_result(&data.days, newest.map(|at| at.date_naive()));
    let outdated = result.is_some() && automatic::is_outdated(store, data, now);
    let result = result.filter(|_| !outdated);
    let check = automatic::next_check(store, data, now);
    Glance {
        percent: result
            .as_ref()
            .map_or(DASH.into(), |day| signed_percent(day.fraction)),
        amount: match &result {
            Some(day) => signed_whole_eur(day.gain_eur),
            None if outdated => DASH.into(),
            None if data.empty => "niet gekoppeld".into(),
            None => "geen koersen".into(),
        },
        tone: result.map_or(Tone::Normal, |day| Tone::of(day.gain_eur)),
        outdated,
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
