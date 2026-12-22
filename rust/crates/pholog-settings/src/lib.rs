//! CWD-relative JSON settings and PhoLog path/stream defaults.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const OWN_STREAM_NAMES: [&str; 3] = ["TextLogger", "EventBoard", "WhisperLiveLogger"];
pub const DEFAULT_EXCLUDED_STREAM_NAMES: [&str; 1] = ["IOGraph_Mouse"];
pub const PREFERRED_MIC_DEVICE_SUBSTRING: &str = "HD Pro Webcam C920";
pub const DEFAULT_AUTO_SPLIT_MINUTES: i32 = 90;
pub const MAX_AUTO_SPLIT_MINUTES: i32 = 1440;

pub const RECORDING_SETTINGS_FILE: &str = "recording_settings.json";
pub const LIVE_AUDIO_SETTINGS_FILE: &str = "live_audio_settings.json";
pub const TRANSCRIPTION_SETTINGS_FILE: &str = "transcription_settings.json";
pub const LIVE_LOG_CSV_SETTINGS_FILE: &str = "live_log_csv_settings.json";
pub const EVENTBOARD_CONFIG_FILE: &str = "eventboard_config.json";

const DEFAULT_XDF_FOLDER_RAW: &str =
    r"E:\Dropbox (Personal)\Databases\UnparsedData\PhoLogToLabStreamingLayer_logs";

#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecordingSettings {
    #[serde(default = "default_true")]
    pub auto_start_on_startup: bool,
    #[serde(default = "default_true")]
    pub auto_add_new_streams: bool,
    #[serde(default = "default_auto_split")]
    pub auto_split_minutes: i32,
    #[serde(default = "default_true")]
    pub record_raw_audio: bool,
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            auto_start_on_startup: true,
            auto_add_new_streams: true,
            auto_split_minutes: DEFAULT_AUTO_SPLIT_MINUTES,
            record_raw_audio: true,
        }
    }
}

impl RecordingSettings {
    pub fn clamped(mut self) -> Self {
        self.auto_split_minutes = clamp_auto_split_minutes(self.auto_split_minutes);
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct LiveAudioSettings {
    #[serde(default)]
    pub mic_device_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TranscriptionSettings {
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_device")]
    pub device: String,
    #[serde(default = "default_true")]
    pub vad_filter: bool,
    #[serde(default = "default_chunk")]
    pub chunk_length_s: f64,
    #[serde(default = "default_step")]
    pub step_s: f64,
    #[serde(default)]
    pub write_audio_wav: bool,
    #[serde(default = "default_transcript_mode")]
    pub cohere_transcript_mode: String,
}

impl Default for TranscriptionSettings {
    fn default() -> Self {
        Self {
            model: default_model(),
            language: default_language(),
            device: default_device(),
            vad_filter: true,
            chunk_length_s: 15.0,
            step_s: 2.0,
            write_audio_wav: false,
            cohere_transcript_mode: default_transcript_mode(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LiveLogCsvSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub output_dir: Option<String>,
}

impl Default for LiveLogCsvSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            output_dir: None,
        }
    }
}

fn default_true() -> bool {
    true
}
fn default_auto_split() -> i32 {
    DEFAULT_AUTO_SPLIT_MINUTES
}
fn default_model() -> String {
    "cohere-transcribe-2-nano".to_string()
}
fn default_language() -> String {
    "en".to_string()
}
fn default_device() -> String {
    "cuda".to_string()
}
fn default_chunk() -> f64 {
    15.0
}
fn default_step() -> f64 {
    2.0
}
fn default_transcript_mode() -> String {
    "verbatim".to_string()
}

pub fn clamp_auto_split_minutes(value: i32) -> i32 {
    value.clamp(0, MAX_AUTO_SPLIT_MINUTES)
}

pub fn stream_included_in_default_selection(stream_name: &str) -> bool {
    if OWN_STREAM_NAMES.contains(&stream_name) {
        return true;
    }
    !DEFAULT_EXCLUDED_STREAM_NAMES.contains(&stream_name)
}

pub fn preferred_audio_device_label(device_list: &[String], substring: &str, fallback: &str) -> String {
    device_list
        .iter()
        .find(|label| label.contains(substring))
        .cloned()
        .unwrap_or_else(|| fallback.to_string())
}

pub fn audio_device_name_from_label(label: &str) -> String {
    if label == "Default" {
        return label.to_string();
    }
    label
        .split_once(": ")
        .map(|(_, name)| name.to_string())
        .unwrap_or_else(|| label.to_string())
}

pub fn default_xdf_folder() -> PathBuf {
    PathBuf::from(DEFAULT_XDF_FOLDER_RAW)
}

pub fn resolve_xdf_folder(explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_path_buf();
    }
    let default = default_xdf_folder();
    if default.is_dir() {
        default
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("xdf_logs")
    }
}

pub fn default_live_log_csv_dir(xdf_folder: &Path) -> PathBuf {
    xdf_folder.join("CSV")
}

pub fn default_raw_audio_dir(xdf_folder: &Path) -> PathBuf {
    xdf_folder.join("raw_audio")
}

pub fn default_live_transcripts_dir(xdf_folder: &Path) -> PathBuf {
    xdf_folder.join("live_transcripts")
}

pub fn wav_path_for_xdf_filename(xdf_filename: &Path) -> PathBuf {
    let stem = xdf_filename
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("session");
    let ts = stem.strip_suffix("_log").unwrap_or(stem);
    let parent = xdf_filename.parent().unwrap_or_else(|| Path::new("."));
    default_raw_audio_dir(parent).join(format!("{ts}_audio.wav"))
}

pub fn settings_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.clone());
        if cwd.file_name().and_then(|n| n.to_str()) == Some("rust") {
            if let Some(parent) = cwd.parent() {
                dirs.push(parent.to_path_buf());
            }
        }
    }
    dirs
}

pub fn find_settings_file(name: &str) -> PathBuf {
    for dir in settings_search_dirs() {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    settings_search_dirs()
        .into_iter()
        .next()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(name)
}

pub fn settings_write_path(name: &str) -> PathBuf {
    find_settings_file(name)
}

fn load_json_or_default<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    if !path.is_file() {
        return T::default();
    }
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => T::default(),
    }
}

fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<(), SettingsError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let raw = serde_json::to_string_pretty(value)?;
    fs::write(path, raw)?;
    Ok(())
}

pub fn load_recording_settings() -> RecordingSettings {
    load_json_or_default::<RecordingSettings>(&find_settings_file(RECORDING_SETTINGS_FILE)).clamped()
}

pub fn save_recording_settings(settings: &RecordingSettings) -> Result<(), SettingsError> {
    save_json(&settings_write_path(RECORDING_SETTINGS_FILE), &settings.clone().clamped())
}

pub fn load_live_audio_settings() -> LiveAudioSettings {
    load_json_or_default(&find_settings_file(LIVE_AUDIO_SETTINGS_FILE))
}

pub fn save_live_audio_settings(settings: &LiveAudioSettings) -> Result<(), SettingsError> {
    save_json(&settings_write_path(LIVE_AUDIO_SETTINGS_FILE), settings)
}

pub fn load_transcription_settings() -> TranscriptionSettings {
    let path = find_settings_file(TRANSCRIPTION_SETTINGS_FILE);
    if !path.is_file() {
        return TranscriptionSettings::default();
    }
    match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => TranscriptionSettings::default(),
    }
}

pub fn save_transcription_settings(settings: &TranscriptionSettings) -> Result<(), SettingsError> {
    save_json(&settings_write_path(TRANSCRIPTION_SETTINGS_FILE), settings)
}

pub fn load_live_log_csv_settings(xdf_folder: &Path) -> LiveLogCsvSettings {
    let mut settings: LiveLogCsvSettings =
        load_json_or_default(&find_settings_file(LIVE_LOG_CSV_SETTINGS_FILE));
    if settings.output_dir.as_deref().unwrap_or("").is_empty() {
        settings.output_dir = Some(default_live_log_csv_dir(xdf_folder).display().to_string());
    }
    settings
}

pub fn save_live_log_csv_settings(settings: &LiveLogCsvSettings) -> Result<(), SettingsError> {
    save_json(&settings_write_path(LIVE_LOG_CSV_SETTINGS_FILE), settings)
}

pub fn eventboard_config_path() -> PathBuf {
    find_settings_file(EVENTBOARD_CONFIG_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn default_selection_keeps_own_streams_and_skips_mouse() {
        assert!(stream_included_in_default_selection("TextLogger"));
        assert!(stream_included_in_default_selection("EventBoard"));
        assert!(stream_included_in_default_selection("WhisperLiveLogger"));
        assert!(stream_included_in_default_selection("Epoc X"));
        assert!(!stream_included_in_default_selection("IOGraph_Mouse"));
    }

    #[test]
    fn wav_path_maps_log_stem() {
        let xdf = PathBuf::from(r"E:\logs\20261222_043400_log.xdf");
        let wav = wav_path_for_xdf_filename(&xdf);
        assert!(wav.ends_with(r"raw_audio\20261222_043400_audio.wav") || wav.ends_with("raw_audio/20261222_043400_audio.wav"));
    }

    #[test]
    fn recording_settings_fill_legacy_missing_raw_audio() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(RECORDING_SETTINGS_FILE);
        fs::write(
            &path,
            r#"{"auto_start_on_startup": true, "auto_add_new_streams": true, "auto_split_minutes": 90}"#,
        )
        .unwrap();
        let loaded: RecordingSettings = load_json_or_default(&path);
        assert!(loaded.record_raw_audio);
        assert_eq!(clamp_auto_split_minutes(2000), MAX_AUTO_SPLIT_MINUTES);
        assert_eq!(clamp_auto_split_minutes(-3), 0);
    }

    #[test]
    fn preferred_mic_picks_c920() {
        let devices = vec![
            "Default".to_string(),
            "1: Microphone Array".to_string(),
            "2: HD Pro Webcam C920".to_string(),
        ];
        assert_eq!(
            preferred_audio_device_label(&devices, PREFERRED_MIC_DEVICE_SUBSTRING, "Default"),
            "2: HD Pro Webcam C920"
        );
        assert_eq!(
            audio_device_name_from_label("2: HD Pro Webcam C920"),
            "HD Pro Webcam C920"
        );
    }
}
