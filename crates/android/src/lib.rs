//! Where Android starts the app.
#![cfg(target_os = "android")]

use meritax_app::{controller, platform};
use slint::android::AndroidApp;

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    let folder = app.internal_data_path();
    let started = platform::start(&app).map_err(|e| e.to_string());
    slint::android::init(app).expect("the window system starts");
    if let Some(folder) = folder {
        let result = match started {
            Ok(()) => controller::run_at(&folder.join("meritax.db"), false),
            Err(message) => controller::show_error(message),
        };
        if let Err(e) = result {
            eprintln!("meritax stopped: {e}");
        }
    }
    // The window system can start only once per process, and Android would reuse this one.
    std::process::exit(0);
}
