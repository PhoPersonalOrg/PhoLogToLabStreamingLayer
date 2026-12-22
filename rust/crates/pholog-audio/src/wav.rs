//! Crash-recoverable 16-bit PCM WAV with periodic RIFF header patches and sidecar JSON.

use std::fs::{self, File};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use chrono::Local;
use crossbeam_channel::{bounded, Receiver, Sender};
use serde_json::{json, Map, Value};

use crate::hub::{AudioCallback, MicCaptureHub};

pub const DEFAULT_SAMPLE_RATE: u32 = 16_000;
pub const DEFAULT_CHANNELS: u16 = 1;
pub const PCM_FORMAT: &str = "PCM_16";
const SAMPWIDTH: u16 = 2;
const HEADER_PATCH_INTERVAL: Duration = Duration::from_secs(1);
const SIDECAR_REFRESH_INTERVAL: Duration = Duration::from_secs(5);

pub fn format_audio_file_started(path: &str, sample_rate: u32, channels: u16, lsl_start: Option<f64>) -> String {
    let lsl_part = lsl_start
        .map(|v| format!("|lsl_start={v}"))
        .unwrap_or_default();
    format!("AUDIO_FILE_STARTED: {path}|sr={sample_rate}|ch={channels}|fmt={PCM_FORMAT}{lsl_part}")
}

pub fn format_audio_file_stopped(
    path: &str,
    frames: u64,
    sample_rate: u32,
    lsl_stop: Option<f64>,
) -> String {
    let duration = if sample_rate == 0 {
        0.0
    } else {
        frames as f64 / sample_rate as f64
    };
    let lsl_part = lsl_stop
        .map(|v| format!("|lsl_stop={v}"))
        .unwrap_or_default();
    format!("AUDIO_FILE_STOPPED: {path}|frames={frames}|duration_s={duration:.3}{lsl_part}")
}

fn write_wav_header(file: &mut File, sample_rate: u32, channels: u16, data_size: u32) -> std::io::Result<()> {
    let byte_rate = sample_rate * channels as u32 * SAMPWIDTH as u32;
    let block_align = channels * SAMPWIDTH;
    let riff_size = 36 + data_size;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(b"RIFF")?;
    file.write_all(&riff_size.to_le_bytes())?;
    file.write_all(b"WAVE")?;
    file.write_all(b"fmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&channels.to_le_bytes())?;
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&byte_rate.to_le_bytes())?;
    file.write_all(&block_align.to_le_bytes())?;
    file.write_all(&(SAMPWIDTH * 8).to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&data_size.to_le_bytes())?;
    Ok(())
}

struct WavInner {
    file: Option<File>,
    frames_written: u64,
    last_patch: Instant,
    last_sidecar: Instant,
    complete: bool,
    extra: Map<String, Value>,
}

pub struct RecoverableWavWriter {
    pub path: PathBuf,
    pub sidecar_path: PathBuf,
    sample_rate: u32,
    channels: u16,
    inner: Mutex<WavInner>,
}

impl RecoverableWavWriter {
    pub fn create(path: impl AsRef<Path>, sample_rate: u32, channels: u16) -> std::io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = File::create(&path)?;
        write_wav_header(&mut file, sample_rate, channels, 0)?;
        file.flush()?;
        let writer = Self {
            sidecar_path: path.with_extension("json"),
            path,
            sample_rate,
            channels,
            inner: Mutex::new(WavInner {
                file: Some(file),
                frames_written: 0,
                last_patch: Instant::now(),
                last_sidecar: Instant::now() - SIDECAR_REFRESH_INTERVAL,
                complete: false,
                extra: Map::new(),
            }),
        };
        writer.write_sidecar(false, false);
        Ok(writer)
    }

    pub fn frames_written(&self) -> u64 {
        self.inner.lock().unwrap().frames_written
    }

    pub fn update_meta(&self, key: &str, value: Value) {
        // Bind the complete flag before write_sidecar. A MutexGuard temporary in the
        // call argument would stay alive for the whole statement and deadlock, because
        // std::sync::Mutex is not reentrant.
        let complete = {
            let mut inner = self.inner.lock().unwrap();
            inner.extra.insert(key.to_string(), value);
            inner.complete
        };
        self.write_sidecar(complete, false);
    }

    pub fn write_float32(&self, data: &[f32]) -> std::io::Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let mut pcm = Vec::with_capacity(data.len() * 2);
        for sample in data {
            let clipped = sample.clamp(-1.0, 1.0);
            let v = (clipped * 32767.0) as i16;
            pcm.extend_from_slice(&v.to_le_bytes());
        }
        let mut inner = self.inner.lock().unwrap();
        let Some(file) = inner.file.as_mut() else {
            return Ok(());
        };
        file.seek(SeekFrom::End(0))?;
        file.write_all(&pcm)?;
        inner.frames_written += data.len() as u64;
        let now = Instant::now();
        if now.duration_since(inner.last_patch) >= HEADER_PATCH_INTERVAL {
            self.patch_header_locked(&mut inner)?;
            drop(inner);
            self.write_sidecar(false, true);
        }
        Ok(())
    }

    pub fn patch_header(&self) -> std::io::Result<()> {
        let mut inner = self.inner.lock().unwrap();
        self.patch_header_locked(&mut inner)?;
        let complete = inner.complete;
        drop(inner);
        self.write_sidecar(complete, false);
        Ok(())
    }

    pub fn close(&self, complete: bool) -> Value {
        let mut inner = self.inner.lock().unwrap();
        let _ = self.patch_header_locked(&mut inner);
        if let Some(mut file) = inner.file.take() {
            let _ = file.flush();
            let _ = file.sync_all();
        }
        inner.complete = complete;
        if complete {
            inner.extra.entry("stop_datetime".to_string()).or_insert_with(|| {
                Value::String(Local::now().to_rfc3339())
            });
        }
        drop(inner);
        self.write_sidecar(complete, false);
        self.snapshot()
    }

    fn patch_header_locked(&self, inner: &mut WavInner) -> std::io::Result<()> {
        let Some(file) = inner.file.as_mut() else {
            return Ok(());
        };
        let data_size = (inner.frames_written * self.channels as u64 * SAMPWIDTH as u64) as u32;
        write_wav_header(file, self.sample_rate, self.channels, data_size)?;
        file.seek(SeekFrom::End(0))?;
        file.flush()?;
        inner.last_patch = Instant::now();
        Ok(())
    }

    fn snapshot(&self) -> Value {
        let inner = self.inner.lock().unwrap();
        let mut payload = json!({
            "path": self.path.canonicalize().unwrap_or_else(|_| self.path.clone()).display().to_string(),
            "sample_rate": self.sample_rate,
            "channels": self.channels,
            "fmt": PCM_FORMAT,
            "frames_written": inner.frames_written,
            "bytes_written": inner.frames_written * self.channels as u64 * SAMPWIDTH as u64,
            "complete": inner.complete,
        });
        if let Some(obj) = payload.as_object_mut() {
            for (k, v) in &inner.extra {
                obj.insert(k.clone(), v.clone());
            }
        }
        payload
    }

    fn write_sidecar(&self, complete: bool, allow_throttle: bool) {
        {
            let mut inner = self.inner.lock().unwrap();
            if allow_throttle && inner.last_sidecar.elapsed() < SIDECAR_REFRESH_INTERVAL {
                return;
            }
            inner.last_sidecar = Instant::now();
        }
        let mut payload = self.snapshot();
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("complete".to_string(), Value::Bool(complete));
        }
        let tmp = self.sidecar_path.with_extension("json.tmp");
        if fs::write(&tmp, serde_json::to_string_pretty(&payload).unwrap_or_default()).is_ok() {
            let _ = fs::rename(&tmp, &self.sidecar_path);
        }
    }
}

pub struct RawAudioRecorder {
    hub: MicCaptureHub,
    writer: Option<Arc<RecoverableWavWriter>>,
    listener_id: Option<u64>,
    worker: Option<JoinHandle<()>>,
    stop_tx: Option<Sender<()>>,
    path: Option<PathBuf>,
    start_lsl: Option<f64>,
}

impl RawAudioRecorder {
    pub fn new(hub: MicCaptureHub) -> Self {
        Self {
            hub,
            writer: None,
            listener_id: None,
            worker: None,
            stop_tx: None,
            path: None,
            start_lsl: None,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.writer.is_some()
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn start(
        &mut self,
        path: impl AsRef<Path>,
        device_name: Option<&str>,
        clock_fn: impl Fn() -> f64 + Send + 'static,
        on_started: impl Fn(Value) + Send + 'static,
    ) -> Result<PathBuf, String> {
        if self.is_recording() {
            return Ok(self.path.clone().unwrap());
        }
        let path = path.as_ref().to_path_buf();
        let writer = RecoverableWavWriter::create(&path, DEFAULT_SAMPLE_RATE, DEFAULT_CHANNELS)
            .map_err(|e| e.to_string())?;
        writer.update_meta("start_datetime", Value::String(Local::now().to_rfc3339()));
        let writer = Arc::new(writer);
        let (tx, rx) = bounded::<Vec<f32>>(100);
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let writer_thread = writer.clone();
        let started_flag = Arc::new(Mutex::new(false));
        let started_flag_cb = started_flag.clone();
        let worker = thread::spawn(move || {
            writer_loop(writer_thread, rx, stop_rx, clock_fn, on_started, started_flag_cb);
        });

        let callback: AudioCallback = Arc::new(move |data: &[f32]| {
            let _ = tx.try_send(data.to_vec());
        });
        let id = self
            .hub
            .subscribe(callback, DEFAULT_SAMPLE_RATE, DEFAULT_CHANNELS, device_name)
            .map_err(|e| e.to_string())?;

        self.writer = Some(writer);
        self.listener_id = Some(id);
        self.worker = Some(worker);
        self.stop_tx = Some(stop_tx);
        self.path = Some(path.clone());
        Ok(path)
    }

    pub fn stop(&mut self, clock_fn: impl Fn() -> f64) -> Option<Value> {
        if let Some(id) = self.listener_id.take() {
            self.hub.unsubscribe(id);
        }
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let stop_lsl = clock_fn();
        let writer = self.writer.take()?;
        writer.update_meta("stop_lsl_clock", json!(stop_lsl));
        writer.update_meta("stop_datetime", Value::String(Local::now().to_rfc3339()));
        let mut info = writer.close(true);
        if let Some(obj) = info.as_object_mut() {
            obj.insert("stop_lsl_clock".to_string(), json!(stop_lsl));
            if let Some(start) = self.start_lsl {
                obj.insert("start_lsl_clock".to_string(), json!(start));
            }
        }
        self.path = None;
        Some(info)
    }
}

fn writer_loop(
    writer: Arc<RecoverableWavWriter>,
    rx: Receiver<Vec<f32>>,
    stop_rx: Receiver<()>,
    clock_fn: impl Fn() -> f64,
    on_started: impl Fn(Value),
    started_flag: Arc<Mutex<bool>>,
) {
    loop {
        crossbeam_channel::select! {
            recv(stop_rx) -> _ => break,
            recv(rx) -> msg => {
                match msg {
                    Ok(block) => {
                        let mut started = started_flag.lock().unwrap();
                        if !*started {
                            let lsl = clock_fn();
                            writer.update_meta("start_lsl_clock", json!(lsl));
                            *started = true;
                            drop(started);
                            on_started(json!({
                                "path": writer.path.display().to_string(),
                                "sample_rate": DEFAULT_SAMPLE_RATE,
                                "channels": DEFAULT_CHANNELS,
                                "fmt": PCM_FORMAT,
                                "start_lsl_clock": lsl,
                            }));
                        }
                        let _ = writer.write_float32(&block);
                    }
                    Err(_) => break,
                }
            }
        }
    }
    while let Ok(block) = rx.try_recv() {
        let _ = writer.write_float32(&block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn recoverable_wav_stays_playable_after_header_patch() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("clip.wav");
        let writer = RecoverableWavWriter::create(&path, 16_000, 1).unwrap();
        let samples: Vec<f32> = (0..1600).map(|i| ((i as f32) / 1600.0) * 0.2).collect();
        writer.write_float32(&samples).unwrap();
        writer.patch_header().unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        let data_size = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
        assert_eq!(data_size, 1600 * 2);
        let sidecar: Value = serde_json::from_str(&fs::read_to_string(path.with_extension("json")).unwrap()).unwrap();
        assert_eq!(sidecar["complete"], false);
        writer.close(true);
        let sidecar: Value = serde_json::from_str(&fs::read_to_string(path.with_extension("json")).unwrap()).unwrap();
        assert_eq!(sidecar["complete"], true);
    }

    #[test]
    fn update_meta_does_not_deadlock_on_sidecar_refresh() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("meta.wav");
        let writer = RecoverableWavWriter::create(&path, 16_000, 1).unwrap();
        writer.update_meta("start_datetime", Value::String("2026-12-22T04:50:40".into()));
        let sidecar: Value =
            serde_json::from_str(&fs::read_to_string(path.with_extension("json")).unwrap()).unwrap();
        assert_eq!(sidecar["start_datetime"], "2026-12-22T04:50:40");
        writer.close(true);
    }
}
