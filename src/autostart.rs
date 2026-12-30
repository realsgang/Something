//! Starting with Windows: the current user's `Run` registry key, which needs no administrator
//! rights. The registry is the only record of the setting, so it also shows what was changed
//! elsewhere (Task Manager's "Startup apps").

/// Starts without showing the window, only the notification area icon.
pub const BACKGROUND_ARG: &str = "--background";

#[cfg(windows)]
pub use platform::{Cloak, cancel_composition, is_enabled, is_shown, set_enabled, window_of};

#[cfg(windows)]
mod platform {
    use super::BACKGROUND_ARG;
    use std::io;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };

    const VALUE: &str = "Something";

    /// Where startup programs are kept.
    struct Keys {
        /// The command lines Windows runs when the user signs in.
        run: &'static str,
        /// What Task Manager was told about them: an odd first byte means turned off.
        approved: &'static str,
    }

    const KEYS: Keys = Keys {
        run: r"Software\Microsoft\Windows\CurrentVersion\Run",
        approved: r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn command() -> io::Result<String> {
        Ok(format!("\"{}\" {BACKGROUND_ARG}", std::env::current_exe()?.display()))
    }

    /// Whether this very executable starts with Windows.
    pub fn is_enabled() -> bool {
        command().is_ok_and(|command| KEYS.is_enabled(&command))
    }

    pub fn set_enabled(on: bool) -> io::Result<()> {
        if on { KEYS.enable(&command()?) } else { KEYS.disable() }
    }

    impl Keys {
        fn is_enabled(&self, command: &str) -> bool {
            // Longer than any path Windows starts a program from; a longer value is not ours.
            let mut text = [0u16; 2048];
            let mut size = size_of_val(&text) as u32;
            let (key, value) = (wide(self.run), wide(VALUE));
            // SAFETY: the names are NUL-terminated and outlive the call, and `size` is the size of
            // `text` in bytes.
            let result = unsafe {
                RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, null_mut(), text.as_mut_ptr().cast(), &mut size)
            };
            if result != ERROR_SUCCESS {
                return false;
            }
            let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
            String::from_utf16_lossy(&text[..len]).eq_ignore_ascii_case(command) && !self.turned_off()
        }

        /// Turned off in Task Manager or Windows Settings, which leave the `Run` value alone.
        fn turned_off(&self) -> bool {
            let mut data = [0u8; 64];
            let mut size = data.len() as u32;
            let (key, value) = (wide(self.approved), wide(VALUE));
            // SAFETY: as in `is_enabled`.
            let result = unsafe {
                RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_BINARY, null_mut(), data.as_mut_ptr().cast(), &mut size)
            };
            result == ERROR_SUCCESS && size > 0 && data[0] & 1 == 1
        }

        fn enable(&self, command: &str) -> io::Result<()> {
            // Otherwise a "disabled" from Task Manager would silently win over the user's choice.
            remove(self.approved)?;
            let (key, value, data) = (wide(self.run), wide(VALUE), wide(command));
            // SAFETY: the names and the data are NUL-terminated and outlive the call; the size is
            // that of the data in bytes, its NUL included.
            let result = unsafe {
                RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), REG_SZ, data.as_ptr().cast(), size_of_val(&data[..]) as u32)
            };
            check(result)
        }

        fn disable(&self) -> io::Result<()> {
            remove(self.run)?;
            remove(self.approved)
        }
    }

    /// Removes our value from `key`; one that is not there is fine.
    fn remove(key: &str) -> io::Result<()> {
        let (key, value) = (wide(key), wide(VALUE));
        // SAFETY: the names are NUL-terminated and outlive the call.
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            result => check(result),
        }
    }

    fn check(result: u32) -> io::Result<()> {
        if result == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(result as i32)) }
    }

    /// Keeps a window off the screen until dropped, although it counts as shown. `eframe` always
    /// shows the main window once its first frame is painted, and the quick search bar needs that
    /// frame; without this the window would flash up at every sign-in. Closing the window uses it
    /// as well, to empty the search unseen: a hidden window is not painted.
    pub struct Cloak(HWND);

    /// The handle of the main window.
    pub fn window_of(cc: &eframe::CreationContext<'_>) -> Option<isize> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::Win32(window) = cc.window_handle().ok()?.as_raw() else { return None };
        Some(window.hwnd.get())
    }

    /// Whether `window` is shown: also when it is cloaked, minimized or behind others.
    pub fn is_shown(window: isize) -> bool {
        // SAFETY: plain call; it is false for a window that is gone.
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(window as HWND) != 0 }
    }

    /// Drops the syllable the input method is still composing in `window`, on its thread. When
    /// the window loses the focus, the input method would type it.
    pub fn cancel_composition(window: isize) {
        use windows_sys::Win32::UI::Input::Ime::{CPS_CANCEL, ImmGetContext, ImmNotifyIME, ImmReleaseContext, NI_COMPOSITIONSTR};
        // SAFETY: plain calls; the context is released where it was taken.
        unsafe {
            let context = ImmGetContext(window as HWND);
            if !context.is_null() {
                ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                ImmReleaseContext(window as HWND, context);
            }
        }
    }

    impl Cloak {
        pub fn new(window: isize) -> Cloak {
            let cloak = Cloak(window as HWND);
            cloak.set(true);
            cloak
        }

        fn set(&self, on: bool) {
            let on = i32::from(on);
            // SAFETY: the attribute is a BOOL, which `on` is; the call fails harmlessly when the
            // window is gone.
            unsafe {
                DwmSetWindowAttribute(self.0, DWMWA_CLOAK as u32, (&raw const on).cast(), size_of::<i32>() as u32);
            }
        }
    }

    impl Drop for Cloak {
        fn drop(&mut self) {
            self.set(false);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::System::Registry::{REG_BINARY, RegDeleteTreeW};

        /// Under a key of its own, so the user's startup programs are never touched.
        #[test]
        fn startup_is_turned_on_and_off() {
            struct Cleanup(String);
            impl Drop for Cleanup {
                fn drop(&mut self) {
                    let key = wide(&self.0);
                    // SAFETY: the name is NUL-terminated and outlives the call.
                    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) };
                }
            }
            let root = format!(r"Software\Something-test-{}", std::process::id());
            let _cleanup = Cleanup(root.clone());
            let keys = Keys { run: format!(r"{root}\Run").leak(), approved: format!(r"{root}\Approved").leak() };
            let command = r#""C:\Program Files\Something\Something.exe" --background"#;

            assert!(!keys.is_enabled(command));
            keys.disable().unwrap();
            keys.enable(command).unwrap();
            assert!(keys.is_enabled(command));
            // A copy elsewhere is another program.
            assert!(!keys.is_enabled(r#""C:\Old\Something.exe" --background"#));

            let set_approved = |first: u8| {
                let (key, value, data) = (wide(keys.approved), wide(VALUE), [first, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
                // SAFETY: the names are NUL-terminated, and all three outlive the call.
                check(unsafe {
                    RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), REG_BINARY, data.as_ptr().cast(), data.len() as u32)
                })
                .unwrap();
            };
            set_approved(2);
            assert!(keys.is_enabled(command));
            set_approved(3);
            assert!(!keys.is_enabled(command), "turned off in Task Manager");
            keys.enable(command).unwrap();
            assert!(keys.is_enabled(command));
            keys.disable().unwrap();
            assert!(!keys.is_enabled(command));
            // Reading a missing value leaves no trace of an empty name either.
            // SAFETY: a null data pointer only asks whether the value exists.
            let left = unsafe {
                RegGetValueW(HKEY_CURRENT_USER, wide(keys.run).as_ptr(), wide(VALUE).as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), null_mut())
            };
            assert_eq!(left, ERROR_FILE_NOT_FOUND);
        }
    }
}
