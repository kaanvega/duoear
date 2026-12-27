//! Single instance. Windows: a named mutex decides who is first; a second
//! launch signals a named event (the first instance then shows its window) and
//! exits. Other platforms: no-op (the OS already starts an app bundle once).

#[cfg(windows)]
mod imp {
    use windows::core::w;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject, INFINITE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

    /// Keeps the mutex (and the show-window event) alive for the whole run.
    pub struct Guard {
        mutex: HANDLE,
        show: HANDLE,
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            // SAFETY: `mutex` is owned exclusively by this guard and closed once.
            // `show` is shared with the detached waiter thread until process exit.
            let _ = unsafe { CloseHandle(self.mutex) };
        }
    }

    /// `Some` for the first instance. `None` when another instance is already
    /// running; it has been asked to show its window.
    pub fn acquire() -> Option<Guard> {
        // The event is created first so a second launch that wins the race
        // against our startup still finds it.
        let show = unsafe { CreateEventW(None, false, false, w!("Local\\DuoEar.ShowWindow")) }.ok()?;
        let Ok(mutex) = (unsafe { CreateMutexW(None, true, w!("Local\\DuoEar.SingleInstance")) }) else {
            let _ = unsafe { CloseHandle(show) };
            return None;
        };
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                // Let the first instance bring its window to the front.
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = SetEvent(show);
                let _ = CloseHandle(show);
                let _ = CloseHandle(mutex);
            }
            return None;
        }
        Some(Guard { mutex, show })
    }

    impl Guard {
        /// Calls `on_show` (from a helper thread) every time a second launch asks for the window.
        pub fn on_show_request(&self, on_show: impl Fn() + Send + 'static) {
            let show = self.show;
            let _ = std::thread::Builder::new().name("duoear-instance".into()).spawn(move || loop {
                // Result 0 = signalled; anything else means the handle is unusable, so stop.
                if unsafe { WaitForSingleObject(show, INFINITE) }.0 != 0 {
                    break;
                }
                on_show();
            });
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct Guard;

    pub fn acquire() -> Option<Guard> {
        Some(Guard)
    }

    impl Guard {
        pub fn on_show_request(&self, _on_show: impl Fn() + Send + 'static) {}
    }
}

pub use imp::{acquire, Guard};
