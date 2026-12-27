//! Sharing the portfolio: the PC writes an encrypted copy to a file, such as in a cloud
//! folder, and the phone reads it.

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use meritax_store::{Store, StoreError, fingerprint, new_share_code, read_share_code};
use slint::ComponentHandle;

use super::{Controller, State, automatic};
use crate::{MainWindow, ShareData, errors, platform};

const FILE: &str = "share.file";
const CODE: &str = "share.code";
/// What was last written or read, to skip it when nothing changed.
const KNOWN: &str = "share.known";

const FILE_NAME: &str = "meritax-telefoon.mtx";

/// What came back from the thread that reads the shared file.
pub(super) struct Received {
    /// The file just chosen and its code. `None` for the file that was already linked.
    link: Option<(String, String)>,
    /// `None` if no file was chosen.
    content: io::Result<Option<Vec<u8>>>,
    /// Whether the user asked for it.
    asked: bool,
}

/// The file and code, if sharing is on.
pub(super) fn sharing(store: &Store) -> Option<(String, String)> {
    // a failure to read shows up elsewhere
    let saved = |key| {
        let value = store.setting(key).ok().flatten();
        value.filter(|v| !v.is_empty())
    };
    Some((saved(FILE)?, saved(CODE)?))
}

fn save_sharing(store: &mut Store, file: &str, code: &str, known: &str) -> Result<(), StoreError> {
    [(FILE, file), (CODE, code), (KNOWN, known)]
        .into_iter()
        .try_for_each(|(key, value)| store.save_setting(key, value))
}

/// Stores the content of a shared file: that of `link`, a file and its code, or of the one that
/// was already linked. Returns whether the data changed.
pub(super) fn take_over(
    store: &mut Store,
    link: Option<(String, String)>,
    content: &[u8],
) -> Result<bool, StoreError> {
    let is_new = link.is_some();
    let Some((file, code)) = link.or_else(|| sharing(store)) else {
        return Ok(false);
    };
    let print = fingerprint(content);
    if !is_new && store.setting(KNOWN)?.as_deref() == Some(print.as_str()) {
        return Ok(false);
    }
    store.receive(content, &code)?;
    save_sharing(store, &file, &code, &print)?;
    automatic::ask_again(store)?;
    Ok(true)
}

impl State {
    fn sharing(&self) -> Option<(String, String)> {
        sharing(&self.store)
    }

    fn save_sharing(&mut self, file: &str, code: &str, known: &str) -> Result<(), String> {
        save_sharing(&mut self.store, file, code, known)
            .map_err(|e| errors::store(&e, &self.data.portfolio))
    }

    /// Writes the shared file if something changed since the last time.
    fn write_shared(&mut self) -> Result<(), String> {
        let Some((file, code)) = self.sharing() else {
            return Ok(());
        };
        let known = self.store.setting(KNOWN).ok().flatten();
        let known = known.filter(|_| Path::new(&file).exists());
        let message = |e| errors::store(&e, &self.data.portfolio);
        let Some(shared) = self.store.share(&code, known.as_deref()).map_err(message)? else {
            return Ok(());
        };
        // Overwrites the file instead of replacing it: cloud drives see a replaced file as a
        // new one, and the phone would keep reading the old one.
        std::fs::write(&file, &shared.file).map_err(|e| format!("Delen mislukt: {e}"))?;
        self.store
            .save_setting(KNOWN, &shared.fingerprint)
            .map_err(message)
    }
}

fn set_status(ui: &MainWindow, result: Result<String, String>) {
    let view = ui.global::<ShareData>();
    view.set_status_error(result.is_err());
    view.set_status(result.unwrap_or_else(|e| e).into());
}

/// The folder of a cloud drive, if Windows says where it is.
fn cloud_folder() -> Option<PathBuf> {
    let folder = PathBuf::from(std::env::var_os("OneDrive")?);
    folder.is_dir().then_some(folder)
}

impl Controller {
    pub(super) fn show_share(&self, ui: &MainWindow) {
        let sharing = self.state().sharing();
        let view = ui.global::<ShareData>();
        view.set_on(sharing.is_some());
        let (file, code) = sharing.unwrap_or_default();
        view.set_file(file.into());
        view.set_code(code.into());
    }

    /// Writes the shared file. Does nothing on the phone or while sharing is off.
    pub(super) fn publish(&self) {
        let Some(ui) = self.window() else { return };
        if ui.get_phone() {
            return;
        }
        let result = self.state().write_shared();
        // success needs no words, except to take back an earlier error
        if result.is_err() || ui.global::<ShareData>().get_status_error() {
            set_status(&ui, result.map(|()| String::new()));
        }
    }

    /// Asks where to put the shared file and starts sharing with a new code.
    fn start_sharing(&self) {
        let Some(ui) = self.window() else { return };
        let picked = platform::save_file(
            ui.window(),
            "Kies een map die ook je telefoon ziet, zoals OneDrive of Google Drive",
            ("Meritax", &["mtx"]),
            FILE_NAME,
            cloud_folder().as_deref(),
        );
        if let Some(path) = picked {
            self.share_to(&path);
        }
    }

    pub(super) fn share_to(&self, path: &Path) {
        let Some(ui) = self.window() else { return };
        let result = {
            let mut state = self.state();
            let message = |e| errors::store(&e, &Default::default());
            new_share_code()
                .map_err(message)
                .and_then(|code| state.save_sharing(&path.display().to_string(), &code, ""))
                .and_then(|()| state.write_shared())
        };
        if result.is_err() {
            // the reason is shown; saving failed already if this does too
            let _ = self.state().save_sharing("", "", "");
        }
        set_status(&ui, result.map(|()| String::new()));
        self.show_share(&ui);
    }

    /// Stops sharing. On the PC the file goes too; on the phone the portfolio stays.
    fn stop_sharing(&self) {
        let Some(ui) = self.window() else { return };
        let sharing = self.state().sharing();
        let mut result = self
            .state()
            .save_sharing("", "", "")
            .map(|()| String::new());
        if let (Some((file, _)), false) = (sharing, ui.get_phone())
            && std::fs::remove_file(&file).is_err()
        {
            result = result.and(Err(format!("Verwijder dit bestand zelf nog: {file}")));
        }
        set_status(&ui, result);
        self.show_share(&ui);
    }

    /// On the phone: checks the code, then asks for the file.
    fn link(&self) {
        let Some(ui) = self.window() else { return };
        match read_share_code(&ui.global::<ShareData>().get_code()) {
            Some(code) => {
                self.fetch_shared(true, move || match platform::pick_shared_file() {
                    Ok(Some(file)) => {
                        let content = platform::read_shared_file(&file).map(Some);
                        (Some((file, code)), content)
                    }
                    Ok(None) => (None, Ok(None)),
                    Err(e) => (None, Err(e)),
                });
            }
            None => set_status(
                &ui,
                Err("Deze code klopt niet: ze heeft 24 cijfers.".into()),
            ),
        }
    }

    /// Refreshes on request: on the phone first the portfolio, then the prices.
    pub(super) fn refresh(&self) {
        if !self.receive(true) {
            self.refresh_prices();
        }
    }

    /// Reads the linked file on a thread. False if there is nothing to read.
    pub(super) fn receive(&self, asked: bool) -> bool {
        let Some(ui) = self.window() else {
            return false;
        };
        let sharing = self.state().sharing();
        let (true, Some((file, _))) = (ui.get_phone(), sharing) else {
            return false;
        };
        self.fetch_shared(asked, move || {
            (None, platform::read_shared_file(&file).map(Some))
        })
    }

    fn fetch_shared(
        &self,
        asked: bool,
        fetch: impl FnOnce() -> (Option<(String, String)>, io::Result<Option<Vec<u8>>>) + Send + 'static,
    ) -> bool {
        let Some(ui) = self.window() else {
            return false;
        };
        let view = ui.global::<ShareData>();
        // prices that are on their way belong to the data of now
        if view.get_busy() || ui.global::<crate::AppData>().get_refreshing() {
            return false;
        }
        view.set_busy(true);
        let (sender, receiver) = mpsc::channel();
        {
            let mut state = self.state();
            state.receiving = Some(receiver);
            state.schedule.shared = Some(Instant::now());
        }
        let weak = ui.as_weak();
        thread::spawn(move || {
            let (link, content) = fetch();
            // both only fail once the window is gone
            let _ = sender.send(Received {
                link,
                content,
                asked,
            });
            let _ = weak.upgrade_in_event_loop(|ui| ui.global::<ShareData>().invoke_received());
        });
        true
    }

    fn received(&self) {
        let Some(ui) = self.window() else { return };
        ui.global::<ShareData>().set_busy(false);
        let received = self.state().receiving.take();
        let Some(received) = received.and_then(|r| r.try_recv().ok()) else {
            return;
        };
        let asked = received.asked;
        let changed = match self.store_received(received) {
            Ok(changed) => {
                set_status(&ui, Ok(String::new()));
                changed
            }
            Err(message) => {
                set_status(&ui, Err(message));
                false
            }
        };
        if changed {
            self.take_new_data();
        }
        let ready = {
            let state = self.state();
            state.online && !state.data.empty
        };
        if ready && asked {
            self.refresh_prices();
        } else if ready {
            self.refresh_if_due();
        }
    }

    /// Shows everything again after the store got other data.
    pub(super) fn take_new_data(&self) {
        let Some(ui) = self.window() else { return };
        self.restore_deposit(&ui);
        self.restore_outlook(&ui);
        self.show_share(&ui);
        self.reload();
    }

    /// Stores what was read. Returns whether the data changed.
    fn store_received(&self, received: Received) -> Result<bool, String> {
        let content = received.content.map_err(|e| {
            format!("Het gedeelde bestand is niet te lezen, dus je ziet de vorige versie. ({e})")
        })?;
        let Some(content) = content else {
            return Ok(false);
        };
        take_over(&mut self.state().store, received.link, &content)
            .map_err(|e| errors::store(&e, &Default::default()))
    }

    pub(super) fn bind_share(self: &Rc<Self>, ui: &MainWindow) {
        let view = ui.global::<ShareData>();
        let c = self.clone();
        view.on_start(move || c.start_sharing());
        let c = self.clone();
        view.on_stop(move || c.stop_sharing());
        let c = self.clone();
        view.on_link(move || c.link());
        let c = self.clone();
        view.on_received(move || c.received());
    }
}
