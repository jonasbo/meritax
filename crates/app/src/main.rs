#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use meritax_app::controller;

fn main() -> Result<(), slint::PlatformError> {
    // First, because the installer and updater start the app with arguments of their own.
    velopack::VelopackApp::build().run();
    controller::run()
}
