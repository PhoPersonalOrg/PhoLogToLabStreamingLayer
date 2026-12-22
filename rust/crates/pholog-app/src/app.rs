use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};
use markers_core::{parse_time_offset, ButtonKind, EventBoardConfig};
use pholog_asr::{
    CohereModelChoice, LiveTranscriber, LiveTranscriberConfig, TranscriptStyleChoice,
};
use pholog_audio::{
    list_input_devices, LiveLogCsvWriter, MeterState, MicCaptureHub, VadStatusMonitor,
};
use pholog_settings::{
    audio_device_name_from_label, default_live_transcripts_dir, load_live_audio_settings,
    load_live_log_csv_settings, load_recording_settings, load_transcription_settings,
    preferred_audio_device_label, save_live_audio_settings, save_live_log_csv_settings,
    save_recording_settings, save_transcription_settings, LiveAudioSettings, LiveLogCsvSettings,
    RecordingSettings, TranscriptionSettings, PREFERRED_MIC_DEVICE_SUBSTRING,
};

use crate::session::{load_eventboard, LoggerSession};
use crate::tray::{restore_logger_window, take_exit_requested, TrayAction, TrayController};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Recording,
    Settings,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum DockTab {
    LogHistory,
    Console,
}

pub struct PhoLogApp {
    session: LoggerSession,
    board: EventBoardConfig,
    button_offsets: HashMap<String, String>,
    active_toggles: HashSet<String>,
    tab: Tab,
    dock_expanded: bool,
    dock_height: f32,
    dock_tab: DockTab,
    manual_log: String,
    console_lines: Vec<String>,
    confirm_exit: bool,
    quitting: bool,
    minimized: bool,
    quick_log_open: bool,
    quick_log_draft: String,
    tray: Option<TrayController>,
    hub: MicCaptureHub,
    vad: VadStatusMonitor,
    meter: MeterState,
    transcriber: LiveTranscriber,
    transcription_running: bool,
    recording_settings: RecordingSettings,
    live_audio: LiveAudioSettings,
    transcription: TranscriptionSettings,
    csv_settings: LiveLogCsvSettings,
    device_labels: Vec<String>,
    selected_device_label: String,
    last_refresh: Instant,
    xdf_folder_edit: String,
}

impl PhoLogApp {
    pub fn new(_cc: &eframe::CreationContext<'_>, xdf_folder: PathBuf) -> Self {
        let recording_settings = load_recording_settings();
        let live_audio = load_live_audio_settings();
        let transcription = load_transcription_settings();
        let csv_settings = load_live_log_csv_settings(&xdf_folder);
        let csv_dir = csv_settings
            .output_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| xdf_folder.join("CSV"));
        let mut csv = LiveLogCsvWriter::new(csv_settings.enabled, Some(csv_dir));
        csv.start(None);

        let hub = MicCaptureHub::new();
        let mut vad = VadStatusMonitor::new(hub.clone());
        let device_labels = list_input_devices();
        let selected_device_label = if let Some(saved) = &live_audio.mic_device_name {
            device_labels
                .iter()
                .find(|l| audio_device_name_from_label(l) == *saved)
                .cloned()
                .unwrap_or_else(|| {
                    preferred_audio_device_label(
                        &device_labels,
                        PREFERRED_MIC_DEVICE_SUBSTRING,
                        "Default",
                    )
                })
        } else {
            preferred_audio_device_label(&device_labels, PREFERRED_MIC_DEVICE_SUBSTRING, "Default")
        };
        let device_name = {
            let name = audio_device_name_from_label(&selected_device_label);
            if name == "Default" {
                None
            } else {
                Some(name)
            }
        };
        vad.start(device_name);

        let mut session = LoggerSession::new(xdf_folder.clone(), recording_settings.clone(), csv, hub.clone());
        session.mic_device = {
            let name = audio_device_name_from_label(&selected_device_label);
            if name == "Default" {
                None
            } else {
                Some(name)
            }
        };
        let board = load_eventboard();
        let mut button_offsets = HashMap::new();
        for btn in &board.buttons {
            button_offsets.insert(btn.id.clone(), "0s".to_string());
        }

        Self {
            session,
            board,
            button_offsets,
            active_toggles: HashSet::new(),
            tab: Tab::Recording,
            dock_expanded: true,
            dock_height: 180.0,
            dock_tab: DockTab::LogHistory,
            manual_log: String::new(),
            console_lines: Vec::new(),
            confirm_exit: false,
            quitting: false,
            minimized: false,
            quick_log_open: false,
            quick_log_draft: String::new(),
            tray: None,
            hub: hub.clone(),
            vad,
            meter: MeterState::default(),
            transcriber: LiveTranscriber::new(hub),
            transcription_running: false,
            recording_settings,
            live_audio,
            transcription,
            csv_settings,
            device_labels,
            selected_device_label,
            last_refresh: Instant::now() - Duration::from_secs(3),
            xdf_folder_edit: xdf_folder.display().to_string(),
        }
    }

    fn selected_device_name(&self) -> Option<String> {
        let name = audio_device_name_from_label(&self.selected_device_label);
        if name == "Default" {
            None
        } else {
            Some(name)
        }
    }

    fn persist_settings(&mut self) {
        let _ = save_recording_settings(&self.recording_settings);
        let _ = save_live_audio_settings(&self.live_audio);
        let _ = save_transcription_settings(&self.transcription);
        let _ = save_live_log_csv_settings(&self.csv_settings);
        self.session.settings = self.recording_settings.clone();
    }

    fn handle_tray(&mut self, ctx: &egui::Context) {
        let actions = self
            .tray
            .as_ref()
            .map(|t| t.drain())
            .unwrap_or_default();
        for action in actions {
            match action {
                TrayAction::Show => {
                    self.restore_from_tray(ctx);
                }
                TrayAction::QuickLog => {
                    self.quick_log_open = true;
                    self.restore_from_tray(ctx);
                }
                TrayAction::Exit => {
                    self.quit_app(ctx);
                }
            }
        }
        if let Some(tray) = &self.tray {
            let tip = if self.session.recording {
                format!(
                    "PhoLog RECORDING {}",
                    self.session
                        .xdf_filename
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                )
            } else {
                "PhoLog (idle)".to_string()
            };
            tray.set_recording(self.session.recording, &tip);
        }
    }

    fn quit_app(&mut self, ctx: &egui::Context) {
        if !self.quitting {
            self.quitting = true;
            self.confirm_exit = false;
            // eframe can ignore Close after a tray menu or cancelled X click, so
            // force the process down if the event loop is still alive.
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(1500));
                std::process::exit(0);
            });
            self.session.shutdown();
            self.transcriber.stop();
            self.vad.stop();
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        ctx.request_repaint();
    }

    fn restore_from_tray(&mut self, ctx: &egui::Context) {
        self.minimized = false;
        restore_logger_window();
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn tick(&mut self) {
        if self.last_refresh.elapsed() >= Duration::from_secs(2) {
            self.session.refresh_streams();
            self.session.maybe_auto_start();
            self.last_refresh = Instant::now();
        }
        self.session.maybe_auto_split();
        let snap = self.vad.snapshot();
        self.meter
            .set_level_db(snap.level_db, Instant::now().elapsed().as_secs_f32());
        for emission in self.transcriber.drain_emissions() {
            self.session.log(format!("transcript: {}", emission.text));
        }
    }
}

impl eframe::App for PhoLogApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.tray.is_none() {
            self.tray = Some(TrayController::init(ctx));
        }
        self.handle_tray(ctx);
        if take_exit_requested() {
            self.quit_app(ctx);
        }
        self.tick();
        ctx.request_repaint_after(Duration::from_millis(100));

        if ctx.input(|i| i.viewport().close_requested()) && !self.minimized && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_exit = true;
        }

        if self.minimized {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label("PhoLog is running in the tray.");
            });
            return;
        }

        egui::TopBottomPanel::bottom("vad_footer").show(ctx, |ui| {
            let snap = self.vad.snapshot();
            let [r, g, b] = snap.state.rgb();
            ui.horizontal(|ui| {
                ui.colored_label(Color32::from_rgb(r, g, b), snap.state.label());
                ui.add(egui::ProgressBar::new(self.meter.fill_fraction()).desired_width(120.0));
                ui.label(format!("{:.0} dB", snap.level_db));
            });
        });

        let mut dock_panel = egui::TopBottomPanel::bottom("log_dock");
        if self.dock_expanded {
            dock_panel = dock_panel
                .resizable(true)
                .default_height(self.dock_height)
                .min_height(80.0);
        } else {
            dock_panel = dock_panel.resizable(false).exact_height(32.0);
        }
        let dock = dock_panel.show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .button(if self.dock_expanded { "Hide log" } else { "Show log" })
                    .clicked()
                {
                    self.dock_expanded = !self.dock_expanded;
                }
                ui.selectable_value(&mut self.dock_tab, DockTab::LogHistory, "Log History");
                ui.selectable_value(&mut self.dock_tab, DockTab::Console, "Console Output");
            });
            if self.dock_expanded {
                // Fill the panel so a drag keeps the new height instead of snapping
                // back to the log text's content height.
                ui.set_min_height(ui.available_height());
                egui::ScrollArea::vertical()
                    .id_salt("log_dock_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        match self.dock_tab {
                            DockTab::LogHistory => {
                                for (ts, msg) in &self.session.log_lines {
                                    ui.label(format!("{ts}  {msg}"));
                                }
                            }
                            DockTab::Console => {
                                if self.console_lines.is_empty() {
                                    ui.label("Console capture is mirrored from status notices.");
                                }
                                if let Some(notice) = &self.session.last_notice {
                                    ui.label(notice);
                                }
                                ui.label(format!("Transcription: {}", self.transcriber.status()));
                            }
                        }
                    });
            }
        });
        if self.dock_expanded {
            self.dock_height = dock.response.rect.height().max(80.0);
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Recording, "Recording");
                ui.selectable_value(&mut self.tab, Tab::Settings, "Settings");
                if ui.button("Minimize to Tray").clicked() {
                    self.minimized = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                }
            });
            ui.separator();
            match self.tab {
                Tab::Recording => self.ui_recording(ui),
                Tab::Settings => self.ui_settings(ui),
            }
        });

        if self.confirm_exit {
            egui::Window::new("Confirm exit")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Quit the app, or minimize it to the system tray?");
                    ui.horizontal(|ui| {
                        if ui.button("Quit app").clicked() {
                            self.quit_app(ctx);
                        }
                        if ui.button("Minimize to system tray").clicked() {
                            self.confirm_exit = false;
                            self.minimized = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                        }
                    });
                });
        }

        if self.quick_log_open {
            egui::Window::new("Quick Log")
                .collapsible(false)
                .show(ctx, |ui| {
                    let resp = ui.text_edit_singleline(&mut self.quick_log_draft);
                    resp.request_focus();
                    if ui.button("Log").clicked()
                        || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        let text = self.quick_log_draft.trim().to_string();
                        if !text.is_empty() {
                            self.session.emit_text(&text);
                        }
                        self.quick_log_draft.clear();
                        self.quick_log_open = false;
                    }
                    if ui.button("Cancel").clicked() {
                        self.quick_log_open = false;
                    }
                });
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.transcriber.stop();
        self.vad.stop();
        self.session.shutdown();
    }
}

impl PhoLogApp {
    fn ui_recording(&mut self, ui: &mut egui::Ui) {
        let lsl = if lsl_ffi::is_available() {
            RichText::new("LSL Status: liblsl available").color(Color32::from_rgb(0, 140, 0))
        } else {
            RichText::new("LSL Status: liblsl not found").color(Color32::from_rgb(180, 80, 0))
        };
        ui.label(lsl);
        ui.group(|ui| {
            ui.label("XDF Recording");
            ui.horizontal(|ui| {
                if self.session.recording {
                    ui.colored_label(Color32::from_rgb(0, 140, 0), "Recording...");
                } else {
                    ui.colored_label(Color32::from_rgb(180, 0, 0), "Not Recording");
                }
                if ui
                    .add_enabled(!self.session.recording, egui::Button::new("Start Recording"))
                    .clicked()
                {
                    self.session.start_recording(false);
                }
                if ui
                    .add_enabled(self.session.recording, egui::Button::new("Stop Recording"))
                    .clicked()
                {
                    self.session.stop_recording();
                }
                if ui
                    .add_enabled(self.session.recording, egui::Button::new("Split Recording"))
                    .clicked()
                {
                    self.session.split_recording();
                }
            });
            if let Some(path) = &self.session.xdf_filename {
                ui.label(format!("File: {}", path.display()));
            }
        });

        ui.group(|ui| {
            ui.label("Stream monitor");
            egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                let streams = self.session.discovered().to_vec();
                for stream in streams {
                    let mut selected = self.session.selected_uids.contains(&stream.uid);
                    if ui
                        .checkbox(
                            &mut selected,
                            format!(
                                "{}  ({}, {} ch)",
                                stream.name, stream.stream_type, stream.channel_count
                            ),
                        )
                        .changed()
                    {
                        if selected {
                            self.session.selected_uids.insert(stream.uid.clone());
                        } else if !pholog_settings::OWN_STREAM_NAMES.contains(&stream.name.as_str())
                        {
                            self.session.selected_uids.remove(&stream.uid);
                        }
                    }
                }
            });
        });

        ui.group(|ui| {
            ui.label(&self.board.title);
            egui::Grid::new("eventboard").show(ui, |ui| {
                for row in 1..=3 {
                    for col in 1..=5 {
                        if let Some(btn) = self
                            .board
                            .buttons
                            .iter()
                            .find(|b| b.row == row && b.col == col)
                            .cloned()
                        {
                            ui.vertical(|ui| {
                                let color = btn
                                    .rgb_color()
                                    .map(|c| Color32::from_rgb(c[0], c[1], c[2]))
                                    .unwrap_or(Color32::GRAY);
                                let active = self.active_toggles.contains(&btn.id);
                                let label = if btn.kind == ButtonKind::Toggleable && active {
                                    format!("{} *", btn.text)
                                } else {
                                    btn.text.clone()
                                };
                                if ui
                                    .add(egui::Button::new(RichText::new(label).color(Color32::WHITE)).fill(color))
                                    .clicked()
                                {
                                    let offset = self
                                        .button_offsets
                                        .get(&btn.id)
                                        .and_then(|s| parse_time_offset(s).ok())
                                        .unwrap_or(0.0);
                                    let toggle = if btn.kind == ButtonKind::Toggleable {
                                        let now_on = !self.active_toggles.contains(&btn.id);
                                        if now_on {
                                            self.active_toggles.insert(btn.id.clone());
                                        } else {
                                            self.active_toggles.remove(&btn.id);
                                        }
                                        Some(now_on)
                                    } else {
                                        None
                                    };
                                    let _ = self.session.markers.sink_mut().emit_board_event_with_offset(
                                        &btn, offset, toggle,
                                    );
                                    self.session.log(format!("EventBoard: {}", btn.event_name));
                                }
                                let offset = self.button_offsets.entry(btn.id.clone()).or_insert_with(|| "0s".into());
                                ui.add(egui::TextEdit::singleline(offset).desired_width(48.0));
                            });
                        } else {
                            ui.label("");
                        }
                    }
                    ui.end_row();
                }
            });
        });

        ui.group(|ui| {
            ui.label("Manual Log");
            ui.horizontal(|ui| {
                let resp = ui.text_edit_singleline(&mut self.manual_log);
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button("Log").clicked() || enter {
                    let text = self.manual_log.trim().to_string();
                    if !text.is_empty() {
                        self.session.emit_text(&text);
                    }
                    self.manual_log.clear();
                    resp.request_focus();
                }
            });
        });
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        ui.group(|ui| {
            ui.label("Live Audio Transcription");
            ui.horizontal(|ui| {
                ui.label("Mic");
                egui::ComboBox::from_id_salt("mic")
                    .selected_text(&self.selected_device_label)
                    .show_ui(ui, |ui| {
                        for label in self.device_labels.clone() {
                            ui.selectable_value(&mut self.selected_device_label, label.clone(), label);
                        }
                    });
                if ui.button("Apply mic").clicked() {
                    let name = self.selected_device_name();
                    self.live_audio.mic_device_name = name.clone();
                    self.session.mic_device = name.clone();
                    let _ = self.hub.set_device(name.as_deref());
                    self.vad.set_device(name);
                    self.persist_settings();
                }
            });
            ui.horizontal(|ui| {
                ui.label("Model");
                egui::ComboBox::from_id_salt("model")
                    .selected_text(&self.transcription.model)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.transcription.model,
                            "cohere-transcribe-2-nano".to_string(),
                            "cohere-transcribe-2-nano",
                        );
                        ui.selectable_value(
                            &mut self.transcription.model,
                            "cohere-transcribe-2".to_string(),
                            "cohere-transcribe-2",
                        );
                    });
                ui.checkbox(&mut self.transcription.vad_filter, "VAD filter (batch)");
            });
            ui.horizontal(|ui| {
                if !self.transcription_running {
                    if ui.button("Start transcription").clicked() {
                        let cfg = LiveTranscriberConfig {
                            model: CohereModelChoice::from_name(&self.transcription.model),
                            language: Some(self.transcription.language.clone()),
                            style: TranscriptStyleChoice::from_name(
                                &self.transcription.cohere_transcript_mode,
                            ),
                            chunk_length_s: self.transcription.chunk_length_s,
                            step_s: self.transcription.step_s,
                            output_dir: default_live_transcripts_dir(&self.session.xdf_folder),
                            device_name: self.selected_device_name(),
                        };
                        if let Err(err) = self.transcriber.start(cfg) {
                            self.session.last_notice = Some(err);
                        } else {
                            self.transcription_running = true;
                            self.persist_settings();
                        }
                    }
                } else if ui.button("Stop transcription").clicked() {
                    self.transcriber.stop();
                    self.transcription_running = false;
                }
            });
        });

        ui.group(|ui| {
            ui.label("Live Log CSV");
            if ui
                .checkbox(&mut self.csv_settings.enabled, "Write live_log CSV")
                .changed()
            {
                self.session.csv.set_enabled(self.csv_settings.enabled);
                self.persist_settings();
            }
        });

        ui.group(|ui| {
            ui.label("XDF Recording preferences");
            ui.checkbox(
                &mut self.recording_settings.auto_start_on_startup,
                "Auto-start recording on launch",
            );
            ui.checkbox(
                &mut self.recording_settings.auto_add_new_streams,
                "Auto-add new streams",
            );
            ui.checkbox(
                &mut self.recording_settings.record_raw_audio,
                "Record raw audio with XDF",
            );
            ui.horizontal(|ui| {
                ui.label("Auto-split minutes (0=off)");
                ui.add(egui::DragValue::new(&mut self.recording_settings.auto_split_minutes).range(0..=1440));
            });
            ui.horizontal(|ui| {
                ui.label("XDF folder");
                ui.text_edit_singleline(&mut self.xdf_folder_edit);
                if ui.button("Browse").clicked() {
                    if let Some(path) = rfd::FileDialog::new().pick_folder() {
                        self.xdf_folder_edit = path.display().to_string();
                    }
                }
            });
            if ui.button("Save settings").clicked() {
                self.session.xdf_folder = PathBuf::from(&self.xdf_folder_edit);
                self.persist_settings();
            }
        });
    }
}
