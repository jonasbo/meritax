//! Working without a window: automatic price updates, the tray icon and starting with Windows.

use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};

use super::{App, Controller};
use crate::view::charts::{signed_eur, signed_percent};
use crate::view::portfolio::{day_result, newest_quote};
use crate::{MainWindow, SettingsData, Tray, badge, format, platform};

const AUTOMATIC: &str = "prices.automatic";
const INTERVAL: &str = "prices.interval";

const DEFAULT_MINUTES: u32 = 15;
/// Yahoo blocks those who ask too often, so not below 15 minutes.
const MINUTES: std::ops::RangeInclusive<u32> = 15..=1440;

/// How often the phone looks at the shared file while it is open.
const SHARED: Duration = Duration::from_secs(5 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// When something was last done, to know when it is due again.
#[derive(Default)]
pub(super) struct Schedule {
    pub prices: Option<Instant>,
    pub update_check: Option<Instant>,
    pub shared: Option<Instant>,
}

fn is_due(last: Option<Instant>, interval: Duration) -> bool {
    last.is_none_or(|last| last.elapsed() >= interval)
}

fn parse_minutes(text: &str) -> Result<u32, String> {
    let minutes = text.trim().parse().ok().filter(|m| MINUTES.contains(m));
    minutes.ok_or_else(|| {
        let (low, high) = (MINUTES.start(), MINUTES.end());
        format!("Vul een geheel aantal minuten in, van {low} tot {high}.")
    })
}

impl Controller {
    pub(super) fn restore_settings(&self, ui: &MainWindow) {
        let state = self.state();
        let saved = |key| state.store.setting(key).ok().flatten();
        let view = ui.global::<SettingsData>();
        view.set_tray(platform::TRAY);
        view.set_automatic(saved(AUTOMATIC).is_none_or(|v| v != "0"));
        view.set_interval(minutes(saved(INTERVAL)).to_string().into());
    }

    /// Windows has its own switch for this, so it is read again.
    pub(super) fn show_startup(&self, ui: &MainWindow) {
        ui.global::<SettingsData>()
            .set_startup(platform::starts_with_system());
    }

    fn save_settings(&self, settings: &[(&str, &str)]) {
        let Some(ui) = self.window() else { return };
        let mut state = self.state();
        let failed = settings
            .iter()
            .any(|(key, value)| state.store.save_setting(key, value).is_err());
        let message = if failed { "Opslaan mislukt." } else { "" };
        ui.global::<SettingsData>().set_error(message.into());
    }

    fn refresh_edited(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<SettingsData>();
        let automatic = if view.get_automatic() { "1" } else { "0" };
        match parse_minutes(&view.get_interval()) {
            Ok(minutes) => {
                self.save_settings(&[(AUTOMATIC, automatic), (INTERVAL, &minutes.to_string())])
            }
            Err(message) => {
                self.save_settings(&[(AUTOMATIC, automatic)]);
                if view.get_automatic() {
                    view.set_error(message.into());
                }
            }
        }
    }

    fn startup_edited(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<SettingsData>();
        let result = platform::start_with_system(view.get_startup());
        let message = result.map_or_else(
            |e| format!("Windows heeft dit niet opgeslagen: {e}"),
            |()| String::new(),
        );
        view.set_error(message.into());
        self.show_startup(&ui);
    }

    pub(super) fn bind_settings(self: &Rc<Self>, ui: &MainWindow) {
        let view = ui.global::<SettingsData>();
        let c = self.clone();
        view.on_refresh_edited(move || c.refresh_edited());
        let c = self.clone();
        view.on_startup_edited(move || c.startup_edited());
    }

    /// Whether it is time for an automatic price update.
    pub(super) fn prices_due(&self, ui: &MainWindow) -> bool {
        let state = self.state();
        // what is stored counts, not a number that is still being typed
        let interval = minutes(state.store.setting(INTERVAL).ok().flatten());
        let interval = Duration::from_secs(u64::from(interval) * 60);
        ui.global::<SettingsData>().get_automatic()
            && !state.data.empty
            && is_due(state.schedule.prices, interval)
    }

    /// Does what is due. Called every minute, so that sleep and a changed interval need no
    /// special care.
    fn minute_passed(&self) {
        let Some(ui) = self.window() else { return };
        // the taskbar may have changed colour
        self.show_tray();
        let shared = is_due(self.state().schedule.shared, SHARED);
        // new data first, because the prices are for what is in it
        let receiving = shared && self.receive(false);
        if !receiving && self.prices_due(&ui) {
            self.refresh_prices();
        }
        if is_due(self.state().schedule.update_check, DAY) {
            self.check_updates_quietly();
        }
    }

    /// Puts the day's result in the tray icon.
    pub(super) fn show_tray(&self) {
        let Some(tray) = self.tray.borrow().upgrade() else {
            return;
        };
        let state = self.state();
        let data = &state.data;
        let newest = newest_quote(&data.quotes);
        let result = day_result(&data.days, newest.map(|at| at.date_naive()));
        let mut lines = vec!["meritax".to_string()];
        lines.push(match &result {
            Some(day) => format!(
                "Dagresultaat {} ({})",
                signed_eur(day.gain_eur),
                signed_percent(day.fraction)
            ),
            None => "Nog geen dagresultaat".into(),
        });
        lines.extend(newest.map(|at| format!("Koersen van {}", format::date_time(at))));
        tray.set_hint(lines.join("\n").into());
        if let Some(day) = &result {
            let size = platform::tray_icon_size();
            let dark = platform::dark_taskbar();
            tray.set_result(badge::day_result(day.fraction, size, dark));
        }
        tray.set_has_result(result.is_some());
    }
}

fn minutes(saved: Option<String>) -> u32 {
    saved
        .and_then(|text| parse_minutes(&text).ok())
        .unwrap_or(DEFAULT_MINUTES)
}

fn show_window(ui: &MainWindow) {
    // there is nobody to tell about a failure, and the icon stays to try again
    if ui.show().is_ok() {
        platform::bring_to_front(ui.window());
    }
}

/// What keeps the app going without its window. Dropping it removes the tray icon.
pub(super) struct Background {
    _tray: Option<Tray>,
    _timer: Timer,
}

impl App {
    /// Shows the window, or only the tray icon if `hidden`, and starts the automatic work.
    pub(super) fn start(
        &self,
        instance: platform::Instance,
        hidden: bool,
    ) -> Result<Background, slint::PlatformError> {
        let ui = &self.window;
        let weak = ui.as_weak();
        instance.on_show(move || {
            // only fails once the window is gone
            let _ = weak.upgrade_in_event_loop(|ui| show_window(&ui));
        });

        // the event loop goes on without a window, so closing has to end it
        let controller = Rc::downgrade(&self.controller);
        ui.window().on_close_requested(move || {
            if let Some(controller) = controller.upgrade() {
                controller.publish();
            }
            let _ = slint::quit_event_loop();
            CloseRequestResponse::HideWindow
        });
        if platform::TRAY {
            let weak = ui.as_weak();
            ui.on_was_minimized(move || {
                if let Some(ui) = weak.upgrade() {
                    // if this fails it stays on the taskbar, like any minimized window
                    let _ = ui.hide();
                }
            });
        }

        let tray = platform::TRAY.then(|| self.tray()).transpose()?;
        self.controller.state().online = true;
        if !(hidden && platform::TRAY) {
            ui.show()?;
            // right after sign-in there may be no network yet, so then this waits a minute
            self.controller.minute_passed();
        }
        self.controller.fetch_missing_rates();

        let timer = Timer::default();
        let controller = Rc::downgrade(&self.controller);
        timer.start(TimerMode::Repeated, Duration::from_secs(60), move || {
            if let Some(controller) = controller.upgrade() {
                controller.minute_passed();
            }
        });
        Ok(Background {
            _tray: tray,
            _timer: timer,
        })
    }

    fn tray(&self) -> Result<Tray, slint::PlatformError> {
        let tray = Tray::new()?;
        let weak = self.window.as_weak();
        tray.on_open(move || {
            if let Some(ui) = weak.upgrade() {
                show_window(&ui);
            }
        });
        let controller = Rc::downgrade(&self.controller);
        tray.on_refresh_prices(move || {
            if let Some(controller) = controller.upgrade() {
                controller.refresh_prices();
            }
        });
        let controller = Rc::downgrade(&self.controller);
        tray.on_quit(move || {
            if let Some(controller) = controller.upgrade() {
                controller.publish();
            }
            let _ = slint::quit_event_loop();
        });
        *self.controller.tray.borrow_mut() = tray.as_weak();
        self.controller.show_tray();
        Ok(tray)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interval_is_at_least_fifteen_minutes() {
        assert_eq!(parse_minutes(" 15 "), Ok(15));
        assert_eq!(parse_minutes("1440"), Ok(1440));
        for text in ["14", "0", "-20", "15,5", "", "1441"] {
            assert!(parse_minutes(text).is_err(), "{text}");
        }
        // a value from elsewhere can't make it ask more often
        assert_eq!(minutes(Some("1".into())), DEFAULT_MINUTES);
        assert_eq!(minutes(Some("60".into())), 60);
    }

    #[test]
    fn work_is_due_at_first_and_after_the_interval() {
        let hour = Duration::from_secs(3600);
        assert!(is_due(None, hour));
        assert!(!is_due(Some(Instant::now()), hour));
        assert!(is_due(Some(Instant::now()), Duration::ZERO));
    }
}
