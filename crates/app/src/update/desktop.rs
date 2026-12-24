//! Velopack does the work; this picks the source.

use std::path::PathBuf;

pub use velopack::Error;
use velopack::sources::{FileSource, GithubSource, UpdateSource};
use velopack::{UpdateCheck, UpdateInfo, UpdateManager};

use super::REPOSITORY;

/// The program has to close before it is replaced.
pub const CLOSES: bool = true;

/// A newer version that can be installed.
#[derive(Clone)]
pub struct Update {
    manager: UpdateManager,
    info: Box<UpdateInfo>,
}

/// GitHub Releases, or the folder in `MERITAX_UPDATES`, which the installer test uses.
fn source() -> Box<dyn UpdateSource> {
    match std::env::var_os("MERITAX_UPDATES") {
        Some(folder) if !folder.is_empty() => Box::new(FileSource::new(PathBuf::from(folder))),
        _ => Box::new(GithubSource::new(REPOSITORY, None, false)),
    }
}

fn manager() -> Result<UpdateManager, Error> {
    UpdateManager::new_boxed(source(), None, None)
}

/// Whether the installer put this program here. Only then can it be updated.
pub fn is_installed() -> bool {
    manager().is_ok()
}

/// Looks for a newer version. Uses the network.
pub fn find() -> Result<Option<Update>, Error> {
    let manager = manager()?;
    Ok(match manager.check_for_updates()? {
        UpdateCheck::UpdateAvailable(info) => Some(Update { manager, info }),
        UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty => None,
    })
}

impl Update {
    pub fn version(&self) -> &str {
        &self.info.TargetFullRelease.Version
    }

    /// Downloads the new version and checks its checksum.
    pub fn download(&self) -> Result<(), Error> {
        self.manager.download_updates(&self.info, None)
    }

    /// Starts the updater, which waits until this program has closed, replaces it and starts
    /// it again. The caller has to close the program.
    pub fn install_after_exit(&self) -> Result<(), Error> {
        let no_arguments: [&str; 0] = [];
        self.manager
            .wait_exit_then_apply_updates(&*self.info, false, true, no_arguments)
    }
}
