//! What the phone does itself: choosing and reading the shared file, and opening a web page.
//! `MeritaxActivity.java` has the other side of these calls.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use jni::objects::{JByteArray, JObject, JString, JValue};
use jni::refs::Global;
use jni::strings::JNIStr;
use jni::{Env, JavaVM, jni_sig, jni_str};
use slint::android::AndroidApp;
use slint::android::android_activity::{MainEvent, PollEvent};

use super::FileKind;

pub const PHONE: bool = true;

static ACTIVITY: OnceLock<Global<JObject<'static>>> = OnceLock::new();

/// Remembers the activity to call. Needed once, before anything else here.
pub fn start(app: &AndroidApp) -> io::Result<()> {
    // SAFETY: android-activity gives a valid machine and activity, and the process ends with
    // the activity, so neither is used after it is gone.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr();
    let activity = vm
        .attach_current_thread(|env| -> jni::errors::Result<_> {
            // SAFETY: as above; this borrows the reference, and the global one is our own.
            let activity = unsafe { JObject::from_raw(env, activity.cast()) };
            env.new_global_ref(&activity)
        })
        .map_err(io::Error::other)?;
    let _ = ACTIVITY.set(activity);
    Ok(())
}

/// Calls the activity. A Java exception becomes an error with its message.
fn call<T>(f: impl FnOnce(&mut Env, &JObject<'static>) -> jni::errors::Result<T>) -> io::Result<T> {
    let activity = ACTIVITY.get().ok_or(io::ErrorKind::NotConnected)?;
    let vm = JavaVM::singleton().map_err(io::Error::other)?;
    vm.attach_current_thread(|env| {
        let result = f(env, activity);
        if env.exception_check() {
            env.exception_clear();
        }
        result
    })
    .map_err(io::Error::other)
}

/// Shows the system's file chooser and waits for the answer. Not for the thread of the window.
pub fn pick_shared_file() -> io::Result<Option<String>> {
    *choosing() = Some(Instant::now());
    call(|env, activity| {
        let sig = jni_sig!("()Ljava/lang/String;");
        let uri = env
            .call_method(activity, jni_str!("pickFile"), sig, &[])?
            .l()?;
        if uri.is_null() {
            return Ok(None);
        }
        let uri = JString::cast_local(env, uri)?;
        Ok(Some(uri.try_to_string(env)?))
    })
}

/// Reads the file from where it is now, such as a cloud drive. Can take a while.
pub fn read_shared_file(uri: &str) -> io::Result<Vec<u8>> {
    let bytes = call(|env, activity| {
        let uri = env.new_string(uri)?;
        let sig = jni_sig!("(Ljava/lang/String;)[B");
        let args = [JValue::Object(&uri)];
        let bytes = env
            .call_method(activity, jni_str!("readFile"), sig, &args)?
            .l()?;
        if bytes.is_null() {
            return Ok(None);
        }
        let bytes = JByteArray::cast_local(env, bytes)?;
        Ok(Some(env.convert_byte_array(&bytes)?))
    })?;
    bytes.ok_or_else(|| io::ErrorKind::NotFound.into())
}

/// Shows the data as it is now in the widget, if there is one.
pub fn update_widget() {
    // without the activity there is nobody looking, and the widget updates itself
    let _ = call(|env, activity| {
        env.call_method(activity, jni_str!("updateWidget"), jni_sig!("()V"), &[])?;
        Ok(())
    });
}

static IN_USE: AtomicBool = AtomicBool::new(false);
type Listener = Box<dyn Fn(bool) + Send + Sync>;
static VISIBILITY: OnceLock<Listener> = OnceLock::new();

/// Since when the user is choosing a file on the system's screen.
static CHOOSING: Mutex<Option<Instant>> = Mutex::new(None);
/// Longer than this counts as having left the app.
const LONGEST_CHOICE: Duration = Duration::from_secs(3 * 60);

/// Whether the user sees the app. In the background it does nothing by itself.
pub fn in_use() -> bool {
    IN_USE.load(Ordering::Relaxed)
}

/// Tells when the user comes back to the app or starts it, and when they leave it.
pub fn on_visibility(changed: impl Fn(bool) + Send + Sync + 'static) {
    let _ = VISIBILITY.set(Box::new(changed));
}

fn choosing() -> MutexGuard<'static, Option<Instant>> {
    CHOOSING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Has to get every event of the activity.
pub fn event(event: &PollEvent) {
    let tell = |visible| {
        if let Some(changed) = VISIBILITY.get() {
            changed(visible);
        }
    };
    match event {
        PollEvent::Main(MainEvent::Resume { .. }) => {
            IN_USE.store(true, Ordering::Relaxed);
            let chose = choosing().take();
            if chose.is_some_and(|since| since.elapsed() > LONGEST_CHOICE) {
                tell(false);
            }
            tell(true);
        }
        PollEvent::Main(MainEvent::Pause) => IN_USE.store(false, Ordering::Relaxed),
        // choosing a file is part of using the app
        PollEvent::Main(MainEvent::Stop) if choosing().is_none() => tell(false),
        _ => {}
    }
}

fn ask(method: &JNIStr) -> bool {
    call(|env, activity| env.call_method(activity, method, jni_sig!("()Z"), &[])?.z())
        .unwrap_or(false)
}

/// Whether the phone has a screen lock.
pub fn can_unlock() -> bool {
    ask(jni_str!("canUnlock"))
}

/// Whether the question for a fingerprint appears over the app, which then stays visible.
pub fn asks_on_top() -> bool {
    AndroidApp::sdk_version() >= 30
}

/// Asks for a fingerprint, or what else unlocks the phone, and waits for the answer. Not for the
/// thread of the window.
pub fn unlock() -> bool {
    ask(jni_str!("unlock"))
}

/// Whether the list of recent apps may show what is on the screen.
pub fn hide_from_recents(hide: bool) {
    // the app itself stays locked if this fails
    let _ = call(|env, activity| {
        let args = [JValue::Bool(hide)];
        env.call_method(
            activity,
            jni_str!("hideFromRecents"),
            jni_sig!("(Z)V"),
            &args,
        )?;
        Ok(())
    });
}

pub fn open_link(url: &str) -> io::Result<()> {
    call(|env, activity| {
        let url = env.new_string(url)?;
        let sig = jni_sig!("(Ljava/lang/String;)V");
        env.call_method(activity, jni_str!("openLink"), sig, &[JValue::Object(&url)])?;
        Ok(())
    })
}

/// The phone app has no screens that open other files.
pub fn pick_file(_window: &slint::Window, _title: &str, _kind: FileKind) -> Option<PathBuf> {
    None
}

pub fn save_file(
    _window: &slint::Window,
    _title: &str,
    _kind: FileKind,
    _name: &str,
    _folder: Option<&Path>,
) -> Option<PathBuf> {
    None
}
