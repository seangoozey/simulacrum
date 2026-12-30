mod results;

use super::{ArchiveMode, Desktop, Page, PathField, Preferences, SourceKind};
use eframe::egui::{self, Align, Color32, Frame, Layout, RichText, Ui, Vec2};
use simulacrum::windows_disks::Disk;

const CANVAS: Color32 = Color32::from_rgb(236, 241, 242);
const WHITE: Color32 = Color32::from_rgb(255, 255, 255);
const INK: Color32 = Color32::from_rgb(23, 42, 49);
const MUTED: Color32 = Color32::from_rgb(66, 88, 95);
const BORDER: Color32 = Color32::from_rgb(210, 222, 224);
const ACCENT: Color32 = Color32::from_rgb(14, 108, 96);
const HIGHLIGHT: Color32 = Color32::from_rgb(220, 239, 232);
const WARNING: Color32 = Color32::from_rgb(149, 62, 13);
const ERROR: Color32 = Color32::from_rgb(155, 39, 43);
const PALE_AMBER: Color32 = Color32::from_rgb(255, 239, 214);
const PALE_RED: Color32 = Color32::from_rgb(250, 225, 228);
const PALE_NEUTRAL: Color32 = Color32::from_rgb(226, 233, 235);
const FIELD: Color32 = Color32::from_rgb(236, 241, 242);
const BOLD_FONT: &str = "Simulacrum Bold";

pub(super) fn apply_style(context: &egui::Context) {
    context.set_theme(egui::Theme::Light);
    let mut fonts = egui::FontDefinitions::default();
    let family = egui::FontFamily::Proportional;
    let mut bold = fonts.families.get(&family).cloned().unwrap_or_default();
    if let Some(windows) = std::env::var_os("WINDIR") {
        let fonts_dir = std::path::PathBuf::from(windows).join("Fonts");
        if let Ok(data) = std::fs::read(fonts_dir.join("segoeui.ttf")) {
            fonts
                .font_data
                .insert("Segoe UI".into(), egui::FontData::from_owned(data).into());
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, "Segoe UI".into());
        }
        if let Ok(data) = std::fs::read(fonts_dir.join("segoeuib.ttf")) {
            fonts
                .font_data
                .insert(BOLD_FONT.into(), egui::FontData::from_owned(data).into());
            bold.insert(0, BOLD_FONT.into());
        }
    }
    fonts
        .families
        .insert(egui::FontFamily::Name(BOLD_FONT.into()), bold);
    context.set_fonts(fonts);
    context.global_style_mut(|style| {
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        style.spacing.item_spacing = Vec2::new(10.0, 9.0);
        style.spacing.button_padding = Vec2::new(14.0, 7.0);
        style.spacing.interact_size.y = 32.0;
        style.visuals.override_text_color = Some(INK);
        style.visuals.selection.bg_fill = HIGHLIGHT;
        style.visuals.selection.stroke.color = ACCENT;
        style.visuals.panel_fill = CANVAS;
        style.visuals.extreme_bg_color = FIELD;
        style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(244, 248, 248);
        style.visuals.widgets.hovered.weak_bg_fill = HIGHLIGHT;
    });
}

impl Desktop {
    pub(super) fn render(&mut self, root: &mut Ui, native: &eframe::Frame) {
        let compact = root.available_width() < 900.0;
        egui::Panel::top("desktop-header")
            .exact_size(60.0)
            .frame(
                Frame::new()
                    .fill(INK)
                    .inner_margin(egui::Margin::symmetric(23, 0)),
            )
            .show(root, |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(emphasized("Simulacrum").color(WHITE).size(26.0));
                    ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                        let on_settings = self.page == Page::Settings;
                        let settings =
                            egui::Button::new(RichText::new("⚙").size(21.0).color(WHITE))
                                .fill(if on_settings { ACCENT } else { INK })
                                .stroke(egui::Stroke::NONE)
                                .min_size(egui::vec2(36.0, 34.0))
                                .corner_radius(3);
                        let response = ui
                            .add_enabled(self.active.is_none(), settings)
                            .on_hover_text("Settings");
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                self.active.is_none(),
                                "Settings",
                            )
                        });
                        if response.clicked() {
                            self.open_settings();
                        }
                    });
                });
            });

        egui::Panel::left("desktop-navigation")
            .exact_size(171.0)
            .resizable(false)
            .frame(Frame::new().fill(WHITE).inner_margin(14))
            .show(root, |ui| {
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.y = 7.0;
                for (page, label) in [
                    (Page::Recover, "Recovery"),
                    (Page::Archives, "Archives"),
                    (Page::Devices, "Devices"),
                ] {
                    let selected = page == self.page;
                    if ui
                        .add_sized(
                            [ui.available_width(), 37.0],
                            egui::Button::new(())
                                .left_text(if selected {
                                    emphasized(label)
                                } else {
                                    RichText::new(label)
                                })
                                .fill(if selected { HIGHLIGHT } else { WHITE })
                                .stroke(egui::Stroke::NONE)
                                .corner_radius(2)
                                .selected(selected),
                        )
                        .clicked()
                    {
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
            .frame(Frame::new().fill(CANVAS).inner_margin(if compact {
                egui::Margin::symmetric(22, 15)
            } else {
                egui::Margin::same(32)
            }))
            .show(root, |ui| {
                if compact {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.spacing_mut().interact_size.y = 29.0;
                }
                egui::ScrollArea::vertical()
                    .id_salt("workspace")
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let has_work = self.active.is_some() || self.outcome.is_some();
                        if has_work && self.operation_page == self.page {
                            self.operation_heading(ui);
                            self.job_panel(ui, native);
                        } else {
                            match self.page {
                                Page::Recover => self.recovery_page(ui, native),
                                Page::Archives => self.archives_page(ui, native),
                                Page::Devices => self.devices_page(ui),
                                Page::Settings => self.settings_page(ui),
                            }
                            if self.active.is_some() {
                                ui.add_space(12.0);
                                self.job_panel(ui, native);
                            }
                        }
                    });
            });
        if self.close_pending {
            self.close_dialog(root.ctx());
        }
    }

    fn recent_jobs(&mut self, ui: &mut Ui) {
        if !self.recent_jobs.is_empty() || self.history_error.is_some() {
            ui.add_space(5.0);
            card(ui, |ui| {
                ui.add_enabled_ui(self.active.is_none(), |ui| {
                    ui.collapsing(RichText::new("Recent jobs").strong(), |ui| {
                        if let Some(error) = &self.history_error {
                            banner(
                                ui,
                                "Recent jobs unavailable",
                                "Browse to the job folder to continue.",
                                PALE_AMBER,
                                WARNING,
                            );
                            ui.collapsing("Show details", |ui| muted(ui, error));
                        }
                        for path in &self.recent_jobs {
                            ui.horizontal_wrapped(|ui| {
                                if secondary(ui, "Use folder").clicked() {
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
            });
        }
    }

    fn recovery_page(&mut self, ui: &mut Ui, native: &eframe::Frame) {
        heading(
            ui,
            "Recover a disk",
            "Copy readable data to a resumable job folder.",
        );
        let compact = ui.available_width() < 650.0;
        if !compact {
            self.recent_jobs(ui);
        }
        card(ui, |ui| {
            ui.add_enabled_ui(self.active.is_none(), |ui| {
                ui.label(RichText::new("Source").strong());
                ui.horizontal_wrapped(|ui| {
                    segment(ui, &mut self.source_kind, SourceKind::Raw, "Raw file");
                    if segment(ui, &mut self.source_kind, SourceKind::Disk, "Windows disk")
                        && self.inventory.is_empty()
                    {
                        self.refresh(ui.ctx());
                    }
                });
                match self.source_kind {
                    SourceKind::Raw => path_field(ui, native, "Raw source file", &mut self.raw_source, Picker::File),
                    SourceKind::Disk => {
                        if let Some(disk) = self.selected_disk() {
                            Frame::new().fill(WHITE).stroke(egui::Stroke::new(1.0, BORDER)).inner_margin(16).show(ui, |ui| {
                                ui.set_min_width(ui.available_width().min(690.0));
                                ui.colored_label(ACCENT, RichText::new("Selected disk").strong());
                                ui.label(RichText::new(format!("Disk {} · {}", disk.number, model(disk))).strong().size(20.0));
                                muted(ui, &format!("{} · {} · {}-byte sectors", size(disk.bytes), bus(disk), disk.sector_bytes));
                            });
                        }
                        self.disk_picker(ui);
                        muted(ui, "Select an offline or write-protected source. Disk access may require elevation.");
                    }
                }
                ui.add_space(7.0);
                path_field(ui, native, "Job folder", &mut self.job, Picker::Folder);
                muted(ui, "Enter a new folder, or choose an existing job folder to resume. Use healthy storage.");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.use_time_limit, "Set a time limit for this job");
                    if self.use_time_limit {
                        ui.add(egui::DragValue::new(&mut self.duration).range(1..=86_400).suffix(" seconds"));
                    }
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
        if compact {
            self.recent_jobs(ui);
        }
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        heading(ui, "Settings", "Defaults for new recovery jobs.");
        card(ui, |ui| {
            ui.label(RichText::new("Recovery").size(19.0).strong());
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(
                    &mut self.settings_draft.recovery_limit,
                    "Set a time limit by default",
                );
                if self.settings_draft.recovery_limit {
                    ui.add(
                        egui::DragValue::new(&mut self.settings_draft.recovery_seconds)
                            .range(1..=86_400)
                            .suffix(" seconds"),
                    );
                }
            });
            muted(ui, "Change the limit for an individual job in Recovery.");
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            ui.label(RichText::new("Automatic safeguards").size(19.0).strong());
            muted(
                ui,
                "Read timeouts, bounded retry budgets, and the no-progress limit still apply.",
            );
            muted(
                ui,
                "The engine records in-flight ranges before reads and flushes data before committing recovered ranges.",
            );
        });
        if let Some(error) = &self.settings_error {
            ui.add_space(6.0);
            banner(ui, "Settings unavailable", error, PALE_RED, ERROR);
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if secondary(ui, "Restore defaults").clicked() {
                self.settings_draft = Preferences::default();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary(ui, "Save changes", true) {
                    self.save_settings();
                }
                if secondary(ui, "Cancel").clicked() {
                    self.page = self.settings_return_page;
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
                        segment(ui, &mut self.archive_mode, mode, label);
                    }
                });
                ui.add_space(9.0);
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
                        muted(ui, "Missing source ranges are filled with zeros in a partial restore.");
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
            "Review attached disks before selecting a source.",
        );
        card(ui, |ui| {
            self.disk_picker(ui);
            if let Some((_, fingerprint)) = self.selection {
                let mut identity: String = fingerprint
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                ui.add_space(9.0);
                ui.label(RichText::new("Selected identity").strong());
                if let Some(disk) = self.selected_disk() {
                    if disk.needs_usb_nvme {
                        identity.insert_str(0, "usb-nvme:");
                    }
                    muted(ui, &format!("{}-byte logical sectors", disk.sector_bytes));
                }
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&identity).monospace().size(12.0)).wrap(),
                    );
                    if secondary(ui, "Copy fingerprint").clicked() {
                        ui.ctx().copy_text(identity);
                    }
                });
                if primary(ui, "Use selected disk for recovery", self.active.is_none()) {
                    self.page = Page::Recover;
                    self.source_kind = SourceKind::Disk;
                    self.outcome = None;
                }
            }
        });
    }

    fn selected_disk(&self) -> Option<&Disk> {
        let (number, fingerprint) = self.selection?;
        self.inventory
            .iter()
            .find(|disk| disk.number == number && disk.fingerprint == Some(fingerprint))
    }

    fn disk_picker(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.active.is_none() && self.scan.is_none(),
                    outlined("Refresh disks"),
                )
                .clicked()
            {
                self.refresh(ui.ctx());
            }
            let can_check = self.active.is_none() && self.scan.is_none() && self.scan_errors.is_empty();
            if self.inventory.iter().any(|d| d.needs_usb_nvme)
                && ui.add_enabled(can_check, outlined("Check USB NVMe"))
                    .on_hover_text("Check controller and namespace on supported bridges. Requires administrator access.")
                    .clicked()
                && confirm_usb_check()
            {
                self.scan_devices(ui.ctx(), true);
            }
            if self.scan.is_some() {
                ui.spinner();
                muted(ui, "Reading device metadata…");
            } else if self.scan_errors.is_empty() {
                muted(ui, &format!("{} attached", self.inventory.len()));
            }
        });
        if self.refresh_needed && self.active.is_some() {
            banner(
                ui,
                "Device change detected",
                "Inventory refresh is queued until the active operation ends.",
                PALE_NEUTRAL,
                INK,
            );
        }
        if let Some(error) = &self.watch_error {
            banner(
                ui,
                "Automatic refresh unavailable",
                "Use Refresh disks to check for device changes.",
                PALE_AMBER,
                WARNING,
            );
            ui.collapsing("Automatic refresh details", |ui| muted(ui, error));
        }
        if !self.scan_errors.is_empty() {
            let (title, action) = match self.scan_failure {
                Some(std::io::ErrorKind::PermissionDenied) => (
                    "Administrator access required",
                    "Restart Simulacrum as administrator to check USB NVMe drives. Refresh disks to return to the standard list.",
                ),
                Some(std::io::ErrorKind::TimedOut) => (
                    "Device check timed out",
                    "Check the connection before refreshing. A device may still be processing a request.",
                ),
                _ => (
                    "Device scan incomplete",
                    "Refresh before selecting a disk. Windows could not identify every device.",
                ),
            };
            banner(ui, title, action, PALE_AMBER, WARNING);
            ui.collapsing("Device scan details", |ui| {
                for error in &self.scan_errors {
                    muted(ui, error);
                }
            });
        }
        if self.inventory.is_empty() && self.scan.is_none() && self.scan_errors.is_empty() {
            muted(ui, "Refresh to list attached disks.");
        }
        egui::ScrollArea::vertical()
            .id_salt("device-list")
            .max_height(225.0)
            .show(ui, |ui| {
                if self.inventory.is_empty() {
                    return;
                }
                let selected_number = self.selection.map(|(number, _)| number);
                let selected_row = self
                    .inventory
                    .iter()
                    .position(|disk| Some(disk.number) == selected_number)
                    .map(|row| row + 1);
                let usable =
                    self.scan_errors.is_empty() && self.scan.is_none() && self.active.is_none();
                let width = ui.available_width() - 45.0;
                let sizes = [0.13, 0.28, 0.18, 0.12, 0.29].map(|fraction| width * fraction);
                egui::Grid::new("disk-metadata")
                    .num_columns(5)
                    .spacing([8.0, 4.0])
                    .min_row_height(34.0)
                    .with_row_color(move |row, _| match row {
                        0 => None,
                        _ if Some(row) == selected_row => Some(HIGHLIGHT),
                        _ => Some(FIELD),
                    })
                    .show(ui, |ui| {
                        for (label, width) in ["Disk", "Model", "Capacity", "Bus", "Identity"]
                            .iter()
                            .zip(sizes)
                        {
                            disk_cell(ui, label, width, INK, true);
                        }
                        ui.end_row();
                        for disk in &self.inventory {
                            let candidate = disk
                                .fingerprint
                                .map(|fingerprint| (disk.number, fingerprint));
                            let selected = candidate.is_some() && candidate == self.selection;
                            let (status, color) = if candidate.is_none() && disk.needs_usb_nvme {
                                ("Check required", WARNING)
                            } else if candidate.is_none() {
                                ("Missing or ambiguous", WARNING)
                            } else if !usable {
                                ("Selection unavailable", MUTED)
                            } else if selected {
                                ("Selected", ACCENT)
                            } else if disk.needs_usb_nvme {
                                ("NVMe verified", ACCENT)
                            } else {
                                ("Identity available", MUTED)
                            };
                            ui.add_sized(
                                [sizes[0], 30.0],
                                egui::Label::new(format!("Disk {}", disk.number)).truncate(),
                            );
                            let name = model(disk);
                            let response = ui
                                .add_enabled_ui(usable && candidate.is_some(), |ui| {
                                    ui.add_sized(
                                        [sizes[1], 30.0],
                                        egui::Button::new(name)
                                            .frame(false)
                                            .selected(selected)
                                            .truncate(),
                                    )
                                })
                                .inner
                                .on_hover_text(disk_label(disk));
                            if response.clicked() {
                                self.selection = candidate;
                            }
                            disk_cell(ui, &size(disk.bytes), sizes[2], INK, false);
                            disk_cell(ui, bus(disk), sizes[3], INK, false);
                            disk_cell(ui, status, sizes[4], color, false);
                            ui.end_row();
                        }
                    });
            });
    }
}

fn confirm_usb_check() -> bool {
    rfd::MessageDialog::new()
        .set_title("Check USB NVMe sources")
        .set_description(concat!(
            "Continue only if all connected Realtek 0BDA:9210 and JMicron 152D:0562 enclosures ",
            "contain NVMe drives. Simulacrum will check each one now and again when recovery starts. ",
            "Administrator access is required. No sectors will be written."
        ))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show() == rfd::MessageDialogResult::Yes
}

fn heading(ui: &mut Ui, title: &str, detail: &str) {
    let compact = ui.available_width() < 650.0;
    ui.label(emphasized(title).size(if compact { 28.0 } else { 32.0 }));
    muted(ui, detail);
    ui.add_space(if compact { 7.0 } else { 12.0 });
}

fn card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let inset = if ui.available_width() < 650.0 { 16 } else { 24 };
    Frame::new()
        .fill(WHITE)
        .corner_radius(4)
        .inner_margin(inset)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            body(ui);
        });
}

fn muted(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(MUTED));
}

fn emphasized(text: impl Into<String>) -> RichText {
    RichText::new(text)
        .family(egui::FontFamily::Name(BOLD_FONT.into()))
        .strong()
}

fn banner(ui: &mut Ui, title: &str, detail: &str, fill: Color32, ink: Color32) {
    Frame::new()
        .fill(fill)
        .inner_margin(14)
        .corner_radius(2)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(emphasized(title).color(ink).size(16.0));
            ui.label(RichText::new(detail).color(ink));
        });
}

fn outlined(text: &str) -> egui::Button<'_> {
    egui::Button::new(emphasized(text))
        .fill(WHITE)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .corner_radius(2)
        .min_size(egui::vec2(0.0, 32.0))
}

fn secondary(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(outlined(text))
}

fn segment<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, choice: T, label: &str) -> bool {
    let checked = *value == choice;
    if ui
        .add(
            outlined(label)
                .fill(if checked { HIGHLIGHT } else { WHITE })
                .selected(checked),
        )
        .clicked()
        && !checked
    {
        *value = choice;
        return true;
    }
    false
}

fn disk_cell(ui: &mut Ui, text: &str, width: f32, color: Color32, bold: bool) {
    let mut label = RichText::new(text).color(color);
    if bold {
        label = emphasized(text).color(color);
    }
    ui.add_sized(
        [width, 30.0],
        egui::Label::new(label).halign(Align::Min).truncate(),
    )
    .on_hover_text(text);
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
        egui::Button::new(emphasized(text).color(ink))
            .fill(fill)
            .stroke(egui::Stroke::NONE)
            .corner_radius(2)
            .min_size(Vec2::new(138.0, 39.0)),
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
            let width = (ui.available_width() - 160.0).clamp(130.0, 690.0);
            let input = ui.add(egui::TextEdit::singleline(&mut field.text).desired_width(width));
            if input.labelled_by(caption.id).changed() {
                field.picked = None;
                field.error = None;
            }
            let button = if matches!(picker, Picker::ArchiveParent) {
                "Choose parent…"
            } else {
                "Browse…"
            };
            if secondary(ui, button).clicked() {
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
        if let Some(error) = field.error {
            ui.colored_label(ERROR, error);
        }
    });
}

pub(super) fn disk_label(disk: &Disk) -> String {
    format!(
        "Disk {} · {} · {} · {}",
        disk.number,
        model(disk),
        size(disk.bytes),
        bus(disk)
    )
}

fn model(disk: &Disk) -> &str {
    disk.model.as_deref().unwrap_or("Unknown model")
}

fn bus(disk: &Disk) -> &'static str {
    match disk.bus_type {
        1 => "SCSI",
        3 => "ATA",
        7 => "USB",
        10 => "SAS",
        11 => "SATA",
        14 | 15 => "Virtual",
        17 => "NVMe",
        _ => "Other bus",
    }
}

fn size(bytes: u64) -> String {
    for (factor, unit) in [
        (1u64 << 40, "TiB"),
        (1 << 30, "GiB"),
        (1 << 20, "MiB"),
        (1 << 10, "KiB"),
    ] {
        if bytes >= factor {
            return format!("{:.1} {unit}", bytes as f64 / factor as f64);
        }
    }
    format!("{bytes} B")
}
