//! Recording lifecycle: markers, XDF start/stop/split, raw audio pairing.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::Local;
use markers_core::{EventBoardConfig, LslMarkerLogger, MarkerSink, StubMarkerSink};
use pholog_audio::{
    format_audio_file_started, format_audio_file_stopped, LiveLogCsvWriter, MicCaptureHub,
    RawAudioRecorder,
};
use pholog_settings::{
    stream_included_in_default_selection, wav_path_for_xdf_filename, RecordingSettings,
};
use recorder_core::engine::LslRecordingEngine;
use recorder_core::{RecordingEngine, RecordingSessionParams, StreamDescriptor};

pub enum MarkerBackend {
    Live(LslMarkerLogger),
    Stub(StubMarkerSink),
}

impl MarkerBackend {
    pub fn new_auto() -> (Self, Vec<String>, Option<String>) {
        if lsl_ffi::is_available() {
            match LslMarkerLogger::new() {
                Ok(live) => {
                    let uids = live.outlet_uids();
                    return (Self::Live(live), uids, None);
                }
                Err(err) => {
                    return (
                        Self::Stub(StubMarkerSink::default()),
                        Vec::new(),
                        Some(format!("LSL marker fallback to in-memory stub: {err}")),
                    );
                }
            }
        }
        (
            Self::Stub(StubMarkerSink::default()),
            Vec::new(),
            Some("liblsl not found; using in-memory marker preview".to_string()),
        )
    }

    pub fn sink_mut(&mut self) -> &mut dyn MarkerSink {
        match self {
            Self::Live(l) => l,
            Self::Stub(s) => s,
        }
    }

}

pub struct LoggerSession {
    pub xdf_folder: PathBuf,
    pub markers: MarkerBackend,
    pub recorder: LslRecordingEngine,
    pub selected_uids: HashSet<String>,
    pub recording: bool,
    pub xdf_filename: Option<PathBuf>,
    pub recording_started_at: Option<Instant>,
    pub next_split_at: Option<Instant>,
    pub settings: RecordingSettings,
    pub log_lines: Vec<(String, String)>,
    pub csv: LiveLogCsvWriter,
    pub raw_audio: RawAudioRecorder,
    #[allow(dead_code)]
    pub hub: MicCaptureHub,
    pub auto_start_attempted: bool,
    pub last_notice: Option<String>,
    pub mic_device: Option<String>,
}

impl LoggerSession {
    pub fn new(xdf_folder: PathBuf, settings: RecordingSettings, csv: LiveLogCsvWriter, hub: MicCaptureHub) -> Self {
        let (markers, marker_uids, warn) = MarkerBackend::new_auto();
        let mut recorder = LslRecordingEngine::new();
        let mut selected_uids = HashSet::new();
        for uid in marker_uids {
            recorder.register_in_process_uid(uid.clone());
            selected_uids.insert(uid);
        }
        Self {
            xdf_folder,
            markers,
            recorder,
            selected_uids,
            recording: false,
            xdf_filename: None,
            recording_started_at: None,
            next_split_at: None,
            settings,
            log_lines: Vec::new(),
            csv,
            raw_audio: RawAudioRecorder::new(hub.clone()),
            hub,
            auto_start_attempted: false,
            last_notice: warn,
            mic_device: None,
        }
    }

    pub fn log(&mut self, message: impl Into<String>) {
        let message = message.into();
        let ts = Local::now().format("%Y-%m-%d %I:%M:%S %p").to_string();
        self.csv.append(&ts, &message);
        self.log_lines.push((ts, message));
        if self.log_lines.len() > 2000 {
            self.log_lines.drain(0..500);
        }
    }

    pub fn emit_text(&mut self, text: impl AsRef<str>) {
        let text = text.as_ref();
        if let Err(err) = self.markers.sink_mut().emit_text(text) {
            self.last_notice = Some(format!("TextLogger push failed: {err}"));
        }
        self.log(text.to_string());
    }

    pub fn refresh_streams(&mut self) {
        if let Err(err) = self.recorder.refresh_with_timeout(0.6) {
            self.last_notice = Some(format!("stream discovery failed: {err}"));
            return;
        }
        for stream in self.recorder.discovered_streams() {
            if stream_included_in_default_selection(&stream.name) {
                if stream.name == "IOGraph_Mouse" {
                    continue;
                }
                if !self.selected_uids.contains(&stream.uid) {
                    self.selected_uids.insert(stream.uid.clone());
                }
            }
        }
        if self.recording && self.settings.auto_add_new_streams {
            // Late streams are attached by recorder-core watch predicates.
        }
    }

    pub fn discovered(&self) -> &[StreamDescriptor] {
        self.recorder.discovered_streams()
    }

    fn selected_streams(&self) -> Vec<StreamDescriptor> {
        self.recorder
            .discovered_streams()
            .iter()
            .filter(|s| self.selected_uids.contains(&s.uid))
            .cloned()
            .collect()
    }

    fn next_xdf_path(&self) -> PathBuf {
        let _ = std::fs::create_dir_all(&self.xdf_folder);
        self.xdf_folder.join(format!(
            "{}_log.xdf",
            Local::now().format("%Y%m%d_%H%M%S")
        ))
    }

    pub fn start_recording(&mut self, auto: bool) {
        self.refresh_streams();
        let streams = self.selected_streams();
        if streams.is_empty() {
            self.last_notice = Some("No LSL streams selected for recording".to_string());
            return;
        }
        let filename = self.next_xdf_path();
        let watch_predicates = if self.settings.auto_add_new_streams {
            vec!["name!='IOGraph_Mouse'".to_string()]
        } else {
            Vec::new()
        };
        let params = RecordingSessionParams {
            filename: filename.clone(),
            streams,
            watch_predicates,
            sync_options: Default::default(),
            collect_offsets: true,
        };
        match self.recorder.start(params) {
            Ok(()) => {
                self.recording = true;
                self.xdf_filename = Some(filename.clone());
                self.recording_started_at = Some(Instant::now());
                self.schedule_split();
                if auto {
                    self.emit_text(format!(
                        "RECORDING_AUTO_STARTED: {}",
                        filename.display()
                    ));
                }
                self.start_raw_audio_if_enabled();
                self.log(format!("XDF Recording started ({})", filename.display()));
            }
            Err(err) => {
                self.last_notice = Some(format!("failed to start recording: {err}"));
            }
        }
    }

    pub fn stop_recording(&mut self) {
        if !self.recording {
            return;
        }
        self.stop_raw_audio();
        if let Some(path) = &self.xdf_filename {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("recording.xdf");
            self.emit_text(format!("RECORDING_STOPPED: {name}"));
        }
        if let Err(err) = self.recorder.stop() {
            self.last_notice = Some(format!("failed to stop recording: {err}"));
        } else {
            self.log("XDF Recording stopped and saved");
        }
        self.recording = false;
        self.next_split_at = None;
        self.recording_started_at = None;
    }

    pub fn split_recording(&mut self) {
        if !self.recording {
            return;
        }
        self.stop_raw_audio();
        let _ = self.recorder.stop();
        self.recording = false;
        self.start_recording(false);
        if let Some(path) = &self.xdf_filename {
            self.emit_text(format!("RECORDING_SPLIT_NEW_FILE: {}", path.display()));
        }
    }

    pub fn maybe_auto_split(&mut self) {
        if let Some(when) = self.next_split_at {
            if Instant::now() >= when {
                self.split_recording();
            }
        }
    }

    fn schedule_split(&mut self) {
        let minutes = self.settings.auto_split_minutes;
        if minutes <= 0 {
            self.next_split_at = None;
            return;
        }
        self.next_split_at = Some(Instant::now() + Duration::from_secs(minutes as u64 * 60));
    }

    fn start_raw_audio_if_enabled(&mut self) {
        if !self.settings.record_raw_audio {
            return;
        }
        let Some(xdf) = self.xdf_filename.clone() else {
            return;
        };
        let wav = wav_path_for_xdf_filename(&xdf);
        let device = self.mic_device.clone();
        match self.raw_audio.start(
            &wav,
            device.as_deref(),
            || lsl_ffi::local_clock().unwrap_or(0.0),
            {
                // Marker emission happens after start returns, using the WAV path.
                |_info| {}
            },
        ) {
            Ok(path) => {
                let lsl = lsl_ffi::local_clock().ok();
                self.emit_text(format_audio_file_started(
                    &path.display().to_string(),
                    16_000,
                    1,
                    lsl,
                ));
            }
            Err(err) => {
                self.last_notice = Some(format!("raw audio start failed: {err}"));
            }
        }
    }

    fn stop_raw_audio(&mut self) {
        if let Some(info) = self.raw_audio.stop(|| lsl_ffi::local_clock().unwrap_or(0.0)) {
            let path = info
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let frames = info
                .get("frames_written")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let lsl = info.get("stop_lsl_clock").and_then(|v| v.as_f64());
            self.emit_text(format_audio_file_stopped(&path, frames, 16_000, lsl));
        }
    }

    pub fn maybe_auto_start(&mut self) {
        if self.auto_start_attempted {
            return;
        }
        self.refresh_streams();
        if self.discovered().is_empty() {
            return;
        }
        self.auto_start_attempted = true;
        if self.settings.auto_start_on_startup {
            self.start_recording(true);
        }
    }

    pub fn shutdown(&mut self) {
        if self.recording {
            self.stop_recording();
        }
        self.csv.stop();
    }
}

pub fn load_eventboard() -> EventBoardConfig {
    EventBoardConfig::load_or_default(Some(&pholog_settings::eventboard_config_path()))
}

