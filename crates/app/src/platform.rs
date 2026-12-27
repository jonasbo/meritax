//! The few things that need Windows or Android itself. Other systems get stand-ins, so the app
//! can be developed and tested there.

#[cfg(target_os = "android")]
mod android;

#[cfg(target_os = "android")]
pub use android::*;

#[cfg(not(target_os = "android"))]
pub use desktop::*;

#[cfg(windows)]
pub use win::*;

#[cfg(not(windows))]
pub use dev::*;

/// Starts without a window, as Windows does at sign-in.
pub const TRAY_ARGUMENT: &str = "--tray";

/// A name for a kind of file, and its extensions.
pub type FileKind<'a> = (&'a str, &'a [&'a str]);

#[cfg(not(target_os = "android"))]
mod desktop {
    use std::io;
    use std::path::{Path, PathBuf};

    use super::FileKind;

    /// Whether this is the phone app: it shows what the PC shares and changes nothing.
    pub const PHONE: bool = false;

    /// Asks which file to open.
    pub fn pick_file(window: &slint::Window, title: &str, kind: FileKind) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title(title)
            .add_filter(kind.0, kind.1)
            .set_parent(&window.window_handle())
            .pick_file()
    }

    /// Asks where to save a file, starting in `folder`.
    pub fn save_file(
        window: &slint::Window,
        title: &str,
        kind: FileKind,
        name: &str,
        folder: Option<&Path>,
    ) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new()
            .set_title(title)
            .add_filter(kind.0, kind.1)
            .set_file_name(name)
            .set_parent(&window.window_handle());
        if let Some(folder) = folder {
            dialog = dialog.set_directory(folder);
        }
        dialog.save_file()
    }

    /// Asks for the shared file. The phone screens can be tried out here with a path in
    /// `MERITAX_SHARED`.
    pub fn pick_shared_file() -> io::Result<Option<String>> {
        Ok(std::env::var("MERITAX_SHARED").ok())
    }

    /// Only the phone has a widget and stops working in the background.
    pub fn update_widget() {}

    pub fn in_use() -> bool {
        true
    }

    pub fn on_visibility(_changed: impl Fn(bool) + Send + Sync + 'static) {}

    /// Only the phone app has a lock.
    pub fn can_unlock() -> bool {
        false
    }

    pub fn asks_on_top() -> bool {
        true
    }

    pub fn unlock() -> bool {
        true
    }

    pub fn hide_from_recents(_hide: bool) {}

    pub fn read_shared_file(file: &str) -> io::Result<Vec<u8>> {
        std::fs::read(file)
    }
}

#[cfg(windows)]
mod win {
    use std::io;
    use std::path::Path;
    use std::ptr::{null, null_mut};
    use std::thread;

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::System::Registry::*;
    use windows_sys::Win32::System::Threading::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// Whether the app has a tray icon and can start with the system.
    pub const TRAY: bool = true;

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Where Windows keeps the user's choices from Task Manager and Settings.
    const APPROVED: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const NAME: &str = "meritax";
    const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// Held by the only running copy for a database.
    pub struct Instance {
        /// Signalled when another copy is started. A number, because a pointer can't be sent.
        shown: usize,
    }

    /// `None` if another copy already has this database open. That copy then shows its
    /// window, unless this one was started `quiet`.
    pub fn only_instance(database: &Path, quiet: bool) -> Option<Instance> {
        // a backslash is not allowed in these names
        let database = database.display().to_string().to_lowercase();
        let name = |kind| {
            wide(&format!(
                r"Local\meritax.{kind}.{}",
                database.replace('\\', "/")
            ))
        };
        // SAFETY: both names end with a zero, and both handles live as long as the process.
        unsafe {
            let shown = CreateEventW(null(), 0, 0, name("show").as_ptr());
            let owner = CreateMutexW(null(), 1, name("owner").as_ptr());
            if !owner.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
                if !quiet {
                    AllowSetForegroundWindow(ASFW_ANY);
                    SetEvent(shown);
                }
                return None;
            }
            Some(Instance {
                shown: shown as usize,
            })
        }
    }

    impl Instance {
        /// Runs `show` on a thread of its own whenever another copy is started.
        pub fn on_show(self, show: impl Fn() + Send + 'static) {
            thread::spawn(move || {
                // SAFETY: the handle lives as long as the process; an invalid one ends the loop.
                while unsafe { WaitForSingleObject(self.shown as HANDLE, INFINITE) }
                    == WAIT_OBJECT_0
                {
                    show();
                }
            });
        }
    }

    fn check(status: WIN32_ERROR) -> io::Result<()> {
        match status {
            ERROR_SUCCESS => Ok(()),
            code => Err(io::Error::from_raw_os_error(code as i32)),
        }
    }

    fn set_registry(key: &str, name: &str, value: &str) -> io::Result<()> {
        let value = wide(value);
        // SAFETY: all strings end with a zero and the size matches the buffer.
        check(unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(key).as_ptr(),
                wide(name).as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                size_of_val(&value[..]) as u32,
            )
        })
    }

    fn delete_registry(key: &str, name: &str) -> io::Result<()> {
        // SAFETY: both strings end with a zero.
        let status = unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr())
        };
        match status {
            ERROR_FILE_NOT_FOUND => Ok(()),
            status => check(status),
        }
    }

    fn read_registry(key: &str, name: &str, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
        let mut data = vec![0u8; 4096];
        let mut size = data.len() as u32;
        // SAFETY: the strings end with a zero and the size matches the buffer.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(key).as_ptr(),
                wide(name).as_ptr(),
                kind,
                null_mut(),
                data.as_mut_ptr().cast(),
                &mut size,
            )
        };
        data.truncate(size as usize);
        (status == ERROR_SUCCESS).then_some(data)
    }

    fn startup_command() -> io::Result<String> {
        let program = std::env::current_exe()?;
        Ok(format!(
            "\"{}\" {}",
            program.display(),
            super::TRAY_ARGUMENT
        ))
    }

    /// Whether the startup entry is for this program and not for another copy.
    fn registered() -> bool {
        let Ok(command) = startup_command() else {
            return false;
        };
        let expected: Vec<u8> = wide(&command)
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        read_registry(RUN, NAME, RRF_RT_REG_SZ) == Some(expected)
    }

    /// Whether Windows starts this program at sign-in. Off if disabled in Task Manager.
    pub fn starts_with_system() -> bool {
        // the first byte is odd for disabled entries
        let disabled = read_registry(APPROVED, NAME, RRF_RT_REG_BINARY)
            .is_some_and(|state| state.first().is_some_and(|b| b & 1 == 1));
        !disabled && registered()
    }

    pub fn start_with_system(on: bool) -> io::Result<()> {
        if !on {
            return delete_registry(RUN, NAME);
        }
        set_registry(RUN, NAME, &startup_command()?)?;
        delete_registry(APPROVED, NAME)
    }

    /// Removes the startup entry when this copy is uninstalled.
    pub fn forget_startup() {
        if registered() {
            // nobody is left to tell about a failure
            let _ = delete_registry(RUN, NAME);
            let _ = delete_registry(APPROVED, NAME);
        }
    }

    /// Whether the taskbar is dark, which Windows keeps apart from the colour of apps.
    pub fn dark_taskbar() -> bool {
        // Windows 10 and 11 have a dark one until the user chooses otherwise
        read_registry(PERSONALIZE, "SystemUsesLightTheme", RRF_RT_REG_DWORD)
            .is_none_or(|value| value.first() != Some(&1))
    }

    /// Puts a window in front of the others, also when it was minimized.
    pub fn bring_to_front(window: &slint::Window) {
        window.set_minimized(false);
        let window = window.window_handle();
        let Ok(handle) = window.window_handle() else {
            return;
        };
        if let RawWindowHandle::Win32(handle) = handle.as_raw() {
            // SAFETY: Windows checks the handle.
            unsafe { SetForegroundWindow(handle.hwnd.get() as HWND) };
        }
    }

    /// The width of a tray icon in pixels.
    pub fn tray_icon_size() -> u32 {
        // SAFETY: only reads a number; 0 on failure.
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
        u32::try_from(size).unwrap_or_default().clamp(16, 64)
    }
}

#[cfg(not(windows))]
mod dev {
    use std::io;
    use std::path::Path;

    pub const TRAY: bool = false;

    pub struct Instance;

    pub fn only_instance(_database: &Path, _quiet: bool) -> Option<Instance> {
        Some(Instance)
    }

    impl Instance {
        pub fn on_show(self, _show: impl Fn() + Send + 'static) {}
    }

    pub fn starts_with_system() -> bool {
        false
    }

    pub fn start_with_system(_on: bool) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn bring_to_front(window: &slint::Window) {
        window.set_minimized(false);
    }

    pub fn tray_icon_size() -> u32 {
        16
    }

    pub fn dark_taskbar() -> bool {
        true
    }
}
