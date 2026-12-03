use super::{
    ACCENT, BORDER, ERROR, HIGHLIGHT, INK, PALE_AMBER, PALE_NEUTRAL, PALE_RED, WARNING, WHITE,
    banner, card, heading, muted, outlined, primary, secondary, size,
};
use crate::desktop::{Desktop, Page, SourceKind, coverage::Coverage, tasks::Outcome};
use eframe::egui::{self, Align, Color32, Frame, Layout, RichText, Ui};
use simulacrum::recovery::{Progress, Range, RecoveryPhase, Report, Stop};
use std::sync::atomic::Ordering;

impl Desktop {
    pub(super) fn operation_heading(&self, ui: &mut Ui) {
        if let Some(active) = &self.active {
            let title = match self.operation_page {
                Page::Recover => "Recover a disk",
                Page::Archives => "Recovery archives",
                Page::Devices => "Windows devices",
                Page::Settings => "Settings",
            };
            heading(ui, title, &active.detail);
        } else {
            let title = if self.operation_page == Page::Recover {
                "Recovery result"
            } else {
                "Recovery archives"
            };
            ui.label(RichText::new(title).size(32.0).strong());
        }
    }

    pub(super) fn close_dialog(&mut self, context: &egui::Context) {
        egui::Modal::new(egui::Id::unique("close-recovery")).show(context, |ui| {
            ui.set_width(385.0);
            let (title, detail, fill, ink) = match &self.active {
                Some(active) if active.stoppable => (
                    "Pausing before close",
                    "Waiting for the current step to finish. Keep the source connected.",
                    PALE_AMBER,
                    WARNING,
                ),
                Some(_) => (
                    "Work is still running",
                    "You can close the window once the current operation finishes.",
                    PALE_NEUTRAL,
                    INK,
                ),
                None if self.report_export.is_some() => (
                    "Exporting range report",
                    "You can close the window once the report is saved.",
                    PALE_NEUTRAL,
                    INK,
                ),
                None => (
                    "Ready to close",
                    "Review the operation result or close Simulacrum.",
                    HIGHLIGHT,
                    ACCENT,
                ),
            };
            banner(ui, title, detail, fill, ink);
            ui.add_space(7.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary(
                    ui,
                    "Close window",
                    self.active.is_none() && self.report_export.is_none(),
                ) {
                    self.allow_close = true;
                    context.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if secondary(ui, "Keep open").clicked() {
                    self.close_pending = false;
                }
            });
        });
    }

    pub(super) fn job_panel(&mut self, ui: &mut Ui, native: &eframe::Frame) {
        if let Some(active) = &self.active {
            let pausing = active.pause.load(Ordering::Acquire);
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    let phase = self
                        .progress
                        .map(progress_phase)
                        .map_or(active.title, |(phase, _)| phase);
                    ui.label(RichText::new(phase).strong().size(20.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if active.stoppable && ui.add_enabled(!pausing, outlined("Pause")).clicked()
                        {
                            active.pause.store(true, Ordering::Release);
                        }
                    });
                });
                if self.page != self.operation_page {
                    muted(ui, &active.detail);
                }
                ui.add_space(14.0);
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
                    banner(
                        ui,
                        "Pause requested",
                        "Waiting for the current step to finish before pausing.",
                        PALE_AMBER,
                        WARNING,
                    );
                }
            });
            return;
        }

        let mut check_source = false;
        let mut export_requested = false;
        match &self.outcome {
            Some(Ok(Outcome::PausedBeforeRecovery)) => {
                card(ui, |ui| {
                    banner(
                        ui,
                        "Paused during validation",
                        "No recovery reads started. Use the same source and job folder to resume.",
                        PALE_AMBER,
                        WARNING,
                    );
                });
            }
            Some(Ok(Outcome::Job {
                subject,
                path,
                report,
                coverage,
                working_job,
            })) => {
                muted(ui, &path.display().to_string());
                muted(ui, subject);
                ui.add_space(10.0);
                let (title, detail, fill, ink) = match report.stop {
                    Stop::Complete => (
                        "Recovery complete",
                        "Every source byte is accounted for.",
                        HIGHLIGHT,
                        ACCENT,
                    ),
                    Stop::Incomplete => (
                        "Partial recovery",
                        "Review the missing ranges before using the image.",
                        PALE_AMBER,
                        WARNING,
                    ),
                    Stop::TimeLimit => (
                        "Recovery limit reached",
                        "Committed data is saved. Review coverage before resuming.",
                        PALE_AMBER,
                        WARNING,
                    ),
                    Stop::Cancelled => (
                        "Recovery paused",
                        "Resume with the same source and job folder.",
                        PALE_AMBER,
                        WARNING,
                    ),
                    Stop::Unavailable(_) => (
                        "Source unavailable",
                        "Saved progress can be resumed after the original source is available and verified.",
                        PALE_AMBER,
                        WARNING,
                    ),
                };
                banner(ui, title, detail, fill, ink);
                coverage_panel(
                    ui,
                    coverage,
                    &mut self.coverage_zoom,
                    &mut self.coverage_details,
                );
                if self.coverage_details {
                    card(ui, |ui| display_report(ui, report));
                }
                ui.horizontal_wrapped(|ui| {
                    if secondary(ui, "Copy summary").clicked() {
                        copy_summary(ui, title, coverage);
                    }
                    export_requested = ui
                        .add_enabled(
                            self.report_export.is_none(),
                            outlined("Export range report"),
                        )
                        .clicked();
                    if self.operation_page == Page::Recover
                        && self.source_kind == SourceKind::Disk
                        && *working_job
                        && matches!(report.stop, Stop::Unavailable(_))
                    {
                        check_source = primary(ui, "Check for source", true);
                    }
                });
            }
            Some(Ok(Outcome::Archive {
                subject,
                path,
                coverage,
                missing,
                unreadable,
            })) => {
                muted(ui, &path.display().to_string());
                ui.add_space(10.0);
                let partial = coverage.counts[0] != coverage.total;
                let title = if partial {
                    "Integrity verified · Partial archive"
                } else {
                    subject
                };
                let detail = if partial {
                    "The stored image passed integrity checks. Some source ranges remain missing."
                } else {
                    "All source bytes are accounted for."
                };
                banner(
                    ui,
                    title,
                    detail,
                    if partial { PALE_AMBER } else { HIGHLIGHT },
                    if partial { WARNING } else { ACCENT },
                );
                if partial && *subject != "Archive verified" {
                    muted(ui, subject);
                }
                coverage_panel(
                    ui,
                    coverage,
                    &mut self.coverage_zoom,
                    &mut self.coverage_details,
                );
                if self.coverage_details && !missing.is_empty() {
                    card(ui, |ui| {
                        ui.label(RichText::new("Missing ranges").strong());
                        list_ranges(ui, missing);
                        if !unreadable.is_empty() {
                            ui.label(RichText::new("Unreadable ranges").strong());
                            list_ranges(ui, unreadable);
                        }
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    if secondary(ui, "Copy summary").clicked() {
                        copy_summary(ui, title, coverage);
                    }
                    export_requested = ui
                        .add_enabled(
                            self.report_export.is_none(),
                            outlined("Export range report"),
                        )
                        .clicked();
                });
            }
            Some(Err(error)) => {
                card(ui, |ui| {
                    banner(
                        ui,
                        "Operation could not finish",
                        "Review the details before trying again.",
                        PALE_RED,
                        ERROR,
                    );
                    ui.collapsing("Show details", |ui| {
                        ui.label(error);
                        if secondary(ui, "Copy details").clicked() {
                            ui.ctx().copy_text(error.clone());
                        }
                    });
                });
            }
            None => return,
        }
        if export_requested
            && let Some(Ok(outcome)) = &self.outcome
            && let Some(path) = rfd::FileDialog::new()
                .set_parent(native)
                .set_title("Export range report")
                .set_file_name("simulacrum-ranges.tsv")
                .add_filter("Tab-separated report", &["tsv"])
                .save_file()
        {
            self.report_status = None;
            match outcome.write_ranges(path, ui.ctx().clone()) {
                Ok(receiver) => self.report_export = Some(receiver),
                Err(error) => self.report_status = Some(Err(error.to_string())),
            }
        }
        ui.add_space(10.0);
        if self.report_export.is_some() {
            muted(ui, "Saving range report…");
        } else if let Some(status) = &self.report_status {
            match status {
                Ok(path) => muted(ui, &format!("Range report saved to {}", path.display())),
                Err(error) => {
                    ui.colored_label(ERROR, format!("Range report could not be saved. {error}"));
                }
            }
        }
        if ui
            .add_enabled(self.report_export.is_none(), outlined("Back to setup"))
            .clicked()
        {
            self.outcome = None;
        }
        if check_source {
            self.page = Page::Devices;
            self.refresh(ui.ctx());
        }
    }
}

fn progress_phase(progress: Progress) -> (&'static str, &'static str) {
    match progress.phase {
        RecoveryPhase::HashSource => ("Fingerprinting raw source", "hashed"),
        RecoveryPhase::VerifyOutput => ("Verifying saved blocks", "revalidated"),
        RecoveryPhase::Sweep => ("Reading reachable regions", "committed"),
        RecoveryPhase::Refine => ("Checking smaller unread regions", "committed"),
        RecoveryPhase::RetryKnown => ("Retrying unreadable sectors", "committed"),
    }
}

fn display_progress(ui: &mut Ui, progress: Progress) {
    let (_, action) = progress_phase(progress);
    let processed = progress.processed_bytes();
    let fraction = processed as f32 / progress.total_bytes as f32;
    ui.add(
        egui::ProgressBar::new(fraction)
            .fill(ACCENT)
            .desired_width(ui.available_width())
            .desired_height(14.0),
    );
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!(
                "{} of {} {action}",
                size(processed),
                size(progress.total_bytes)
            ))
            .strong(),
        );
        ui.colored_label(ACCENT, format!("{:.0}%", fraction * 100.0));
    });
    muted(
        ui,
        &format!("Current offset: {} bytes", progress.next_offset),
    );
}

const COVERAGE_LABELS: [&str; 3] = ["Recovered", "Unreadable", "Unconfirmed"];
const COVERAGE_COLORS: [Color32; 3] = [
    ACCENT,
    Color32::from_rgb(194, 103, 49),
    Color32::from_rgb(161, 181, 185),
];

fn coverage_panel(ui: &mut Ui, coverage: &Coverage, zoom: &mut bool, details: &mut bool) {
    ui.add_space(4.0);
    ui.columns(3, |columns| {
        for (index, column) in columns.iter_mut().enumerate() {
            let value = coverage.counts[index];
            let color = [ACCENT, WARNING, INK][index];
            Frame::new()
                .fill(WHITE)
                .stroke(egui::Stroke::new(1.0, BORDER))
                .inner_margin(16)
                .show(column, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.colored_label(color, RichText::new(size(value)).size(25.0).strong());
                    muted(
                        ui,
                        &format!(
                            "{} · {:.0}%",
                            COVERAGE_LABELS[index],
                            value as f64 * 100.0 / coverage.total as f64
                        ),
                    );
                });
        }
    });
    ui.add_space(9.0);
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Disk coverage").size(18.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if *details {
                    "Hide coverage details"
                } else {
                    "Inspect coverage"
                };
                if secondary(ui, label).clicked() {
                    *details = !*details;
                }
            });
        });
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 35.0), egui::Sense::hover());
        let painter = ui.painter();
        let span = if *zoom {
            coverage.largest_unreadable
        } else {
            None
        };
        if span.is_some() {
            painter.rect_filled(rect, 0.0, COVERAGE_COLORS[1]);
        } else {
            let mut offset = 0;
            for bucket in &coverage.buckets {
                let bytes: u64 = bucket.iter().sum();
                let left =
                    rect.left() + rect.width() * (offset as f64 / coverage.total as f64) as f32;
                offset += bytes;
                let right =
                    rect.left() + rect.width() * (offset as f64 / coverage.total as f64) as f32;
                let mut portion = 0;
                for (&value, color) in bucket.iter().zip(COVERAGE_COLORS) {
                    if value == 0 {
                        continue;
                    }
                    let top = rect.top() + rect.height() * (portion as f64 / bytes as f64) as f32;
                    portion += value;
                    let bottom =
                        rect.top() + rect.height() * (portion as f64 / bytes as f64) as f32;
                    painter.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom)),
                        0.0,
                        color,
                    );
                }
                if bucket.iter().filter(|&&value| value > 0).count() > 1 {
                    painter.line_segment(
                        [
                            egui::pos2(left, rect.top()),
                            egui::pos2(left, rect.bottom()),
                        ],
                        egui::Stroke::new(0.5, WHITE),
                    );
                }
            }
        }
        response.on_hover_text(
            "Mixed regions are stacked to show the proportion of bytes in each state.",
        );
        let (from, to) = span.map_or((0, coverage.total), |range| {
            (range.offset, range.offset + range.len)
        });
        ui.horizontal(|ui| {
            muted(ui, &size(from));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                muted(ui, &size(to))
            });
        });
        ui.horizontal_wrapped(|ui| {
            for (label, color) in COVERAGE_LABELS.iter().zip(COVERAGE_COLORS) {
                let (chip, _) =
                    ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().rect_filled(chip, 0.0, color);
                ui.label(*label);
            }
        });
    });
    if let Some(range) = coverage.largest_unreadable {
        ui.add_space(5.0);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("Largest unreadable region · {}", size(range.len)))
                        .strong(),
                );
                let label = if *zoom {
                    "Back to full disk"
                } else {
                    "Zoom to region"
                };
                if secondary(ui, label).clicked() {
                    *zoom = !*zoom;
                }
            });
            muted(
                ui,
                &format!(
                    "{}–{} from disk start",
                    size(range.offset),
                    size(range.offset + range.len)
                ),
            );
        });
    }
    ui.add_space(6.0);
}

fn copy_summary(ui: &Ui, title: &str, coverage: &Coverage) {
    let [recovered, unreadable, unconfirmed] = coverage.counts;
    ui.ctx().copy_text(format!("{title}\nTotal: {} bytes\nRecovered: {recovered} bytes\nUnreadable: {unreadable} bytes\nUnconfirmed: {unconfirmed} bytes", coverage.total));
}

fn display_report(ui: &mut Ui, report: &Report) {
    ui.label(RichText::new("Range details").strong());
    if report.missing.is_empty() {
        muted(ui, "No missing ranges.");
    }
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
    egui::ScrollArea::vertical()
        .id_salt((ranges.as_ptr(), ranges.len()))
        .max_height(150.0)
        .show_rows(ui, 18.0, ranges.len(), |ui, visible| {
            for range in &ranges[visible] {
                ui.label(
                    RichText::new(format!(
                        "Byte offset {} · length {}",
                        range.offset, range.len
                    ))
                    .monospace(),
                );
            }
        });
}
