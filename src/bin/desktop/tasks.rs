use super::History;
use eframe::egui;
use simulacrum::{
    archive::Archive,
    operations::{RecoveryOptions, recover_raw_file, recover_windows_disk},
    recovery::{FileJob, Progress, Report},
    windows_disks::{DiskEvents, Inventory, inventory},
};
use std::{
    io,
    ops::ControlFlow,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(super) enum RecoverySource {
    RawFile(PathBuf),
    Disk {
        number: u32,
        fingerprint: [u8; 32],
        label: String,
    },
}

pub(super) enum Action {
    Recover {
        source: RecoverySource,
        job: PathBuf,
        options: RecoveryOptions,
    },
    Inspect(PathBuf),
    Export {
        job: PathBuf,
        destination: PathBuf,
        salvage: bool,
    },
    Verify(PathBuf),
    Restore {
        archive: PathBuf,
        destination: PathBuf,
        allow_partial: bool,
    },
}

impl Action {
    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Recover { .. } => "Disk recovery",
            Self::Inspect(_) => "Inspect recovery job",
            Self::Export { .. } => "Export recovery archive",
            Self::Verify(_) => "Verify archive",
            Self::Restore { .. } => "Restore archive to file",
        }
    }

    pub(super) fn stoppable(&self) -> bool {
        matches!(self, Self::Recover { .. })
    }

    fn execute(self, mut observe: impl FnMut(Progress) -> ControlFlow<()>) -> io::Result<Outcome> {
        match self {
            Self::Recover {
                source,
                job,
                options,
            } => {
                let label = match &source {
                    RecoverySource::RawFile(file) => file.display().to_string(),
                    RecoverySource::Disk { label, .. } => label.clone(),
                };
                let report = match source {
                    RecoverySource::RawFile(file) => {
                        recover_raw_file(&file, &job, options, &mut observe)
                    }
                    RecoverySource::Disk {
                        number,
                        fingerprint,
                        ..
                    } => recover_windows_disk(number, fingerprint, &job, options, &mut observe),
                }?;
                Ok(Outcome::Job {
                    subject: label,
                    path: job,
                    report,
                })
            }
            Self::Inspect(job) => {
                let report = FileJob::snapshot(&job)?.into_report();
                Ok(Outcome::Job {
                    subject: String::from("Recovery job"),
                    path: job,
                    report,
                })
            }
            Self::Export {
                job,
                destination,
                salvage,
            } => {
                let snapshot = if salvage {
                    FileJob::salvage_snapshot(&job)?
                } else {
                    FileJob::snapshot(&job)?
                };
                let name = snapshot.export(&destination)?;
                Ok(Outcome::Job {
                    subject: format!("Exported {name}"),
                    path: destination,
                    report: snapshot.into_report(),
                })
            }
            Self::Verify(directory) => {
                let archive = Archive::open(&directory)?;
                archive.verify()?;
                Ok(Outcome::Archive {
                    subject: "Archive verified",
                    path: directory,
                    recovered: archive.recovered(),
                    total: archive.size(),
                })
            }
            Self::Restore {
                archive,
                destination,
                allow_partial,
            } => {
                let archive = Archive::open(&archive)?;
                archive.restore(&destination, allow_partial)?;
                Ok(Outcome::Archive {
                    subject: "Verified raw file published",
                    path: destination,
                    recovered: archive.recovered(),
                    total: archive.size(),
                })
            }
        }
    }
}

pub(super) enum Outcome {
    PausedBeforeRecovery,
    Job {
        subject: String,
        path: PathBuf,
        report: Report,
    },
    Archive {
        subject: &'static str,
        path: PathBuf,
        recovered: u64,
        total: u64,
    },
}

pub(super) enum Event {
    Progress(Progress),
    Remembered(io::Result<PathBuf>),
    Finished(io::Result<Outcome>),
}

pub(super) struct Active {
    pub(super) title: &'static str,
    pub(super) stoppable: bool,
    pub(super) events: mpsc::Receiver<Event>,
    pub(super) pause: Arc<AtomicBool>,
}

impl Active {
    pub(super) fn start(
        action: Action,
        context: egui::Context,
        history: Option<History>,
    ) -> io::Result<Self> {
        let title = action.title();
        let stoppable = action.stoppable();
        let pause = Arc::new(AtomicBool::new(false));
        let cancel = pause.clone();
        let (events, receive) = mpsc::channel();
        thread::Builder::new()
            .name("desktop-job".into())
            .spawn(move || {
                if let (Some(history), Action::Recover { job, .. }) = (history, &action) {
                    let _ = events.send(Event::Remembered(history.remember(job)));
                    context.request_repaint();
                }
                let mut last = None;
                let result = action.execute(|progress| {
                    if cancel.load(Ordering::Acquire) {
                        return ControlFlow::Break(());
                    }
                    if last.is_none_or(|(phase, instant): (_, Instant)| {
                        phase != progress.phase || instant.elapsed() >= Duration::from_millis(120)
                    }) {
                        let _ = events.send(Event::Progress(progress));
                        context.request_repaint();
                        last = Some((progress.phase, Instant::now()));
                    }
                    ControlFlow::Continue(())
                });
                let _ = events.send(Event::Finished(result));
                context.request_repaint();
            })?;
        Ok(Self {
            title,
            stoppable,
            events: receive,
            pause,
        })
    }
}

pub(super) enum Devices {
    Changed,
    Failed(String),
}

pub(super) struct DeviceWatch(Arc<AtomicBool>);

impl DeviceWatch {
    pub(super) fn start(events: mpsc::Sender<Devices>, context: egui::Context) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        thread::Builder::new()
            .name("desktop-device-watch".into())
            .spawn(move || {
                let result = (|| -> io::Result<()> {
                    let devices = DiskEvents::register()?;
                    while !cancel.load(Ordering::Acquire) {
                        if devices.next(Duration::from_millis(400))?.is_some() {
                            if events.send(Devices::Changed).is_err() {
                                break;
                            }
                            context.request_repaint();
                        }
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    let _ = events.send(Devices::Failed(error.to_string()));
                    context.request_repaint();
                }
            })?;
        Ok(Self(stop))
    }
}

impl Drop for DeviceWatch {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(super) fn scan(context: egui::Context) -> io::Result<mpsc::Receiver<io::Result<Inventory>>> {
    let (send, receive) = mpsc::channel();
    thread::Builder::new()
        .name("desktop-device-inventory".into())
        .spawn(move || {
            let _ = send.send(inventory());
            context.request_repaint();
        })?;
    Ok(receive)
}

pub(super) fn load_history(
    history: History,
    context: egui::Context,
) -> io::Result<mpsc::Receiver<io::Result<Vec<PathBuf>>>> {
    let (send, receive) = mpsc::channel();
    thread::Builder::new()
        .name("desktop-job-history".into())
        .spawn(move || {
            let _ = send.send(history.load());
            context.request_repaint();
        })?;
    Ok(receive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_worker_recovers_exports_and_restores_the_fixture() {
        let root = tempfile::tempdir().unwrap();
        let source =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bench-fat12.raw");
        let job = root.path().join("job");
        let archive = root.path().join("archive");
        let restored = root.path().join("restored.raw");
        let execute = |action: Action| action.execute(|_| ControlFlow::Continue(())).unwrap();

        let recovered = execute(Action::Recover {
            source: RecoverySource::RawFile(source.clone()),
            job: job.clone(),
            options: RecoveryOptions {
                duration: Duration::from_secs(30),
                retry_interrupted: false,
            },
        });
        assert!(matches!(recovered, Outcome::Job { report, .. } if report.missing.is_empty()));
        let inspected = execute(Action::Inspect(job.clone()));
        assert!(matches!(inspected, Outcome::Job { report, .. } if report.missing.is_empty()));
        execute(Action::Export {
            job,
            destination: archive.clone(),
            salvage: false,
        });
        let verified = execute(Action::Verify(archive.clone()));
        assert!(
            matches!(verified, Outcome::Archive { recovered, total, .. } if recovered == total)
        );
        execute(Action::Restore {
            archive,
            destination: restored.clone(),
            allow_partial: false,
        });
        assert_eq!(
            std::fs::read(restored).unwrap(),
            std::fs::read(source).unwrap()
        );
    }
}
