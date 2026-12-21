#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use meritax_app::controller;

fn main() -> Result<(), slint::PlatformError> {
    controller::run()
}
