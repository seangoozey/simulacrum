use super::{History, coverage::Coverage};
use eframe::egui;
use simulacrum::{
    archive::Archive,
    operations::{RecoveryOptions, SourceIdentity, recover_raw_file, recover_windows_disk},
    recovery::{FileJob, Progress, Range, Report},
    windows_disks::{DiskEvents, Inventory, inventory, usb_nvme_inventory},
};
use std::{
    io::{self, BufWriter, Write},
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
        fingerprint: SourceIdentity,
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
    fn detail(&self) -> String {
        match self {
            Self::Recover { source, job, .. } => format!("{} → {}", source.label(), job.display()),
            Self::Inspect(path) | Self::Verify(path) => path.display().to_string(),
            Self::Export { destination, .. } | Self::Restore { destination, .. } => {
                destination.display().to_string()
            }
        }
    }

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
                let label = source.label();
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
                Ok(Outcome::job(label, job, report, true))
            }
            Self::Inspect(job) => {
                let report = FileJob::snapshot(&job)?.into_report();
                Ok(Outcome::job(
                    String::from("Recovery job"),
                    job,
                    report,
                    true,
                ))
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
                Ok(Outcome::job(
                    format!("Exported {name}"),
                    destination,
                    snapshot.into_report(),
                    false,
                ))
            }
            Self::Verify(directory) => {
                let archive = Archive::open(&directory)?;
                archive.verify()?;
                Ok(Outcome::archive("Archive verified", directory, &archive))
            }
            Self::Restore {
                archive,
                destination,
                allow_partial,
            } => {
                let archive = Archive::open(&archive)?;
                archive.restore(&destination, allow_partial)?;
                Ok(Outcome::archive(
                    "Verified raw file published",
                    destination,
                    &archive,
                ))
            }
        }
    }
}

impl RecoverySource {
    fn label(&self) -> String {
        match self {
            Self::RawFile(file) => file.display().to_string(),
            Self::Disk { label, .. } => label.clone(),
        }
    }
}

pub(super) enum Outcome {
    PausedBeforeRecovery,
    Job {
        subject: String,
        path: PathBuf,
        report: Report,
        coverage: Coverage,
        working_job: bool,
    },
    Archive {
        subject: &'static str,
        path: PathBuf,
        coverage: Coverage,
        missing: Vec<Range>,
        unreadable: Vec<Range>,
    },
}

impl Outcome {
    fn job(subject: String, path: PathBuf, report: Report, working_job: bool) -> Self {
        let coverage = Coverage::new(report.total_bytes(), &report.missing, &report.unreadable);
        Self::Job {
            subject,
            path,
            report,
            coverage,
            working_job,
        }
    }

    fn archive(subject: &'static str, path: PathBuf, archive: &Archive) -> Self {
        let missing = archive.missing_ranges();
        let coverage = Coverage::new(archive.size(), missing, archive.unreadable_ranges());
        Self::Archive {
            subject,
            path,
            coverage,
            missing: missing.to_vec(),
            unreadable: archive.unreadable_ranges().to_vec(),
        }
    }

    pub(super) fn write_ranges(
        &self,
        path: PathBuf,
        context: egui::Context,
    ) -> io::Result<mpsc::Receiver<io::Result<PathBuf>>> {
        let (coverage, missing, unreadable, suspect, damaged): (_, _, _, &[_], &[_]) = match self {
            Self::Job {
                coverage, report, ..
            } => (
                coverage,
                &report.missing,
                &report.unreadable,
                &report.suspect,
                &report.damaged_output,
            ),
            Self::Archive {
                coverage,
                missing,
                unreadable,
                ..
            } => (coverage, missing, unreadable, &[], &[]),
            Self::PausedBeforeRecovery => {
                return Err(io::Error::other("Range data is unavailable"));
            }
        };
        let counts = [coverage.total, coverage.counts[0]];
        let lines = [
            ("missing", missing.to_vec()),
            ("unreadable", unreadable.to_vec()),
            ("suspect", suspect.to_vec()),
            ("damaged_output", damaged.to_vec()),
        ];
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("desktop-range-report".into())
            .spawn(move || {
                let result = (|| -> io::Result<PathBuf> {
                    let parent = path
                        .parent()
                        .filter(|parent| !parent.as_os_str().is_empty())
                        .unwrap_or_else(|| std::path::Path::new("."));
                    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
                    let mut output = BufWriter::new(staged.as_file_mut());
                    writeln!(
                        output,
                        "SIMULACRUM-RANGES\t1\nsize_bytes\t{}\nrecovered_bytes\t{}",
                        counts[0], counts[1]
                    )?;
                    for (kind, ranges) in lines {
                        for range in ranges {
                            writeln!(output, "{kind}\t{}\t{}", range.offset, range.len)?;
                        }
                    }
                    output.flush()?;
                    drop(output);
                    staged.as_file().sync_all()?;
                    staged
                        .persist_noclobber(&path)
                        .map_err(|error| error.error)?;
                    Ok(path)
                })();
                let _ = sender.send(result);
                context.request_repaint();
            })?;
        Ok(receiver)
    }
}

pub(super) enum Event {
    Progress(Progress),
    Remembered(io::Result<PathBuf>),
    Finished(Box<io::Result<Outcome>>),
}

pub(super) struct Active {
    pub(super) title: &'static str,
    pub(super) detail: String,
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
        let detail = action.detail();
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
                let _ = events.send(Event::Finished(Box::new(result)));
                context.request_repaint();
            })?;
        Ok(Self {
            title,
            detail,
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

pub(super) fn scan(
    context: egui::Context,
    usb: bool,
) -> io::Result<mpsc::Receiver<io::Result<Inventory>>> {
    let (send, receive) = mpsc::channel();
    thread::Builder::new()
        .name("desktop-device-inventory".into())
        .spawn(move || {
            let _ = send.send(if usb {
                usb_nvme_inventory()
            } else {
                inventory()
            });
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
            matches!(&verified, Outcome::Archive { coverage, .. } if coverage.counts[0] == coverage.total)
        );
        let report_path = root.path().join("ranges.tsv");
        let write_report = || {
            verified
                .write_ranges(report_path.clone(), egui::Context::default())
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
        };
        write_report().unwrap();
        assert_eq!(
            write_report().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            std::fs::read_to_string(report_path).unwrap(),
            "SIMULACRUM-RANGES\t1\nsize_bytes\t3145728\nrecovered_bytes\t3145728\n"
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
