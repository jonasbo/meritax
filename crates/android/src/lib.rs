//! Where Android starts the app, and its widget.
#![cfg(target_os = "android")]

use std::path::PathBuf;

use jni::EnvUnowned;
use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JByteArray, JClass, JObjectArray, JString};
use meritax_app::controller::widget;
use meritax_app::view::Tone;
use meritax_app::{controller, platform};
use slint::android::AndroidApp;

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    let folder = app.internal_data_path();
    let started = platform::start(&app).map_err(|e| e.to_string());
    slint::android::init_with_event_listener(app, platform::event)
        .expect("the window system starts");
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

// The native methods of Portfolio.java. An error becomes a Java exception.

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error(transparent)]
    Java(#[from] jni::errors::Error),
    #[error("{0}")]
    Portfolio(String),
}

type Result<T> = std::result::Result<T, Error>;

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
extern "system" fn Java_io_github_jonasbo_meritax_Portfolio_glance<'a>(
    mut env: EnvUnowned<'a>,
    _class: JClass<'a>,
    database: JString<'a>,
) -> JObjectArray<'a, JString<'a>> {
    env.with_env(|env| -> Result<_> {
        let database = PathBuf::from(database.try_to_string(env)?);
        let glance = widget::glance(&database).map_err(Error::Portfolio)?;
        let sign = match glance.tone {
            _ if glance.outdated => "?",
            Tone::Positive => "+",
            Tone::Negative => "-",
            _ => "",
        };
        let wait = glance.wait.map_or(String::new(), |wait| wait.to_string());
        let texts = [&glance.percent, &glance.amount, sign, &wait];
        let empty = env.new_string("")?;
        let array = JObjectArray::<JString>::new(env, texts.len(), &empty)?;
        for (i, text) in texts.into_iter().enumerate() {
            let text = env.new_string(text)?;
            array.set_element(env, i, &text)?;
        }
        Ok(array)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
extern "system" fn Java_io_github_jonasbo_meritax_Portfolio_sharedFile<'a>(
    mut env: EnvUnowned<'a>,
    _class: JClass<'a>,
    database: JString<'a>,
) -> JString<'a> {
    env.with_env(|env| -> Result<_> {
        let database = PathBuf::from(database.try_to_string(env)?);
        match widget::shared_file(&database) {
            Some(file) => Ok(env.new_string(file)?),
            None => Ok(JString::null()),
        }
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
extern "system" fn Java_io_github_jonasbo_meritax_Portfolio_refresh<'a>(
    mut env: EnvUnowned<'a>,
    _class: JClass<'a>,
    database: JString<'a>,
    shared: JByteArray<'a>,
) {
    env.with_env(|env| -> Result<_> {
        let database = PathBuf::from(database.try_to_string(env)?);
        let shared = if shared.is_null() {
            None
        } else {
            Some(env.convert_byte_array(&shared)?)
        };
        widget::refresh(&database, shared).map_err(Error::Portfolio)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
