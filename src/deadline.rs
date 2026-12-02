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

/// One worker owns the device and accepts at most one request at a time.
/// After a timeout it can never accept another request or publish its result.
pub(crate) struct Worker<Request, Reply> {
    inbox: Option<mpsc::Sender<Request>>,
    replies: mpsc::Receiver<Reply>,
    abandoned: Arc<AtomicBool>,
    deadline: Duration,
    name: &'static str,
    #[cfg(windows)]
    thread: Option<thread::JoinHandle<()>>,
}

impl<Request: Send + 'static, Reply: Send + 'static> Worker<Request, Reply> {
    pub(crate) fn new(
        name: &'static str,
        deadline: Duration,
        mut run: impl FnMut(Request) -> Reply + Send + 'static,
    ) -> io::Result<Self> {
        let (inbox, input) = mpsc::channel();
        let (reply, replies) = mpsc::channel();
        let abandoned = Arc::new(AtomicBool::new(false));
        let worker_abandoned = abandoned.clone();
        let worker_thread = thread::Builder::new().name(name.into()).spawn(move || {
            while let Ok(request) = input.recv() {
                if worker_abandoned.load(Ordering::Acquire) {
                    break;
                }
                let result = run(request);
                if worker_abandoned.load(Ordering::Acquire) || reply.send(result).is_err() {
                    break;
                }
            }
        })?;
        #[cfg(not(windows))]
        drop(worker_thread);
        Ok(Self {
            inbox: Some(inbox),
            replies,
            abandoned,
            deadline,
            name,
            #[cfg(windows)]
            thread: Some(worker_thread),
        })
    }

    pub(crate) fn call(&mut self, request: Request) -> io::Result<Reply> {
        let lost = || io::Error::other(format!("{} unavailable", self.name));
        self.inbox
            .as_ref()
            .ok_or_else(lost)?
            .send(request)
            .map_err(|_| lost())?;
        match self.replies.recv_timeout(self.deadline) {
            Ok(result) => Ok(result),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.abandoned.store(true, Ordering::Release);
                self.inbox = None;
                #[cfg(windows)]
                if let Some(worker) = self.thread.take() {
                    use std::os::windows::io::AsRawHandle;
                    use windows_sys::Win32::System::IO::CancelSynchronousIo;
                    // SAFETY: the worker owns its native handle. No later
                    // request can be queued, and cancellation does not wait
                    // for the driver to complete the original request.
                    unsafe { CancelSynchronousIo(worker.as_raw_handle()) };
                }
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("{} exceeded its deadline", self.name),
                ))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(lost()),
        }
    }
}

impl<Request, Reply> Drop for Worker<Request, Reply> {
    fn drop(&mut self) {
        self.abandoned.store(true, Ordering::Release);
    }
}
