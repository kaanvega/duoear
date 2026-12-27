//! The event loop's timer. tao's `WaitUntil` wakes a millisecond early and
//! spins on the UI thread until the time has come, about 60 times a second
//! while the window is open. A thread on a high-resolution waitable timer
//! sleeps exactly instead, and the loop itself only ever waits for events.

#[cfg(windows)]
mod imp {
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::Instant;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Threading::{
        CreateEventW, CreateWaitableTimerExW, SetEvent, SetWaitableTimer, WaitForMultipleObjects,
        WaitForSingleObject, INFINITE,
    };

    /// `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` (Windows 10 1803).
    const HIGH_RESOLUTION: u32 = 2;
    const TIMER_ALL_ACCESS: u32 = 0x001F_0003;

    struct Inner {
        deadline: Mutex<Option<Instant>>,
        /// Signalled when the deadline changed.
        changed: HANDLE,
        timer: HANDLE,
    }

    // SAFETY: kernel event and timer handles may be used from any thread; they
    // are never closed (the thread lives as long as the process).
    unsafe impl Send for Inner {}
    // SAFETY: as above.
    unsafe impl Sync for Inner {}

    impl Inner {
        fn deadline(&self) -> MutexGuard<'_, Option<Instant>> {
            self.deadline.lock().unwrap_or_else(|e| e.into_inner())
        }
    }

    pub struct Alarm(Arc<Inner>);

    impl Alarm {
        /// `ring` runs on the alarm's thread when a deadline is reached.
        /// `None` when the timer could not be set up.
        pub fn new(ring: impl Fn() + Send + 'static) -> Option<Alarm> {
            // SAFETY: unnamed objects with default security.
            let (changed, timer) = unsafe {
                let changed = CreateEventW(None, false, false, PCWSTR::null()).ok()?;
                let timer = CreateWaitableTimerExW(None, PCWSTR::null(), HIGH_RESOLUTION, TIMER_ALL_ACCESS)
                    .or_else(|_| CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS))
                    .ok()?;
                (changed, timer)
            };
            let inner = Arc::new(Inner { deadline: Mutex::new(None), changed, timer });
            let theirs = inner.clone();
            std::thread::Builder::new().name("duoear-alarm".into()).spawn(move || run(&theirs, ring)).ok()?;
            Some(Alarm(inner))
        }

        /// Rings at `at` (once), instead of at whatever was set before; `None`: not at all.
        pub fn set(&self, at: Option<Instant>) {
            let mut deadline = self.0.deadline();
            if *deadline != at {
                *deadline = at;
                drop(deadline);
                // SAFETY: the event is never closed.
                let _ = unsafe { SetEvent(self.0.changed) };
            }
        }
    }

    fn run(inner: &Inner, ring: impl Fn()) {
        loop {
            let at = {
                let mut deadline = inner.deadline();
                if deadline.is_some_and(|t| t <= Instant::now()) {
                    *deadline = None;
                    drop(deadline);
                    ring();
                    continue;
                }
                *deadline
            };
            // SAFETY: both handles are never closed; a negative due time is
            // relative, in units of 100 ns.
            let waited = unsafe {
                match at {
                    Some(at) => {
                        let left = at.saturating_duration_since(Instant::now());
                        let due = -((left.as_nanos() / 100).max(1) as i64);
                        if SetWaitableTimer(inner.timer, &due, 0, None, None, false).is_err() {
                            return;
                        }
                        WaitForMultipleObjects(&[inner.changed, inner.timer], false, INFINITE)
                    }
                    None => WaitForSingleObject(inner.changed, INFINITE),
                }
            };
            // WAIT_FAILED: the handles are unusable.
            if waited.0 == u32::MAX {
                return;
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::mpsc;
        use std::time::Duration;

        #[test]
        fn rings_once_at_the_latest_deadline_and_not_early() {
            let (tx, rx) = mpsc::channel();
            let alarm = Alarm::new(move || {
                let _ = tx.send(Instant::now());
            })
            .unwrap();
            // A later deadline is replaced by an earlier one.
            alarm.set(Some(Instant::now() + Duration::from_secs(30)));
            let at = Instant::now() + Duration::from_millis(20);
            alarm.set(Some(at));
            let rang = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(rang >= at);
            assert!(rx.recv_timeout(Duration::from_millis(100)).is_err(), "only once");
            alarm.set(Some(Instant::now() + Duration::from_millis(20)));
            alarm.set(None);
            assert!(rx.recv_timeout(Duration::from_millis(100)).is_err(), "called off");
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::time::Instant;

    /// Elsewhere the event loop's own timer is used.
    pub struct Alarm;

    impl Alarm {
        pub fn new(_ring: impl Fn() + Send + 'static) -> Option<Alarm> {
            None
        }

        pub fn set(&self, _at: Option<Instant>) {}
    }
}

pub use imp::Alarm;
