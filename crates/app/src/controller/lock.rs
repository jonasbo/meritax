//! The lock on the phone app: it asks for the phone's own unlock, such as a fingerprint,
//! whenever the user opens the app.

use std::rc::Rc;
use std::thread;

use meritax_store::Store;
use slint::ComponentHandle;

use super::Controller;
use crate::{LockData, MainWindow, platform};

/// Of this device only, so it is not shared.
const LOCK: &str = "device.lock";

#[derive(Default)]
pub(super) struct Lock {
    /// The phone's own screen for this is open.
    asking: bool,
    /// The user has been away since the last time it opened.
    away: bool,
}

fn is_on(store: &Store) -> bool {
    // on unless the user turned it off; a failure to read must not open the app
    store.setting(LOCK).ok().flatten().is_none_or(|v| v != "0")
}

impl Controller {
    /// Before the window shows anything.
    pub(super) fn restore_lock(&self, ui: &MainWindow) {
        ui.global::<LockData>().set_on(is_on(&self.state().store));
        self.lock();
    }

    /// Hides everything until the user is known, if there is something to hide and the phone
    /// has a screen lock.
    fn lock(&self) {
        let Some(ui) = self.window() else { return };
        let available = platform::can_unlock();
        let state = &mut *self.state();
        state.lock.away = true;
        let view = ui.global::<LockData>();
        view.set_available(available);
        let on = available && is_on(&state.store);
        view.set_locked(on && !state.data.empty);
        platform::hide_from_recents(on);
    }

    /// The user left the app or turned the screen off.
    fn left(&self) {
        // on an older Android the question itself covers the app
        if !self.state().lock.asking || platform::asks_on_top() {
            self.lock();
        }
    }

    /// Asks once when the user comes back; after that there is a button.
    pub(super) fn ask_after_absence(&self) {
        if std::mem::take(&mut self.state().lock.away) {
            self.ask_unlock();
        }
    }

    fn ask_unlock(&self) {
        let Some(ui) = self.window() else { return };
        if !ui.global::<LockData>().get_locked() || self.state().lock.asking {
            return;
        }
        self.state().lock.asking = true;
        let weak = ui.as_weak();
        thread::spawn(move || {
            let known = platform::unlock();
            // only fails once the window is gone
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.global::<LockData>().invoke_answered(known);
            });
        });
    }

    fn answered(&self, known: bool) {
        let Some(ui) = self.window() else { return };
        self.state().lock.asking = false;
        if known {
            ui.global::<LockData>().set_locked(false);
        }
    }

    fn lock_edited(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<LockData>();
        let value = if view.get_on() { "1" } else { "0" };
        let result = self.state().store.save_setting(LOCK, value);
        if result.is_err() {
            view.set_on(!view.get_on());
        }
        platform::hide_from_recents(view.get_available() && view.get_on());
    }

    pub(super) fn bind_lock(self: &Rc<Self>, ui: &MainWindow) {
        let view = ui.global::<LockData>();
        let c = self.clone();
        view.on_left(move || c.left());
        let c = self.clone();
        view.on_unlock(move || c.ask_unlock());
        let c = self.clone();
        view.on_answered(move |known| c.answered(known));
        let c = self.clone();
        view.on_edited(move || c.lock_edited());
    }
}
