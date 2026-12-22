//! Sliding-window live Cohere transcription matching the Python 15 s / 2 s loop.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use lsl_ffi::{StreamOutlet, TimeSyncAnchor};
use markers_core::{build_whisper_live_stream_info, DEFAULT_WHISPER_SOURCE_ID};
use pholog_audio::hub::{AudioCallback, MicCaptureHub};

use crate::domain::{apply_domain_corrections_to_emission, LiveEmission, LiveWord};
use crate::engine::{CohereEngine, CohereModelChoice, TranscriptStyleChoice};

#[derive(Debug, Clone)]
pub struct LiveTranscriberConfig {
    pub model: CohereModelChoice,
    pub language: Option<String>,
    pub style: TranscriptStyleChoice,
    pub chunk_length_s: f64,
    pub step_s: f64,
    pub output_dir: PathBuf,
    pub device_name: Option<String>,
}

impl Default for LiveTranscriberConfig {
    fn default() -> Self {
        Self {
            model: CohereModelChoice::Nano,
            language: Some("en".to_string()),
            style: TranscriptStyleChoice::Verbatim,
            chunk_length_s: 15.0,
            step_s: 2.0,
            output_dir: PathBuf::from("live_transcripts"),
            device_name: None,
        }
    }
}

struct Ring {
    samples: VecDeque<f32>,
    capacity: usize,
    written: u64,
}

impl Ring {
    fn new(capacity: usize) -> Self {
        Self {
            samples: VecDeque::with_capacity(capacity),
            capacity,
            written: 0,
        }
    }

    fn push(&mut self, data: &[f32]) {
        for s in data {
            if self.samples.len() == self.capacity {
                self.samples.pop_front();
            }
            self.samples.push_back(*s);
        }
        self.written += data.len() as u64;
    }

    fn last(&self, n: usize) -> Vec<f32> {
        let take = n.min(self.samples.len());
        self.samples.iter().skip(self.samples.len() - take).copied().collect()
    }
}

pub struct LiveTranscriber {
    hub: MicCaptureHub,
    listener_id: Option<u64>,
    worker: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    latest: Arc<Mutex<Vec<LiveEmission>>>,
    status: Arc<Mutex<String>>,
}

impl LiveTranscriber {
    pub fn new(hub: MicCaptureHub) -> Self {
        Self {
            hub,
            listener_id: None,
            worker: None,
            stop: Arc::new(AtomicBool::new(false)),
            latest: Arc::new(Mutex::new(Vec::new())),
            status: Arc::new(Mutex::new("idle".to_string())),
        }
    }

    pub fn status(&self) -> String {
        self.status.lock().unwrap().clone()
    }

    pub fn drain_emissions(&self) -> Vec<LiveEmission> {
        let mut latest = self.latest.lock().unwrap();
        std::mem::take(&mut *latest)
    }

    pub fn start(&mut self, cfg: LiveTranscriberConfig) -> Result<(), String> {
        if self.worker.is_some() {
            return Ok(());
        }
        self.stop.store(false, Ordering::Relaxed);
        *self.status.lock().unwrap() = "loading Cohere model...".to_string();
        let ring = Arc::new(Mutex::new(Ring::new(
            (16_000.0 * cfg.chunk_length_s.max(15.0) * 2.0) as usize,
        )));
        let ring_cb = ring.clone();
        let callback: AudioCallback = Arc::new(move |data: &[f32]| {
            ring_cb.lock().unwrap().push(data);
        });
        let id = self
            .hub
            .subscribe(callback, 16_000, 1, cfg.device_name.as_deref())
            .map_err(|e| e.to_string())?;
        self.listener_id = Some(id);

        let stop = self.stop.clone();
        let latest = self.latest.clone();
        let status = self.status.clone();
        self.worker = Some(thread::spawn(move || {
            if let Err(err) = live_loop(cfg, ring, stop, latest, status.clone()) {
                *status.lock().unwrap() = format!("transcription error: {err}");
            }
        }));
        Ok(())
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(id) = self.listener_id.take() {
            self.hub.unsubscribe(id);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        *self.status.lock().unwrap() = "idle".to_string();
    }
}

fn live_loop(
    cfg: LiveTranscriberConfig,
    ring: Arc<Mutex<Ring>>,
    stop: Arc<AtomicBool>,
    latest: Arc<Mutex<Vec<LiveEmission>>>,
    status: Arc<Mutex<String>>,
) -> Result<(), String> {
    fs::create_dir_all(&cfg.output_dir).map_err(|e| e.to_string())?;
    let session_name = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let jsonl_path = cfg.output_dir.join(format!("live_{session_name}.jsonl"));
    let start_time = Local::now();

    let mut engine = CohereEngine::load(cfg.model, cfg.language.clone(), cfg.style)
        .map_err(|e| e.to_string())?;
    *status.lock().unwrap() = "transcribing".to_string();

    let whisper_outlet = open_whisper_outlet().ok();
    let window = (cfg.chunk_length_s * 16_000.0) as usize;
    let mut last_emitted = 0.0f64;

    while !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_secs_f64(cfg.step_s.max(0.2)));
        let (audio, written) = {
            let ring = ring.lock().unwrap();
            (ring.last(window), ring.written)
        };
        if audio.len() < window / 2 {
            continue;
        }
        let window_start = ((written as f64) - audio.len() as f64).max(0.0) / 16_000.0;
        let result = match engine.transcribe_pcm(&audio) {
            Ok(r) => r,
            Err(err) => {
                *status.lock().unwrap() = format!("inference failed: {err}");
                continue;
            }
        };
        let mut new_words = Vec::new();
        let mut max_end = last_emitted;
        for word in result.words {
            let start = window_start + word.start.max(0.0);
            let end = window_start + word.end.max(0.0);
            if end <= last_emitted + 0.02 {
                continue;
            }
            new_words.push(LiveWord {
                text: word.text,
                start,
                end,
                probability: word.probability,
            });
            if end > max_end {
                max_end = end;
            }
        }
        if new_words.is_empty() {
            continue;
        }
        let emission = apply_domain_corrections_to_emission(LiveEmission {
            text: new_words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            start: new_words[0].start,
            end: new_words.last().unwrap().end,
            absolute_start: relative_to_absolute(start_time, new_words[0].start),
            absolute_end: relative_to_absolute(start_time, new_words.last().unwrap().end),
            words: new_words,
        });
        append_jsonl(&jsonl_path, &emission);
        if let Some(outlet) = &whisper_outlet {
            let _ = outlet.push_sample_str(&[emission.text.as_str()]);
        }
        latest.lock().unwrap().push(emission);
        last_emitted = max_end;
        *status.lock().unwrap() = "transcribing".to_string();
        let _ = Instant::now();
    }
    Ok(())
}

fn relative_to_absolute(start: DateTime<Local>, rel_sec: f64) -> String {
    let micros = (rel_sec.max(0.0) * 1_000_000.0).round() as i64;
    (start + chrono::Duration::microseconds(micros))
        .format("%Y-%m-%dT%H:%M:%S%.6f")
        .to_string()
}

fn append_jsonl(path: &PathBuf, emission: &LiveEmission) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        if let Ok(line) = serde_json::to_string(emission) {
            let _ = writeln!(file, "{line}");
        }
    }
}

fn open_whisper_outlet() -> Result<StreamOutlet, String> {
    if !lsl_ffi::is_available() {
        return Err("liblsl unavailable".to_string());
    }
    let sync = TimeSyncAnchor::capture_stream_and_recording_start().map_err(|e| e.to_string())?;
    let info = build_whisper_live_stream_info(DEFAULT_WHISPER_SOURCE_ID, &sync).map_err(|e| e.to_string())?;
    StreamOutlet::new(&info, 0, 360).map_err(|e| e.to_string())
}
