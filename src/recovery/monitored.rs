use super::{ReadFailure, Source};
use std::{io, sync::mpsc, thread, time::Duration};

type Reply = Result<Vec<u8>, ReadFailure>;
type Worker = (mpsc::Sender<(u64, usize)>, mpsc::Receiver<Reply>);

/// Keeps the caller responsive if the source stops returning. A timed-out
/// worker owns only its source and temporary buffer. It can never write output.
pub struct MonitoredSource {
    worker: Option<Worker>,
    deadline: Duration,
}

impl MonitoredSource {
    pub fn new(mut source: impl Source + Send + 'static, deadline: Duration) -> io::Result<Self> {
        let (requests, input) = mpsc::channel();
        let (output, replies) = mpsc::channel();
        thread::Builder::new()
            .name("rescue-reader".into())
            .spawn(move || {
                while let Ok((offset, len)) = input.recv() {
                    let mut buffer = vec![0; len];
                    let result = source.read(offset, &mut buffer).map(|()| buffer);
                    if output.send(result).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            worker: Some((requests, replies)),
            deadline,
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
                self.worker = None;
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
