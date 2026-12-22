//! Keeps Windows from going to sleep while translations run. The display may still
//! turn off. The request is held by a dedicated thread, because Windows ties a
//! continuous execution state to the thread that set it.

use std::sync::mpsc;
use std::thread::JoinHandle;

/// Number of translations that currently need the computer awake.
#[derive(Debug, Default, PartialEq, Eq)]
struct HolderCount(usize);

impl HolderCount {
    /// Returns true when this is the first holder.
    fn acquire(&mut self) -> bool {
        self.0 += 1;
        self.0 == 1
    }

    /// Returns true when the last holder was released.
    fn release(&mut self) -> bool {
        if self.0 == 0 {
            return false;
        }
        self.0 -= 1;
        self.0 == 0
    }
}

#[derive(Debug, Default)]
pub struct KeepAwake {
    holders: HolderCount,
    blocker: Option<SleepBlocker>,
}

impl KeepAwake {
    pub fn acquire(&mut self) {
        if self.holders.acquire() {
            self.blocker = SleepBlocker::start();
        }
    }

    pub fn release(&mut self) {
        if self.holders.release() {
            self.blocker = None;
        }
    }

    /// Releases every holder, for app exit.
    pub fn release_all(&mut self) {
        self.holders = HolderCount::default();
        self.blocker = None;
    }

    pub fn is_active(&self) -> bool {
        self.blocker.is_some()
    }
}

/// The guard thread. Dropping it ends the request and waits for the thread to exit.
#[derive(Debug)]
struct SleepBlocker {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl SleepBlocker {
    fn start() -> Option<Self> {
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("kotone-keep-awake".to_string())
            .spawn(move || {
                set_system_required(true);
                // Returns when the sender is dropped.
                let _ = stopped.recv();
                set_system_required(false);
            });
        match thread {
            Ok(thread) => Some(Self {
                stop: Some(stop),
                thread: Some(thread),
            }),
            Err(error) => {
                eprintln!("[Kotone] Could not start the keep-awake thread: {error}");
                None
            }
        }
    }
}

impl Drop for SleepBlocker {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn set_system_required(required: bool) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::Power::{
            SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
        };

        let state = if required {
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED
        } else {
            ES_CONTINUOUS
        };
        // SAFETY: SetThreadExecutionState only changes this thread's execution state.
        if unsafe { SetThreadExecutionState(state) }.0 == 0 {
            eprintln!("[Kotone] Windows refused the keep-awake request (required: {required})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holder_count_reports_only_the_first_acquire_and_the_last_release() {
        let mut holders = HolderCount::default();

        assert!(holders.acquire());
        assert!(!holders.acquire());
        assert!(!holders.release());
        assert!(holders.release());
        assert!(
            !holders.release(),
            "releasing with no holder must not underflow"
        );
        assert_eq!(holders, HolderCount(0));
        assert!(holders.acquire(), "a new run after release starts again");
    }

    #[test]
    fn keep_awake_is_held_until_the_last_holder_or_exit_releases_it() {
        let mut keep_awake = KeepAwake::default();
        assert!(!keep_awake.is_active());

        keep_awake.acquire();
        keep_awake.acquire();
        keep_awake.release();
        assert!(keep_awake.is_active(), "one translation is still running");
        keep_awake.release();
        assert!(!keep_awake.is_active());

        keep_awake.acquire();
        keep_awake.release_all();
        assert!(!keep_awake.is_active());
        keep_awake.release();
        assert!(!keep_awake.is_active());
    }
}
