//! The phone looks for a newer release and opens its page; Android installs it from there.

pub use std::io::Error;

use super::REPOSITORY;
use crate::platform;

pub const CLOSES: bool = false;

const LATEST: &str = "https://api.github.com/repos/jonasbo/meritax/releases/latest";

#[derive(Clone)]
pub struct Update {
    version: String,
}

pub fn is_installed() -> bool {
    true
}

fn numbers(version: &str) -> Vec<u32> {
    version.split('.').filter_map(|n| n.parse().ok()).collect()
}

/// Looks for a release with an app that is newer than this one. Uses the network.
pub fn find() -> Result<Option<Update>, Error> {
    let mut answer = ureq::get(LATEST)
        .header("User-Agent", "meritax")
        .call()
        .map_err(Error::other)?;
    let release: serde_json::Value = answer.body_mut().read_json().map_err(Error::other)?;
    let has_app = release["assets"]
        .as_array()
        .is_some_and(|a| a.iter().any(|a| is_app(&a["name"])));
    let version = release["tag_name"].as_str().unwrap_or_default();
    let version = version.trim_start_matches('v');
    let newer = numbers(version) > numbers(env!("CARGO_PKG_VERSION"));
    Ok((has_app && newer).then(|| Update {
        version: version.into(),
    }))
}

fn is_app(name: &serde_json::Value) -> bool {
    name.as_str().is_some_and(|n| n.ends_with(".apk"))
}

impl Update {
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The browser does this.
    pub fn download(&self) -> Result<(), Error> {
        Ok(())
    }

    pub fn install_after_exit(&self) -> Result<(), Error> {
        platform::open_link(&format!("{REPOSITORY}/releases/tag/v{}", self.version))
    }
}
