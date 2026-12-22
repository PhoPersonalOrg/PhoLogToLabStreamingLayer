//! Silero VAD footer monitor with the same hysteresis as the Python logger.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Receiver};
use ort::session::Session;
use ort::value::Tensor;

use crate::hub::{AudioCallback, MicCaptureHub};
use crate::meter::block_dbfs;

pub const SAMPLE_RATE: u32 = 16_000;
pub const VAD_FRAME_SAMPLES: usize = 512;
pub const SPEECH_THRESHOLD: f32 = 0.5;
pub const SILENCE_THRESHOLD: f32 = 0.35;
pub const HANGOVER_S: f32 = 0.4;
pub const IDLE_TIMEOUT_S: f32 = 0.75;

const SILERO_URL: &str =
    "https://github.com/snakers4/silero-vad/raw/master/src/silero_vad/data/silero_vad.onnx";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VadState {
    Loading,
    Idle,
    Silence,
    Speech,
    Unavailable,
}

impl VadState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Loading => "VAD: loading...",
            Self::Idle => "VAD: idle (mic off)",
            Self::Silence => "VAD: silence",
            Self::Speech => "VAD: voice",
            Self::Unavailable => "VAD: unavailable",
        }
    }

    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Loading => [255, 165, 0],
            Self::Speech => [0, 160, 0],
            Self::Unavailable => [200, 0, 0],
            Self::Idle | Self::Silence => [128, 128, 128],
        }
    }
}

pub trait VadModel: Send {
    fn prob(&mut self, frame: &[f32]) -> Result<f32, String>;
}

pub struct SileroVad {
    session: Session,
    state: Vec<f32>,
}

impl SileroVad {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let env = ort::init().build().map_err(|e| e.to_string())?;
        let session = Session::builder(&env)
            .map_err(|e| e.to_string())?
            .commit_from_file(path.as_ref())
            .map_err(|e| e.to_string())?;
        Ok(Self {
            session,
            state: vec![0.0; 2 * 128],
        })
    }
}

impl VadModel for SileroVad {
    fn prob(&mut self, frame: &[f32]) -> Result<f32, String> {
        let mut samples = vec![0.0f32; VAD_FRAME_SAMPLES];
        let n = frame.len().min(VAD_FRAME_SAMPLES);
        samples[..n].copy_from_slice(&frame[..n]);
        let outputs = self
            .session
            .run(ort::inputs![
                "input" => Tensor::from_array(([1usize, VAD_FRAME_SAMPLES], samples)).map_err(|e| e.to_string())?,
                "state" => Tensor::from_array(([2usize, 1, 128], self.state.clone())).map_err(|e| e.to_string())?,
                "sr" => Tensor::from_array(([1usize], vec![SAMPLE_RATE as i64])).map_err(|e| e.to_string())?,
            ])
            .map_err(|e| e.to_string())?;
        let (_shape, prob) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        if outputs.len() > 1 {
            if let Ok((_s, state)) = outputs[1].try_extract_tensor::<f32>() {
                if state.len() == self.state.len() {
                    self.state = state.to_vec();
                }
            }
        }
        Ok(prob.first().copied().unwrap_or(0.0))
    }
}

pub fn default_vad_model_path() -> PathBuf {
    if let Ok(p) = std::env::var("PHOLOG_SILERO_VAD_ONNX") {
        return PathBuf::from(p);
    }
    let candidates = [
        PathBuf::from("models/silero_vad.onnx"),
        PathBuf::from("rust/models/silero_vad.onnx"),
        PathBuf::from("../models/silero_vad.onnx"),
    ];
    for c in candidates {
        if c.is_file() {
            return c;
        }
    }
    PathBuf::from("rust/models/silero_vad.onnx")
}

pub fn ensure_silero_model(path: &Path) -> Result<PathBuf, String> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let resp = ureq::get(SILERO_URL)
        .call()
        .map_err(|e| format!("failed downloading Silero VAD: {e}"))?;
    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    std::io::copy(&mut reader, &mut file).map_err(|e| e.to_string())?;
    Ok(path.to_path_buf())
}

pub struct VadHysteresis {
    pub state: VadState,
    last_speech: Option<Instant>,
    last_audio: Instant,
    speech_threshold: f32,
    silence_threshold: f32,
    hangover: Duration,
    idle_timeout: Duration,
}

impl VadHysteresis {
    pub fn new() -> Self {
        Self {
            state: VadState::Loading,
            last_speech: None,
            last_audio: Instant::now(),
            speech_threshold: SPEECH_THRESHOLD,
            silence_threshold: SILENCE_THRESHOLD,
            hangover: Duration::from_secs_f32(HANGOVER_S),
            idle_timeout: Duration::from_secs_f32(IDLE_TIMEOUT_S),
        }
    }

    pub fn on_audio(&mut self) {
        self.last_audio = Instant::now();
        if self.state == VadState::Idle {
            self.state = VadState::Silence;
        }
    }

    pub fn on_prob(&mut self, prob: f32) -> VadState {
        self.on_audio();
        if prob >= self.speech_threshold {
            self.last_speech = Some(Instant::now());
            self.state = VadState::Speech;
            return self.state;
        }
        if self.state == VadState::Speech && prob < self.silence_threshold {
            let expired = self
                .last_speech
                .map(|t| t.elapsed() >= self.hangover)
                .unwrap_or(true);
            if expired {
                self.state = VadState::Silence;
            }
        }
        self.state
    }

    pub fn check_idle(&mut self) -> VadState {
        if matches!(self.state, VadState::Speech | VadState::Silence)
            && self.last_audio.elapsed() > self.idle_timeout
        {
            self.state = VadState::Idle;
        }
        self.state
    }
}

pub struct VadSnapshot {
    pub state: VadState,
    pub level_db: f32,
}

pub struct VadStatusMonitor {
    hub: MicCaptureHub,
    listener_id: Option<u64>,
    worker: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    snapshot: Arc<Mutex<VadSnapshot>>,
    device_name: Option<String>,
}

impl VadStatusMonitor {
    pub fn new(hub: MicCaptureHub) -> Self {
        Self {
            hub,
            listener_id: None,
            worker: None,
            stop: Arc::new(AtomicBool::new(false)),
            snapshot: Arc::new(Mutex::new(VadSnapshot {
                state: VadState::Loading,
                level_db: crate::meter::METER_DB_FLOOR,
            })),
            device_name: None,
        }
    }

    pub fn snapshot(&self) -> VadSnapshot {
        let snap = self.snapshot.lock().unwrap();
        VadSnapshot {
            state: snap.state,
            level_db: snap.level_db,
        }
    }

    pub fn start(&mut self, device_name: Option<String>) {
        if self.worker.is_some() {
            return;
        }
        self.device_name = device_name;
        self.stop.store(false, Ordering::Relaxed);
        let (tx, rx) = bounded::<Vec<f32>>(100);
        let callback: AudioCallback = Arc::new(move |data: &[f32]| {
            let _ = tx.try_send(data.to_vec());
        });
        match self.hub.subscribe(
            callback,
            SAMPLE_RATE,
            1,
            self.device_name.as_deref(),
        ) {
            Ok(id) => self.listener_id = Some(id),
            Err(err) => {
                eprintln!("Warning: VAD monitor could not subscribe to mic hub: {err}");
                self.snapshot.lock().unwrap().state = VadState::Unavailable;
                return;
            }
        }
        let stop = self.stop.clone();
        let snapshot = self.snapshot.clone();
        self.worker = Some(thread::spawn(move || vad_loop(rx, stop, snapshot)));
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(id) = self.listener_id.take() {
            self.hub.unsubscribe(id);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    pub fn set_device(&mut self, device_name: Option<String>) {
        if self.device_name == device_name {
            return;
        }
        let running = self.worker.is_some();
        self.stop();
        if running {
            self.start(device_name);
        } else {
            self.device_name = device_name;
        }
    }
}

fn vad_loop(rx: Receiver<Vec<f32>>, stop: Arc<AtomicBool>, snapshot: Arc<Mutex<VadSnapshot>>) {
    let model_path = default_vad_model_path();
    let mut model: Option<SileroVad> = match ensure_silero_model(&model_path).and_then(|p| SileroVad::load(p))
    {
        Ok(m) => Some(m),
        Err(err) => {
            eprintln!("Warning: VAD model unavailable: {err}");
            snapshot.lock().unwrap().state = VadState::Unavailable;
            None
        }
    };
    if model.is_some() {
        snapshot.lock().unwrap().state = VadState::Idle;
    }
    let mut hyst = VadHysteresis::new();
    hyst.state = snapshot.lock().unwrap().state;
    let mut buffer: Vec<f32> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(block) => {
                let db = block_dbfs(&block);
                snapshot.lock().unwrap().level_db = db;
                buffer.extend_from_slice(&block);
                while buffer.len() >= VAD_FRAME_SAMPLES {
                    let frame: Vec<f32> = buffer.drain(..VAD_FRAME_SAMPLES).collect();
                    if let Some(model) = model.as_mut() {
                        match model.prob(&frame) {
                            Ok(prob) => {
                                let state = hyst.on_prob(prob);
                                snapshot.lock().unwrap().state = state;
                            }
                            Err(err) => eprintln!("Warning: VAD inference failed: {err}"),
                        }
                    }
                }
            }
            Err(_) => {
                let state = hyst.check_idle();
                snapshot.lock().unwrap().state = state;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::sleep;

    #[test]
    fn hysteresis_holds_speech_through_hangover() {
        let mut hyst = VadHysteresis::new();
        hyst.state = VadState::Silence;
        assert_eq!(hyst.on_prob(0.9), VadState::Speech);
        assert_eq!(hyst.on_prob(0.1), VadState::Speech);
        sleep(Duration::from_millis(450));
        assert_eq!(hyst.on_prob(0.1), VadState::Silence);
    }

    #[test]
    fn silero_model_scores_a_silent_frame_when_present() {
        let path = default_vad_model_path();
        if !path.is_file() {
            return;
        }
        let mut model = SileroVad::load(&path).expect("load silero");
        let prob = model.prob(&[0.0; VAD_FRAME_SAMPLES]).expect("infer");
        assert!(prob >= 0.0 && prob <= 1.0, "prob={prob}");
        assert!(prob < 0.5, "silence should score below the speech threshold, got {prob}");
    }
}
