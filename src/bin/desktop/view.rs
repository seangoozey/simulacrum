use super::tasks::Outcome;
use super::{ArchiveMode, Desktop, Page, PathField, SourceKind};
use eframe::egui::{self, Color32, Frame, Layout, RichText, Ui, Vec2};
use simulacrum::{
    recovery::{Progress, Range, RecoveryPhase, Report, Stop},
    windows_disks::Disk,
};
use std::sync::atomic::Ordering;

const CANVAS: Color32 = Color32::from_rgb(236, 241, 242);
const WHITE: Color32 = Color32::from_rgb(255, 255, 255);
const INK: Color32 = Color32::from_rgb(23, 42, 49);
const MUTED: Color32 = Color32::from_rgb(66, 88, 95);
const BORDER: Color32 = Color32::from_rgb(210, 222, 224);
const ACCENT: Color32 = Color32::from_rgb(14, 108, 96);
const HIGHLIGHT: Color32 = Color32::from_rgb(220, 239, 232);
const WARNING: Color32 = Color32::from_rgb(149, 62, 13);
const ERROR: Color32 = Color32::from_rgb(155, 39, 43);

pub(super) fn apply_style(context: &egui::Context) {
    context.set_theme(egui::Theme::Light);
    context.global_style_mut(|style| {
        style.spacing.item_spacing = Vec2::new(10.0, 9.0);
        style.spacing.button_padding = Vec2::new(13.0, 7.0);
        style.spacing.interact_size.y = 30.0;
        style.visuals.override_text_color = Some(INK);
        style.visuals.selection.bg_fill = HIGHLIGHT;
        style.visuals.selection.stroke.color = ACCENT;
        style.visuals.panel_fill = CANVAS;
        style.visuals.extreme_bg_color = Color32::from_rgb(240, 245, 245);
        style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(244, 248, 248);
        style.visuals.widgets.hovered.weak_bg_fill = HIGHLIGHT;
    });
}

impl Desktop {
    pub(super) fn render(&mut self, root: &mut Ui, native: &eframe::Frame) {
        egui::Panel::top("desktop-header")
            .frame(Frame::new().fill(INK).inner_margin(16))
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Simulacrum").color(WHITE).size(23.0).strong());
                    ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .color(Color32::from_rgb(189, 216, 213)),
                        );
                    });
                });
            });

        egui::Panel::left("desktop-navigation")
            .exact_size(174.0)
            .resizable(false)
            .frame(Frame::new().fill(WHITE).inner_margin(14))
            .show(root, |ui| {
                for (page, label) in [
                    (Page::Recover, "Recovery"),
                    (Page::Archives, "Archives"),
                    (Page::Devices, "Devices"),
                ] {
                    let selected = page == self.page;
                    let mut button = egui::Button::new(RichText::new(label).strong())
                        .min_size(Vec2::new(ui.available_width(), 33.0));
                    if selected {
                        button = button
                            .fill(HIGHLIGHT)
                            .stroke(egui::Stroke::new(1.0, BORDER));
                    }
                    if ui.add(button).clicked() {
                        self.page = page;
                        if page == Page::Devices
                            && self.inventory.is_empty()
                            && self.active.is_none()
                            && self.scan.is_none()
                        {
                            self.refresh(ui.ctx());
                        }
                    }
                }
            });

        egui::CentralPanel::default()
            .frame(Frame::new().fill(CANVAS).inner_margin(22))
            .show(root, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("workspace")
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width().min(900.0));
                        match self.page {
                            Page::Recover => self.recovery_page(ui, native),
                            Page::Archives => self.archives_page(ui, native),
                            Page::Devices => self.devices_page(ui),
                        }
                        if self.active.is_some() || self.outcome.is_some() {
                            ui.add_space(8.0);
                            self.job_panel(ui);
                        }
                    });
            });
    }

    fn recovery_page(&mut self, ui: &mut Ui, native: &eframe::Frame) {
        heading(
            ui,
            "Recover a disk",
            "Copy readable data to a resumable job folder.",
        );
        if !self.recent_jobs.is_empty() || self.history_error.is_some() {
            ui.add_enabled_ui(self.active.is_none(), |ui| {
                ui.collapsing("Recent jobs", |ui| {
                    if let Some(error) = &self.history_error {
                        ui.colored_label(WARNING, format!("Recent jobs are unavailable. {error}"));
                    }
                    for path in &self.recent_jobs {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Use folder").clicked() {
                                self.job.set(path.clone());
                                self.raw_source = PathField::default();
                                self.selection = None;
                                self.retry = false;
                            }
                            ui.label(path.display().to_string());
                        });
                    }
                });
            });
        }
        card(ui, |ui| {
            ui.add_enabled_ui(self.active.is_none(), |ui| {
                ui.label(RichText::new("Source").strong());
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.source_kind, SourceKind::Raw, "Raw file");
                    if ui.selectable_value(&mut self.source_kind, SourceKind::Disk, "Windows disk").changed()
                        && self.inventory.is_empty()
                    {
                        self.refresh(ui.ctx());
                    }
                });
                match self.source_kind {
                    SourceKind::Raw => path_field(ui, native, "Raw source file", &mut self.raw_source, Picker::File),
                    SourceKind::Disk => {
                        muted(ui, "Select an offline or write-protected source. Disk access may require elevation.");
                        self.disk_picker(ui);
                    }
                }
                ui.separator();
                path_field(ui, native, "Job folder", &mut self.job, Picker::Folder);
                muted(ui, "Enter a new folder, or choose an existing job folder to resume. Use healthy storage.");
                ui.horizontal(|ui| {
                    ui.label("Run for at most");
                    ui.add(egui::DragValue::new(&mut self.duration).range(1..=86_400).suffix(" seconds"));
                });
                ui.checkbox(&mut self.retry, "Retry suspect ranges from an interrupted job");
                ui.add_space(4.0);
                let action = self.recovery_action();
                if primary(ui, "Start or resume", action.is_some())
                    && let Some(action) = action
                {
                    self.start(action, ui.ctx());
                }
            });
        });
    }

    fn archives_page(&mut self, ui: &mut Ui, native: &eframe::Frame) {
        heading(
            ui,
            "Recovery archives",
            "Inspect a job, export its data, or restore an archive to a new file.",
        );
        card(ui, |ui| {
            ui.add_enabled_ui(self.active.is_none(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (mode, label) in [
                        (ArchiveMode::Inspect, "Inspect job"),
                        (ArchiveMode::Export, "Export"),
                        (ArchiveMode::Verify, "Verify"),
                        (ArchiveMode::Restore, "Restore to file"),
                    ] {
                        ui.selectable_value(&mut self.archive_mode, mode, label);
                    }
                });
                ui.separator();
                match self.archive_mode {
                    ArchiveMode::Inspect => path_field(ui, native, "Recovery job folder", &mut self.job, Picker::Folder),
                    ArchiveMode::Export => {
                        path_field(ui, native, "Recovery job folder", &mut self.job, Picker::Folder);
                        path_field(ui, native, "New archive folder", &mut self.export, Picker::ArchiveParent);
                        muted(ui, "Choose a parent folder and edit the archive name as needed. Keep the image and report together.");
                        ui.checkbox(&mut self.salvage, "Export verified blocks if any output checkpoint fails");
                    }
                    ArchiveMode::Verify => path_field(ui, native, "Archive folder", &mut self.archive, Picker::Folder),
                    ArchiveMode::Restore => {
                        path_field(ui, native, "Archive folder", &mut self.archive, Picker::Folder);
                        path_field(ui, native, "New raw file", &mut self.restored, Picker::NewFile);
                        ui.checkbox(&mut self.allow_partial, "Allow restoring a partial archive");
                    }
                }
                ui.add_space(4.0);
                let action = self.archive_action();
                let label = match self.archive_mode {
                    ArchiveMode::Inspect => "Inspect job",
                    ArchiveMode::Export => "Export archive",
                    ArchiveMode::Verify => "Verify archive",
                    ArchiveMode::Restore => "Restore to file",
                };
                if primary(ui, label, action.is_some()) && let Some(action) = action {
                    self.start(action, ui.ctx());
                }
            });
        });
    }

    fn devices_page(&mut self, ui: &mut Ui) {
        heading(
            ui,
            "Windows devices",
            "Inspect disk numbers, capacity, and identity before selecting a source.",
        );
        card(ui, |ui| {
            self.disk_picker(ui);
            if let Some((_, fingerprint)) = self.selection {
                let identity: String = fingerprint
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                ui.label(RichText::new("Selected identity").strong());
                ui.label(RichText::new(identity).monospace().size(11.0))
                    .on_hover_text("Hexadecimal disk fingerprint");
                if self.active.is_none() && ui.button("Use selected disk for recovery").clicked() {
                    self.page = Page::Recover;
                    self.source_kind = SourceKind::Disk;
                }
            }
        });
    }

    fn disk_picker(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    self.active.is_none() && self.scan.is_none(),
                    egui::Button::new("Refresh disks"),
                )
                .clicked()
            {
                self.refresh(ui.ctx());
            }
            if self.scan.is_some() {
                ui.spinner();
                muted(ui, "Reading device metadata…");
            } else {
                muted(ui, &format!("{} available", self.inventory.len()));
            }
        });
        if let Some(error) = &self.watch_error {
            ui.colored_label(WARNING, format!("Automatic refresh unavailable: {error}"));
        }
        for error in &self.scan_errors {
            ui.colored_label(WARNING, format!("Device metadata unavailable: {error}"));
        }
        if self.inventory.is_empty() && self.scan.is_none() {
            muted(ui, "Refresh to list attached disks.");
        }
        egui::ScrollArea::vertical()
            .id_salt("device-list")
            .max_height(225.0)
            .show(ui, |ui| {
                for disk in &self.inventory {
                    let candidate = disk
                        .fingerprint
                        .map(|fingerprint| (disk.number, fingerprint));
                    let eligible = self.scan_errors.is_empty()
                        && self.scan.is_none()
                        && self.active.is_none()
                        && candidate.is_some();
                    ui.add_enabled_ui(eligible, |ui| {
                        let selected = candidate.is_some() && candidate == self.selection;
                        if ui.selectable_label(selected, disk_label(disk)).clicked() {
                            self.selection = candidate;
                        }
                    });
                    if candidate.is_none() {
                        muted(ui, "Missing or ambiguous identity");
                    }
                }
            });
    }

    fn job_panel(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            if let Some(active) = &self.active {
                let pausing = active.pause.load(Ordering::Acquire);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(active.title).strong().size(16.0));
                    ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                        if active.stoppable
                            && ui
                                .add_enabled(!pausing, egui::Button::new("Pause"))
                                .clicked()
                        {
                            active.pause.store(true, Ordering::Release);
                        }
                    });
                });
                if let Some(progress) = self.progress {
                    display_progress(ui, progress);
                } else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        muted(
                            ui,
                            if active.stoppable {
                                "Opening the source and checking the job…"
                            } else {
                                "Working…"
                            },
                        );
                    });
                }
                if pausing {
                    muted(ui, "Waiting for the current step to finish before pausing.");
                }
                return;
            }
            match &self.outcome {
                Some(Ok(Outcome::PausedBeforeRecovery)) => {
                    ui.colored_label(WARNING, RichText::new("Paused during validation").strong());
                    muted(
                        ui,
                        "Start again with the same source and job folder when ready.",
                    );
                }
                Some(Ok(Outcome::Job {
                    subject,
                    path,
                    report,
                })) => {
                    ui.label(RichText::new(subject).strong().size(16.0));
                    muted(ui, &path.display().to_string());
                    display_report(ui, report);
                }
                Some(Ok(Outcome::Archive {
                    subject,
                    path,
                    recovered,
                    total,
                })) => {
                    ui.label(RichText::new(*subject).strong().size(16.0));
                    muted(ui, &path.display().to_string());
                    ui.colored_label(
                        if recovered == total { ACCENT } else { WARNING },
                        format!("{} of {} source bytes recovered.", recovered, total),
                    );
                }
                Some(Err(error)) => {
                    ui.colored_label(ERROR, RichText::new("Operation could not finish").strong());
                    ui.label(error);
                }
                None => {}
            }
        });
    }
}

fn heading(ui: &mut Ui, title: &str, detail: &str) {
    ui.label(RichText::new(title).size(29.0).strong());
    muted(ui, detail);
    ui.add_space(7.0);
}

fn card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(WHITE)
        .corner_radius(10)
        .inner_margin(17)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            body(ui);
        });
}

fn muted(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(MUTED));
}

fn primary(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    let fill = if enabled {
        ACCENT
    } else {
        Color32::from_rgb(223, 232, 232)
    };
    let ink = if enabled { WHITE } else { MUTED };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).strong().color(ink))
            .fill(fill)
            .min_size(Vec2::new(138.0, 35.0)),
    )
    .clicked()
}

enum Picker {
    File,
    Folder,
    ArchiveParent,
    NewFile,
}

fn path_field(
    ui: &mut Ui,
    native: &eframe::Frame,
    label: &str,
    field: &mut PathField,
    picker: Picker,
) {
    ui.push_id(label, |ui| {
        let caption = ui.label(RichText::new(label).strong());
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 144.0).max(160.0);
            let input = ui.add(egui::TextEdit::singleline(&mut field.text).desired_width(width));
            if input.labelled_by(caption.id).changed() {
                field.picked = None;
            }
            let button = if matches!(picker, Picker::ArchiveParent) {
                "Choose parent…"
            } else {
                "Browse…"
            };
            if ui.button(button).clicked() {
                let title = if matches!(picker, Picker::ArchiveParent) {
                    "Choose where to create the archive folder"
                } else {
                    label
                };
                let dialog = rfd::FileDialog::new().set_parent(native).set_title(title);
                let selected = match picker {
                    Picker::File => dialog.pick_file(),
                    Picker::Folder => dialog.pick_folder(),
                    Picker::ArchiveParent => dialog
                        .pick_folder()
                        .map(|parent| parent.join("simulacrum-archive")),
                    Picker::NewFile => dialog.add_filter("Raw disk image", &["raw"]).save_file(),
                };
                if let Some(path) = selected {
                    field.set(path);
                }
            }
        });
    });
}

pub(super) fn disk_label(disk: &Disk) -> String {
    let bus = match disk.bus_type {
        1 => "SCSI",
        3 => "ATA",
        7 => "USB",
        10 => "SAS",
        11 => "SATA",
        14 | 15 => "Virtual",
        17 => "NVMe",
        _ => "Other bus",
    };
    format!(
        "Disk {}   {}   {}   {bus}",
        disk.number,
        disk.model.as_deref().unwrap_or("Unknown model"),
        size(disk.bytes)
    )
}

fn size(bytes: u64) -> String {
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else {
        format!("{bytes} B")
    }
}

fn display_progress(ui: &mut Ui, progress: Progress) {
    let (phase, action) = match progress.phase {
        RecoveryPhase::HashSource => ("Fingerprinting raw source", "hashed"),
        RecoveryPhase::VerifyOutput => ("Verifying saved blocks", "revalidated"),
        RecoveryPhase::Sweep => ("Reading reachable regions", "committed"),
        RecoveryPhase::Refine => ("Checking smaller unread regions", "committed"),
        RecoveryPhase::RetryKnown => ("Retrying unreadable sectors", "committed"),
    };
    let processed = progress.processed_bytes();
    muted(ui, &format!("{phase} at byte {}", progress.next_offset));
    ui.add(
        egui::ProgressBar::new(processed as f32 / progress.total_bytes as f32)
            .fill(ACCENT)
            .show_percentage(),
    );
    muted(
        ui,
        &format!(
            "{} of {} {action}",
            size(processed),
            size(progress.total_bytes)
        ),
    );
}

fn display_report(ui: &mut Ui, report: &Report) {
    let (label, color) = match report.stop {
        Stop::Complete => ("Complete", ACCENT),
        Stop::Incomplete => ("Incomplete", WARNING),
        Stop::TimeLimit => ("Run limit reached", WARNING),
        Stop::Cancelled => ("Paused", WARNING),
        Stop::Unavailable(_) => ("Source unavailable", ERROR),
    };
    ui.colored_label(
        color,
        format!(
            "{label} · {} of {} recovered",
            size(report.recovered_bytes),
            size(report.total_bytes())
        ),
    );
    for (caption, ranges) in [
        ("Missing ranges", &report.missing),
        ("Unreadable sectors", &report.unreadable),
        ("Suspect after interruption", &report.suspect),
        (
            "Output blocks that failed verification",
            &report.damaged_output,
        ),
    ] {
        if ranges.is_empty() {
            continue;
        }
        ui.collapsing(format!("{caption} ({})", ranges.len()), |ui| {
            list_ranges(ui, ranges)
        });
    }
}

fn list_ranges(ui: &mut Ui, ranges: &[Range]) {
    egui::ScrollArea::vertical().max_height(160.0).show_rows(
        ui,
        18.0,
        ranges.len(),
        |ui, visible| {
            for range in &ranges[visible] {
                ui.label(
                    RichText::new(format!(
                        "Byte offset {} · length {}",
                        range.offset, range.len
                    ))
                    .monospace(),
                );
            }
        },
    );
}
