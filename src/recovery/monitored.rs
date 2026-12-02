use super::{ReadFailure, Source};
use crate::deadline::Worker;
use std::{io, time::Duration};

type Reply = Result<Vec<u8>, ReadFailure>;

/// Keeps the caller responsive if the source stops returning. The worker owns
/// only its source and temporary buffer. It can never write the destination.
pub struct MonitoredSource {
    worker: Worker<(u64, usize), Reply>,
}

impl MonitoredSource {
    pub fn new(mut source: impl Source + Send + 'static, deadline: Duration) -> io::Result<Self> {
        let removed = source.removal_signal();
        let worker = Worker::new("recovery read", deadline, move |(offset, len)| {
            let mut buffer = vec![0; len];
            source.read(offset, &mut buffer).map(|()| buffer)
        })?
        .watch_removal(removed);
        Ok(Self { worker })
    }
}

impl Source for MonitoredSource {
    fn read(&mut self, offset: u64, output: &mut [u8]) -> Result<(), ReadFailure> {
        let result = self
            .worker
            .call((offset, output.len()))
            .map_err(ReadFailure::Unavailable)??;
        output.copy_from_slice(&result);
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{io::Read, sync::mpsc};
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
