use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

/// One worker owns the device and accepts at most one request at a time.
/// After a timeout it can never accept another request or publish its result.
pub(crate) struct Worker<Request, Reply> {
    inbox: Option<mpsc::Sender<Request>>,
    replies: mpsc::Receiver<Reply>,
    abandoned: Arc<AtomicBool>,
    removed: Option<Arc<AtomicBool>>,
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
            removed: None,
            deadline,
            name,
            #[cfg(windows)]
            thread: Some(worker_thread),
        })
    }

    pub(crate) fn watch_removal(mut self, removed: Option<Arc<AtomicBool>>) -> Self {
        self.removed = removed;
        self
    }

    fn device_removed(&self) -> bool {
        self.removed
            .as_ref()
            .is_some_and(|signal| signal.load(Ordering::Acquire))
    }

    pub(crate) fn call(&mut self, request: Request) -> io::Result<Reply> {
        if self.device_removed() {
            return self.cancel_for_removal();
        }
        let lost = || io::Error::other(format!("{} unavailable", self.name));
        self.inbox
            .as_ref()
            .ok_or_else(lost)?
            .send(request)
            .map_err(|_| lost())?;
        let start = Instant::now();
        loop {
            let remaining = self.deadline.saturating_sub(start.elapsed());
            let wait = if self.removed.is_some() {
                remaining.min(Duration::from_millis(50))
            } else {
                remaining
            };
            let result = self.replies.recv_timeout(wait);
            if self.device_removed() {
                return self.cancel_for_removal();
            }
            match result {
                Ok(result) => return Ok(result),
                Err(mpsc::RecvTimeoutError::Timeout) if start.elapsed() < self.deadline => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    self.cancel();
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("{} exceeded its deadline", self.name),
                    ));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(lost()),
            }
        }
    }

    fn cancel_for_removal(&mut self) -> io::Result<Reply> {
        self.cancel();
        Err(io::Error::new(
            io::ErrorKind::NotConnected,
            format!("{} device is being removed", self.name),
        ))
    }

    fn cancel(&mut self) {
        self.abandoned.store(true, Ordering::Release);
        self.inbox = None;
        #[cfg(windows)]
        if let Some(worker) = self.thread.take() {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::IO::CancelSynchronousIo;
            // SAFETY: the worker owns its native handle. No later request
            // can be queued, and cancellation does not wait for the original
            // request to complete.
            unsafe { CancelSynchronousIo(worker.as_raw_handle()) };
        }
    }
}

impl<Request, Reply> Drop for Worker<Request, Reply> {
    fn drop(&mut self) {
        self.abandoned.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_removal_interrupts_a_pending_request() {
        let (started, observe_start) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let flag = Arc::new(AtomicBool::new(false));
        let mut worker = Worker::new("test device", Duration::from_secs(5), move |()| {
            started.send(()).unwrap();
            let _ = gate.recv();
        })
        .unwrap()
        .watch_removal(Some(flag.clone()));
        let caller = thread::spawn(move || worker.call(()));
        observe_start.recv_timeout(Duration::from_secs(2)).unwrap();
        flag.store(true, Ordering::Release);
        let result = caller.join().unwrap();
        release.send(()).unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::NotConnected);
    }
}
