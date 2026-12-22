#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use meritax_app::{controller, platform};

fn main() -> Result<(), slint::PlatformError> {
    // First, because the installer and updater start the app with arguments of their own.
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut installer = velopack::VelopackApp::build();
    #[cfg(windows)]
    {
        installer = installer.on_before_uninstall_fast_callback(|_| platform::forget_startup());
    }
    installer.run();

    let hidden = std::env::args().any(|a| a == platform::TRAY_ARGUMENT);
    controller::run(hidden)
}
