//! Checking for and installing updates on a thread, so the window stays responsive.

use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use slint::ComponentHandle;

use super::Controller;
use crate::update::{self, Error, Update};
use crate::{MainWindow, UpdateData};

/// What the update thread has done.
pub(super) enum Outcome {
    Checked {
        result: Result<Option<Update>, Error>,
        /// Whether the user asked. The automatic check only speaks up about an update.
        asked: bool,
    },
    Downloaded(Result<(), Error>),
}

fn set_status(ui: &MainWindow, status: String, is_error: bool) {
    let view = ui.global::<UpdateData>();
    view.set_status_error(is_error);
    view.set_status(status.into());
}

impl Controller {
    /// Looks for an update without the user asking, so it only speaks up when there is one.
    pub(super) fn check_updates_quietly(&self) {
        let Some(ui) = self.window() else { return };
        self.state().schedule.update_check = Some(Instant::now());
        if update::is_installed() {
            ui.global::<UpdateData>().set_installed(true);
            self.look_for_update(false);
        }
    }

    pub(super) fn check_updates(&self) {
        self.look_for_update(true);
    }

    fn look_for_update(&self, asked: bool) {
        self.start_update_task(move || Outcome::Checked {
            result: update::find(),
            asked,
        });
    }

    pub(super) fn install_update(&self) {
        let update = self.state().update.clone();
        if let Some(update) = update {
            self.start_update_task(move || Outcome::Downloaded(update.download()));
        }
    }

    fn start_update_task(&self, task: impl FnOnce() -> Outcome + Send + 'static) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<UpdateData>();
        if view.get_busy() {
            return;
        }
        view.set_busy(true);
        set_status(&ui, String::new(), false);
        let (sender, receiver) = mpsc::channel();
        self.state().update_task = Some(receiver);
        let weak = ui.as_weak();
        thread::spawn(move || {
            // both only fail once the window is gone
            let _ = sender.send(task());
            let _ = weak.upgrade_in_event_loop(|ui| ui.global::<UpdateData>().invoke_task_ready());
        });
    }

    pub(super) fn update_task_ready(&self) {
        let Some(ui) = self.window() else { return };
        let task = self.state().update_task.take();
        let Some(outcome) = task.and_then(|receiver| receiver.try_recv().ok()) else {
            return;
        };
        ui.global::<UpdateData>().set_busy(false);
        match outcome {
            Outcome::Checked { result, asked } => self.show_check(&ui, result, asked),
            Outcome::Downloaded(result) => self.install_download(&ui, result),
        }
    }

    fn show_check(&self, ui: &MainWindow, result: Result<Option<Update>, Error>, asked: bool) {
        match result {
            Ok(found) => {
                let version = found.as_ref().map_or("", Update::version);
                ui.global::<UpdateData>().set_version(version.into());
                if asked && found.is_none() {
                    set_status(ui, "Je hebt de nieuwste versie.".into(), false);
                }
                self.state().update = found;
            }
            Err(e) if asked => set_status(ui, format!("Zoeken naar updates mislukt: {e}"), true),
            Err(_) => {}
        }
    }

    fn install_download(&self, ui: &MainWindow, result: Result<(), Error>) {
        let started = result.and_then(|()| match &self.state().update {
            Some(update) => update.install_after_exit(),
            None => Ok(()),
        });
        match started {
            // the updater waits for this program to close
            Ok(()) if update::CLOSES => {
                let _ = slint::quit_event_loop();
            }
            Ok(()) => {}
            Err(e) => set_status(ui, format!("Bijwerken mislukt: {e}"), true),
        }
    }
}
