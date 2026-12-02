use super::{ReadFailure, Source};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

type Reply = Result<Vec<u8>, ReadFailure>;
type Worker = (mpsc::Sender<(u64, usize)>, mpsc::Receiver<Reply>);

/// Keeps the caller responsive if the source stops returning. A timed-out
/// worker owns only its source and temporary buffer. It can never write output.
pub struct MonitoredSource {
    worker: Option<Worker>,
    deadline: Duration,
    abandoned: Arc<AtomicBool>,
    #[cfg(windows)]
    thread: Option<thread::JoinHandle<()>>,
}

impl MonitoredSource {
    pub fn new(mut source: impl Source + Send + 'static, deadline: Duration) -> io::Result<Self> {
        let (requests, input) = mpsc::channel();
        let (output, replies) = mpsc::channel();
        let abandoned = Arc::new(AtomicBool::new(false));
        let worker_abandoned = abandoned.clone();
        let worker_thread =
            thread::Builder::new()
                .name("rescue-reader".into())
                .spawn(move || {
                    while let Ok((offset, len)) = input.recv() {
                        if worker_abandoned.load(Ordering::Acquire) {
                            break;
                        }
                        let mut buffer = vec![0; len];
                        if worker_abandoned.load(Ordering::Acquire) {
                            break;
                        }
                        let result = source.read(offset, &mut buffer).map(|()| buffer);
                        if output.send(result).is_err() {
                            break;
                        }
                    }
                })?;
        #[cfg(not(windows))]
        drop(worker_thread);
        Ok(Self {
            worker: Some((requests, replies)),
            deadline,
            abandoned,
            #[cfg(windows)]
            thread: Some(worker_thread),
        })
    }
}

impl Source for MonitoredSource {
    fn read(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), ReadFailure> {
        let lost = || ReadFailure::Unavailable(io::Error::other("recovery reader unavailable"));
        let (requests, replies) = self.worker.as_ref().ok_or_else(lost)?;
        requests.send((offset, buffer.len())).map_err(|_| lost())?;
        match replies.recv_timeout(self.deadline) {
            Ok(result) => {
                buffer.copy_from_slice(&result?);
                Ok(())
            }
            Err(error) => {
                self.abandoned.store(true, Ordering::Release);
                self.worker = None;
                #[cfg(windows)]
                if error == mpsc::RecvTimeoutError::Timeout {
                    self.cancel_windows_read();
                }
                Err(match error {
                    mpsc::RecvTimeoutError::Timeout => ReadFailure::Unavailable(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "recovery read exceeded its deadline",
                    )),
                    mpsc::RecvTimeoutError::Disconnected => lost(),
                })
            }
        }
    }
}

impl Drop for MonitoredSource {
    fn drop(&mut self) {
        self.abandoned.store(true, Ordering::Release);
    }
}

#[cfg(windows)]
impl MonitoredSource {
    fn cancel_windows_read(&mut self) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::IO::CancelSynchronousIo;

        if let Some(worker) = self.thread.take() {
            // SAFETY: worker retains ownership of the live thread handle. The
            // request queue is closed, so this thread cannot start a new read.
            // Windows may leave the original I/O pending after this call.
            unsafe { CancelSynchronousIo(worker.as_raw_handle()) };
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::Read;
    use windows_sys::Win32::Foundation::ERROR_OPERATION_ABORTED;

    struct BlockingPipe {
        reader: io::PipeReader,
        completed: mpsc::Sender<Option<i32>>,
    }

    impl Source for BlockingPipe {
        fn read(&mut self, _: u64, bytes: &mut [u8]) -> Result<(), ReadFailure> {
            let result = self.reader.read_exact(bytes);
            self.completed
                .send(result.as_ref().err().and_then(io::Error::raw_os_error))
                .unwrap();
            result.map_err(ReadFailure::Unavailable)
        }
    }

    #[test]
    fn deadline_requests_cancellation_of_pending_windows_io() {
        let (reader, writer) = io::pipe().unwrap();
        let (completed, observe) = mpsc::channel();
        let worker = BlockingPipe { reader, completed };
        let mut source = MonitoredSource::new(worker, Duration::from_millis(500)).unwrap();
        assert!(matches!(
            source.read(0, &mut [0; 512]),
            Err(ReadFailure::Unavailable(error)) if error.kind() == io::ErrorKind::TimedOut
        ));
        // Keep the write end open while waiting so the read can only complete
        // via cancellation. Close it on failure to let the worker exit.
        let completion = observe.recv_timeout(Duration::from_secs(2));
        drop(writer);
        assert_eq!(completion.unwrap(), Some(ERROR_OPERATION_ABORTED as i32));
    }
}
