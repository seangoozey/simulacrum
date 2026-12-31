//! Isolated discovery. Operations still revalidate identity on their own handles.
use super::{Disk, Inventory, inventory, usb_nvme_inventory};
use std::{
    env,
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const BASIC: &str = "--internal-disk-inventory";
const USB: &str = "--internal-usb-nvme-inventory";
const LIMIT: u64 = 4 * 1024 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
enum Reply {
    Inventory(Vec<Disk>, Vec<String>),
    Failure {
        message: String,
        denied: bool,
        timeout: bool,
    },
}

impl Reply {
    fn result(self) -> io::Result<Inventory> {
        match self {
            Self::Inventory(disks, errors) => Ok(Inventory {
                disks,
                unavailable: errors.into_iter().map(io::Error::other).collect(),
            }),
            Self::Failure {
                message,
                denied,
                timeout,
            } => Err(io::Error::new(
                if denied {
                    io::ErrorKind::PermissionDenied
                } else if timeout {
                    io::ErrorKind::TimedOut
                } else {
                    io::ErrorKind::Other
                },
                message,
            )),
        }
    }
}

// Only binaries that dispatch the worker protocol may re-execute themselves.
// Library consumers and Rust test harnesses do not implement this protocol.
static DISPATCHED: AtomicBool = AtomicBool::new(false);

pub(super) fn operation_inventory() -> io::Result<Inventory> {
    let current = if DISPATCHED.load(Ordering::Acquire) {
        discover(false)?
    } else {
        inventory()?
    };
    require_complete(current)
}

fn require_complete(current: Inventory) -> io::Result<Inventory> {
    if let Some(error) = current.unavailable.first() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Cannot verify disk identity with incomplete inventory ({error}). Refresh disks and retry."
            ),
        ));
    }
    Ok(current)
}

/// Dispatch before desktop initialization. Only the explicit USB mode uses passthrough.
pub fn discovery_worker() -> bool {
    DISPATCHED.store(true, Ordering::Release);
    let mut args = env::args_os().skip(1);
    if args.len() != 1 {
        return false;
    }
    let scan = match args.next().unwrap().to_str() {
        Some(BASIC) => inventory(),
        Some(USB) => usb_nvme_inventory(),
        _ => return false,
    };
    let reply = match scan {
        Ok(i) => Reply::Inventory(
            i.disks,
            i.unavailable.iter().map(ToString::to_string).collect(),
        ),
        Err(e) => Reply::Failure {
            message: e.to_string(),
            denied: e.kind() == io::ErrorKind::PermissionDenied,
            timeout: e.kind() == io::ErrorKind::TimedOut,
        },
    };
    let mut out = io::stdout().lock();
    if serde_json::to_writer(&mut out, &reply).is_ok() {
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }
    true
}

fn read_reply(input: impl Read) -> io::Result<Inventory> {
    // Never wait for EOF. A driver can hold the worker in process teardown.
    let mut frame = Vec::new();
    BufReader::new(input.take(LIMIT)).read_until(b'\n', &mut frame)?;
    if frame.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Incomplete disk discovery response",
        ));
    }
    serde_json::from_slice::<Reply>(&frame)?.result()
}

fn run(
    command: &mut Command,
    timeout: Duration,
    pending: &mut Option<Child>,
) -> io::Result<Inventory> {
    if let Some(child) = pending {
        // Consecutive source and destination checks can race normal worker exit.
        let start = Instant::now();
        while child.try_wait()?.is_none() {
            if start.elapsed() < Duration::from_millis(250) {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Previous disk scan is still stopping",
            ));
        }
        *pending = None;
    }
    let mut child = command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let pipe = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let result = thread::Builder::new()
        .name("disk-discovery-response".into())
        .spawn(move || {
            let _ = tx.send(read_reply(pipe));
        })
        .and_then(|_| match rx.recv_timeout(timeout) {
            Ok(reply) => reply,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Windows disk discovery timed out",
            )),
            Err(_) => Err(io::Error::other("Disk discovery stopped")),
        });
    // TerminateProcess requests cancellation but cannot guarantee driver completion.
    // Keep the handle so repeated refreshes cannot pile up blocked workers.
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = child.kill();
        *pending = Some(child);
    }
    result
}

/// Run a fresh scan in a copy of the calling CLI or desktop executable.
pub fn discover(usb: bool) -> io::Result<Inventory> {
    static PENDING: Mutex<Option<Child>> = Mutex::new(None);
    let mut pending = PENDING
        .try_lock()
        .map_err(|_| io::Error::other("Disk discovery already running"))?;
    run(
        Command::new(env::current_exe()?).arg(if usb { USB } else { BASIC }),
        Duration::from_secs(if usb { 23 } else { 7 }),
        &mut pending,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sleeper(script: &str) -> Command {
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
        cmd
    }

    #[test]
    fn silent_worker_times_out() {
        let start = Instant::now();
        let error = run(
            &mut sleeper("Start-Sleep 30"),
            Duration::from_millis(200),
            &mut None,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn partial_scan_survives_stalled_worker_exit() {
        let disk = Disk {
            number: 4,
            bytes: 4096,
            sector_bytes: 512,
            bus_type: 7,
            model: Some("bench\nmodel".to_owned()),
            fingerprint: Some([17; 32]),
            needs_usb_nvme: true,
            serial_digest: Some([29; 32]),
        };
        let line = serde_json::to_string(&Reply::Inventory(
            vec![disk],
            vec!["metadata timeout".into()],
        ))
        .unwrap();
        let mut cmd = sleeper(&format!("[Console]::WriteLine('{line}'); Start-Sleep 30"));
        let start = Instant::now();
        let mut pending = None;
        let result = run(&mut cmd, Duration::from_secs(8), &mut pending).unwrap();
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(result.disks[0].fingerprint, Some([17; 32]));
        assert!(result.disks[0].needs_usb_nvme);
        assert!(result.disks[0].serial_digest.is_none());
        assert_eq!(result.unavailable[0].to_string(), "metadata timeout");
        assert!(require_complete(result).is_err());
        assert!(pending.is_some());
    }

    #[test]
    fn rejects_truncated_reply_and_preserves_permission_failure() {
        assert!(read_reply(br#"{"Inventory":[[],[]]}"#.as_slice()).is_err());
        let mut bytes = serde_json::to_vec(&Reply::Failure {
            message: "admin required".into(),
            denied: true,
            timeout: false,
        })
        .unwrap();
        bytes.push(b'\n');
        assert_eq!(
            read_reply(bytes.as_slice()).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
