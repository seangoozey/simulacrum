use simulacrum::recovery::{Progress, RecoveryPhase};
use std::{ops::ControlFlow, time::Duration};

pub struct ConsoleProgress {
    last: Option<(RecoveryPhase, Duration)>,
    #[cfg(windows)]
    handler_installed: bool,
}

impl ConsoleProgress {
    pub fn new() -> Self {
        #[cfg(windows)]
        let handler_installed = {
            use std::sync::atomic::Ordering;
            use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
            CANCEL.store(false, Ordering::Release);
            // SAFETY: ctrl_handler is a static system callback and accesses
            // only a static atomic. Windows may call it on another thread.
            (unsafe { SetConsoleCtrlHandler(Some(ctrl_handler), 1) }) != 0
        };
        Self {
            last: None,
            #[cfg(windows)]
            handler_installed,
        }
    }

    pub fn observe(&mut self, current: Progress) -> ControlFlow<()> {
        #[cfg(windows)]
        if CANCEL.load(std::sync::atomic::Ordering::Acquire) {
            eprintln!("Pausing at the last committed checkpoint.");
            return ControlFlow::Break(());
        }
        if self.last.is_none_or(|(phase, elapsed)| {
            phase != current.phase
                || current.elapsed.saturating_sub(elapsed) >= Duration::from_secs(1)
        }) {
            let (phase, action) = match current.phase {
                RecoveryPhase::HashSource => ("Fingerprinting source", "Hashed"),
                RecoveryPhase::VerifyOutput => ("Checking saved blocks", "Verified"),
                RecoveryPhase::Sweep => ("Reading", "Recovered"),
                RecoveryPhase::Refine => ("Refining", "Recovered"),
                RecoveryPhase::RetryKnown => ("Retrying", "Recovered"),
            };
            let processed = current.processed_bytes();
            let percent = 100.0 * processed as f64 / current.total_bytes as f64;
            eprintln!(
                "{phase} at byte {}. {action} {processed} of {} bytes ({percent:.2}%).",
                current.next_offset, current.total_bytes
            );
            self.last = Some((current.phase, current.elapsed));
        }
        ControlFlow::Continue(())
    }
}

#[cfg(windows)]
static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
unsafe extern "system" fn ctrl_handler(event: u32) -> i32 {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    if matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        CANCEL.store(true, std::sync::atomic::Ordering::Release);
        1
    } else {
        0
    }
}

#[cfg(windows)]
impl Drop for ConsoleProgress {
    fn drop(&mut self) {
        if self.handler_installed {
            use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
            // SAFETY: the same static callback was registered by new.
            unsafe { SetConsoleCtrlHandler(Some(ctrl_handler), 0) };
        }
    }
}
