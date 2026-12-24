//! Finding and installing a newer version.

#[cfg(not(target_os = "android"))]
mod desktop;
#[cfg(target_os = "android")]
mod phone;

#[cfg(not(target_os = "android"))]
pub use desktop::*;
#[cfg(target_os = "android")]
pub use phone::*;

const REPOSITORY: &str = "https://github.com/jonasbo/meritax";
