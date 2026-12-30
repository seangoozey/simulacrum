mod coverage;
mod history;
mod preferences;
mod tasks;
mod view;

use eframe::egui;
use history::{History, VISIBLE_JOBS};
use preferences::Preferences;
use simulacrum::{
    operations::{RecoveryOptions, SourceIdentity},
    recovery::Progress,
    windows_disks::{Disk, Inventory},
};
use std::{
    io::{self, Write},
    path::PathBuf,
    sync::{atomic::Ordering, mpsc},
    time::Duration,
};
use tasks::{Action, Active, DeviceWatch, Devices, Event, Outcome, RecoverySource};

const DEFAULT_WINDOW_SIZE: [f32; 2] = [1381.0, 864.0];
const MINIMUM_WINDOW_SIZE: [f32; 2] = [780.0, 550.0];

pub fn run() -> eframe::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let smoke = match args.as_slice() {
        [flag, path] if flag == "--smoke-test" => Some(PathBuf::from(path)),
        _ => None,
    };
    let initial_size =
        if cfg!(debug_assertions) && args.len() == 1 && args[0] == "--layout-check-minimum" {
            MINIMUM_WINDOW_SIZE
        } else {
            DEFAULT_WINDOW_SIZE
        };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(initial_size)
            .with_min_inner_size(MINIMUM_WINDOW_SIZE)
            .with_visible(smoke.is_none()),
        ..Default::default()
    };
    eframe::run_native(
        "Simulacrum",
        options,
        Box::new(move |cc| Ok(Box::new(Desktop::new(&cc.egui_ctx, smoke)))),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Recover,
    Archives,
    Devices,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceKind {
    Raw,
    Disk,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArchiveMode {
    Inspect,
    Export,
    Verify,
    Restore,
}

#[derive(Default)]
struct PathField {
    text: String,
    picked: Option<PathBuf>,
    error: Option<&'static str>,
}

impl PathField {
    fn path(&self) -> Option<PathBuf> {
        if self.error.is_some() {
            return None;
        }
        self.picked.clone().or_else(|| {
            let path = self.text.trim();
            (!path.is_empty()).then(|| PathBuf::from(path))
        })
    }

    fn set(&mut self, path: PathBuf) {
        self.text = path.to_string_lossy().into_owned();
        self.picked = Some(path);
        self.error = None;
    }
}

struct Desktop {
    page: Page,
    source_kind: SourceKind,
    archive_mode: ArchiveMode,
    raw_source: PathField,
    job: PathField,
    archive: PathField,
    export: PathField,
    restored: PathField,
    duration: u64,
    use_time_limit: bool,
    preferences: Preferences,
    settings_draft: Preferences,
    settings_error: Option<String>,
    settings_return_page: Page,
    retry: bool,
    allow_partial: bool,
    salvage: bool,
    active: Option<Active>,
    progress: Option<Progress>,
    outcome: Option<Result<Outcome, String>>,
    operation_page: Page,
    coverage_zoom: bool,
    coverage_details: bool,
    report_export: Option<mpsc::Receiver<io::Result<PathBuf>>>,
    report_status: Option<Result<PathBuf, String>>,
    close_pending: bool,
    allow_close: bool,
    history: Option<History>,
    recent_jobs: Vec<PathBuf>,
    history_load: Option<mpsc::Receiver<io::Result<Vec<PathBuf>>>>,
    history_error: Option<String>,
    inventory: Vec<Disk>,
    scan_errors: Vec<String>,
    scan_failure: Option<io::ErrorKind>,
    watch_error: Option<String>,
    selection: Option<(u32, [u8; 32])>,
    scan: Option<mpsc::Receiver<std::io::Result<Inventory>>>,
    refresh_needed: bool,
    watch_events: mpsc::Receiver<Devices>,
    _watch: Option<DeviceWatch>,
    smoke: Option<PathBuf>,
}

impl Desktop {
    fn new(context: &egui::Context, smoke: Option<PathBuf>) -> Self {
        view::apply_style(context);
        let (send, watch_events) = mpsc::channel();
        let mut desktop = Self {
            page: Page::Recover,
            source_kind: SourceKind::Raw,
            archive_mode: ArchiveMode::Inspect,
            raw_source: PathField::default(),
            job: PathField::default(),
            archive: PathField::default(),
            export: PathField::default(),
            restored: PathField::default(),
            duration: 300,
            use_time_limit: false,
            preferences: Preferences::default(),
            settings_draft: Preferences::default(),
            settings_error: None,
            settings_return_page: Page::Recover,
            retry: false,
            allow_partial: false,
            salvage: false,
            active: None,
            progress: None,
            outcome: None,
            operation_page: Page::Recover,
            coverage_zoom: false,
            coverage_details: false,
            report_export: None,
            report_status: None,
            close_pending: false,
            allow_close: false,
            history: None,
            recent_jobs: Vec::new(),
            history_load: None,
            history_error: None,
            inventory: Vec::new(),
            scan_errors: Vec::new(),
            scan_failure: None,
            watch_error: None,
            selection: None,
            scan: None,
            refresh_needed: false,
            watch_events,
            _watch: None,
            smoke,
        };
        if desktop.smoke.is_none() {
            match Preferences::load() {
                Ok(preferences) => {
                    desktop.preferences = preferences;
                    desktop.duration = preferences.recovery_seconds;
                    desktop.use_time_limit = preferences.recovery_limit;
                }
                Err(error) => desktop.settings_error = Some(error.to_string()),
            }
            desktop.history = History::local();
            if let Some(history) = &desktop.history {
                match tasks::load_history(history.clone(), context.clone()) {
                    Ok(load) => desktop.history_load = Some(load),
                    Err(error) => desktop.history_error = Some(error.to_string()),
                }
            }
            match DeviceWatch::start(send, context.clone()) {
                Ok(watch) => desktop._watch = Some(watch),
                Err(error) => desktop.watch_error = Some(error.to_string()),
            }
        }
        desktop
    }

    fn refresh(&mut self, context: &egui::Context) {
        self.scan_devices(context, false);
    }

    fn scan_devices(&mut self, context: &egui::Context, usb: bool) {
        if self.active.is_some() || self.scan.is_some() {
            self.refresh_needed = true;
            return;
        }
        self.refresh_needed = false;
        self.selection = None;
        self.scan_errors.clear();
        self.scan_failure = None;
        match tasks::scan(context.clone(), usb) {
            Ok(scan) => self.scan = Some(scan),
            Err(error) => self.scan_errors.push(error.to_string()),
        }
    }

    fn pump(&mut self, context: &egui::Context) {
        if let Some(export) = &self.report_export {
            match export.try_recv() {
                Ok(result) => {
                    self.report_export = None;
                    self.report_status = Some(result.map_err(|error| error.to_string()));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.report_export = None;
                    self.report_status = Some(Err(String::from("The report worker stopped.")));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(load) = &self.history_load {
            match load.try_recv() {
                Ok(Ok(loaded)) => {
                    self.history_load = None;
                    for path in loaded {
                        if self.recent_jobs.len() < VISIBLE_JOBS
                            && !self.recent_jobs.contains(&path)
                        {
                            self.recent_jobs.push(path);
                        }
                    }
                }
                Ok(Err(error)) => {
                    self.history_load = None;
                    self.history_error = Some(error.to_string());
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.history_load = None;
                    self.history_error = Some(String::from("Recent job loading stopped."));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(active) = &self.active {
            loop {
                match active.events.try_recv() {
                    Ok(Event::Progress(progress)) => self.progress = Some(progress),
                    Ok(Event::Remembered(Ok(path))) => {
                        self.recent_jobs.retain(|old| old != &path);
                        self.recent_jobs.insert(0, path);
                        self.recent_jobs.truncate(VISIBLE_JOBS);
                        self.history_error = None;
                    }
                    Ok(Event::Remembered(Err(error))) => {
                        self.history_error = Some(error.to_string())
                    }
                    Ok(Event::Finished(result)) => {
                        if self.operation_page == Page::Archives
                            && result
                                .as_ref()
                                .as_ref()
                                .is_err_and(|error| error.kind() == io::ErrorKind::AlreadyExists)
                            && let Some(field) = match self.archive_mode {
                                ArchiveMode::Export => Some(&mut self.export),
                                ArchiveMode::Restore => Some(&mut self.restored),
                                _ => None,
                            }
                        {
                            field.error = Some(
                                "This path already exists. Choose a different name or folder.",
                            );
                            self.active = None;
                            break;
                        }
                        self.outcome = Some(match *result {
                            Err(error)
                                if active.stoppable
                                    && error.kind() == io::ErrorKind::Interrupted =>
                            {
                                Ok(Outcome::PausedBeforeRecovery)
                            }
                            result => result.map_err(|error| error.to_string()),
                        });
                        self.active = None;
                        break;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.outcome = Some(Err(String::from(
                            "The operation stopped before it reported a result.",
                        )));
                        self.active = None;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
        }
        if let Some(scan) = &self.scan {
            match scan.try_recv() {
                Ok(Ok(inventory)) => {
                    self.scan = None;
                    self.inventory = inventory.disks;
                    self.scan_errors.extend(
                        inventory
                            .unavailable
                            .into_iter()
                            .map(|error| error.to_string()),
                    );
                }
                Ok(Err(error)) => {
                    self.scan = None;
                    self.inventory.clear();
                    self.scan_failure = Some(error.kind());
                    self.scan_errors.push(error.to_string());
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.scan = None;
                    self.inventory.clear();
                    self.scan_errors.push(String::from("Device scan stopped."));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        while let Ok(event) = self.watch_events.try_recv() {
            match event {
                Devices::Changed => {
                    self.selection = None;
                    if !self.inventory.is_empty()
                        || self.page == Page::Devices
                        || self.source_kind == SourceKind::Disk
                    {
                        self.refresh_needed = true;
                    }
                }
                Devices::Failed(error) => self.watch_error = Some(error),
            }
        }
        if self.refresh_needed && self.active.is_none() && self.scan.is_none() {
            self.refresh(context);
        }
    }

    fn start(&mut self, action: Action, context: &egui::Context) {
        self.operation_page = self.page;
        self.outcome = None;
        self.progress = None;
        self.coverage_zoom = false;
        self.coverage_details = false;
        self.report_status = None;
        match Active::start(action, context.clone(), self.history.clone()) {
            Ok(active) => self.active = Some(active),
            Err(error) => self.outcome = Some(Err(error.to_string())),
        }
    }

    fn open_settings(&mut self) {
        if self.page != Page::Settings {
            self.settings_return_page = self.page;
            self.settings_draft = self.preferences;
            self.page = Page::Settings;
        }
    }

    fn save_settings(&mut self) {
        match self.settings_draft.save() {
            Ok(()) => {
                let old = self.preferences;
                self.preferences = self.settings_draft;
                if self.duration == old.recovery_seconds
                    && self.use_time_limit == old.recovery_limit
                {
                    self.duration = self.preferences.recovery_seconds;
                    self.use_time_limit = self.preferences.recovery_limit;
                }
                self.settings_error = None;
                self.page = self.settings_return_page;
            }
            Err(error) => self.settings_error = Some(error.to_string()),
        }
    }

    fn recovery_action(&self) -> Option<Action> {
        let source = match self.source_kind {
            SourceKind::Raw => RecoverySource::RawFile(self.raw_source.path()?),
            SourceKind::Disk => {
                let (number, fingerprint) = self.selection?;
                let disk = self
                    .inventory
                    .iter()
                    .find(|disk| disk.number == number && disk.fingerprint == Some(fingerprint))?;
                RecoverySource::Disk {
                    number,
                    fingerprint: if disk.needs_usb_nvme {
                        SourceIdentity::UsbNvme(fingerprint)
                    } else {
                        SourceIdentity::Descriptor(fingerprint)
                    },
                    label: view::disk_label(disk),
                }
            }
        };
        Some(Action::Recover {
            source,
            job: self.job.path()?,
            options: RecoveryOptions {
                duration: if self.use_time_limit {
                    Duration::from_secs(self.duration)
                } else {
                    Duration::MAX
                },
                retry_interrupted: self.retry,
            },
        })
    }

    fn archive_action(&self) -> Option<Action> {
        Some(match self.archive_mode {
            ArchiveMode::Inspect => Action::Inspect(self.job.path()?),
            ArchiveMode::Export => Action::Export {
                job: self.job.path()?,
                destination: self.export.path()?,
                salvage: self.salvage,
            },
            ArchiveMode::Verify => Action::Verify(self.archive.path()?),
            ArchiveMode::Restore => Action::Restore {
                archive: self.archive.path()?,
                destination: self.restored.path()?,
                allow_partial: self.allow_partial,
            },
        })
    }

    fn pause_if_closing(&mut self, context: &egui::Context) {
        if !self.allow_close
            && context.input(|input| input.viewport().close_requested())
            && (self.active.is_some() || self.report_export.is_some())
        {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_pending = true;
            if let Some(active) = &self.active
                && active.stoppable
            {
                active.pause.store(true, Ordering::Release);
            }
        }
    }
}

impl eframe::App for Desktop {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let context = ui.ctx().clone();
        self.pump(&context);
        self.pause_if_closing(&context);
        self.render(ui, frame);
        if let Some(path) = self.smoke.take() {
            if let Err(error) = std::fs::File::create_new(path).and_then(|mut file| {
                file.write_all(b"Simulacrum desktop rendered its first frame.\n")
            }) {
                eprintln!("Desktop smoke test failed: {error}");
            }
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}
