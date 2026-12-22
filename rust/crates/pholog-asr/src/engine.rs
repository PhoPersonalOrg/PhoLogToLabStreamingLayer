//! Cohere Transcribe 2 via transcribe-cpp GGUF models.

use std::path::{Path, PathBuf};

use hound::WavReader;
use thiserror::Error;
use transcribe_cpp::{Model, RunOptions, TimestampKind, TranscriptStyle};

use crate::domain::{apply_domain_corrections, LiveWord};

const NANO_GGUF_URL: &str = "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/main/cohere-transcribe-2.0-nano-Q8_0.gguf";
const FULL_GGUF_URL: &str = "https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf/resolve/main/cohere-transcribe-2.0-Q8_0.gguf";

#[derive(Debug, Error)]
pub enum AsrError {
    #[error("{0}")]
    Message(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CohereModelChoice {
    Nano,
    Full,
}

impl CohereModelChoice {
    pub fn from_name(name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        if lower.contains("nano") {
            Self::Nano
        } else if lower.contains("cohere-transcribe-2") || lower.contains("cohere-transcribe-2.0") {
            Self::Full
        } else {
            Self::Nano
        }
    }

    pub fn file_name(self) -> &'static str {
        match self {
            Self::Nano => "cohere-transcribe-2.0-nano-Q8_0.gguf",
            Self::Full => "cohere-transcribe-2.0-Q8_0.gguf",
        }
    }

    fn url(self) -> &'static str {
        match self {
            Self::Nano => NANO_GGUF_URL,
            Self::Full => FULL_GGUF_URL,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptStyleChoice {
    Verbatim,
    Clean,
}

impl TranscriptStyleChoice {
    pub fn from_name(name: &str) -> Self {
        if name.eq_ignore_ascii_case("clean") {
            Self::Clean
        } else {
            Self::Verbatim
        }
    }
}

pub struct CohereEngine {
    session: transcribe_cpp::Session,
    language: Option<String>,
    style: TranscriptStyleChoice,
}

#[derive(Debug, Clone)]
pub struct AsrResult {
    pub text: String,
    pub words: Vec<LiveWord>,
}

pub fn models_dir() -> PathBuf {
    if let Ok(p) = std::env::var("PHOLOG_ASR_MODEL_DIR") {
        return PathBuf::from(p);
    }
    for candidate in [
        PathBuf::from("models"),
        PathBuf::from("rust/models"),
        PathBuf::from("../models"),
    ] {
        if candidate.is_dir() {
            return candidate;
        }
    }
    PathBuf::from("rust/models")
}

pub fn resolve_cohere_model(choice: CohereModelChoice) -> Result<PathBuf, AsrError> {
    if let Ok(p) = std::env::var("PHOLOG_COHERE_GGUF") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Ok(path);
        }
    }
    let path = models_dir().join(choice.file_name());
    if path.is_file() {
        return Ok(path);
    }
    download_model(choice, &path)?;
    Ok(path)
}

fn download_model(choice: CohereModelChoice, dest: &Path) -> Result<(), AsrError> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    eprintln!("Downloading {} ...", choice.file_name());
    let resp = ureq::get(choice.url())
        .call()
        .map_err(|e| AsrError::Message(format!("model download failed: {e}")))?;
    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(dest)?;
    std::io::copy(&mut reader, &mut file)?;
    Ok(())
}

impl CohereEngine {
    pub fn load(
        choice: CohereModelChoice,
        language: Option<String>,
        style: TranscriptStyleChoice,
    ) -> Result<Self, AsrError> {
        let path = resolve_cohere_model(choice)?;
        let model = Model::load(&path).map_err(|e| AsrError::Message(e.to_string()))?;
        let session = model
            .session()
            .map_err(|e| AsrError::Message(e.to_string()))?;
        Ok(Self {
            session,
            language,
            style,
        })
    }

    pub fn transcribe_pcm(&mut self, pcm: &[f32]) -> Result<AsrResult, AsrError> {
        transcribe_pcm(&mut self.session, pcm, self.language.as_deref(), self.style)
    }
}

pub fn transcribe_pcm(
    session: &mut transcribe_cpp::Session,
    pcm: &[f32],
    language: Option<&str>,
    style: TranscriptStyleChoice,
) -> Result<AsrResult, AsrError> {
    let result = session
        .run(
            pcm,
            &RunOptions {
                timestamps: TimestampKind::Word,
                transcript_style: match style {
                    TranscriptStyleChoice::Verbatim => TranscriptStyle::Verbatim,
                    TranscriptStyleChoice::Clean => TranscriptStyle::Clean,
                },
                language: language.map(|s| s.to_string()),
                ..Default::default()
            },
        )
        .map_err(|e| AsrError::Message(e.to_string()))?;
    let words = result
        .words
        .iter()
        .map(|w| LiveWord {
            text: apply_domain_corrections(w.text.trim()),
            start: w.t0_ms as f64 / 1000.0,
            end: w.t1_ms as f64 / 1000.0,
            probability: None,
        })
        .filter(|w| !w.text.is_empty())
        .collect::<Vec<_>>();
    let text = if words.is_empty() {
        apply_domain_corrections(result.text.trim())
    } else {
        words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };
    Ok(AsrResult { text, words })
}

pub fn transcribe_wav(
    engine: &mut CohereEngine,
    wav_path: &Path,
    vad_filter: bool,
) -> Result<AsrResult, AsrError> {
    let pcm = load_wav_mono_16k(wav_path)?;
    let pcm = if vad_filter {
        gate_with_silero(&pcm).unwrap_or_else(|_| gate_with_energy(&pcm))
    } else {
        pcm
    };
    engine.transcribe_pcm(&pcm)
}

fn gate_with_silero(pcm: &[f32]) -> Result<Vec<f32>, String> {
    use pholog_audio::vad::{ensure_silero_model, default_vad_model_path, SileroVad, VadModel, VAD_FRAME_SAMPLES};
    let path = ensure_silero_model(&default_vad_model_path())?;
    let mut model = SileroVad::load(path)?;
    let mut keep = vec![false; pcm.len()];
    let mut i = 0;
    while i + VAD_FRAME_SAMPLES <= pcm.len() {
        let prob = model.prob(&pcm[i..i + VAD_FRAME_SAMPLES])?;
        if prob >= 0.5 {
            let start = i.saturating_sub(VAD_FRAME_SAMPLES * 4);
            let end = (i + VAD_FRAME_SAMPLES * 5).min(pcm.len());
            for flag in &mut keep[start..end] {
                *flag = true;
            }
        }
        i += VAD_FRAME_SAMPLES;
    }
    let gated: Vec<f32> = pcm
        .iter()
        .zip(keep.iter())
        .filter_map(|(s, k)| if *k { Some(*s) } else { None })
        .collect();
    if gated.is_empty() {
        Ok(pcm.to_vec())
    } else {
        Ok(gated)
    }
}

pub fn load_wav_mono_16k(path: &Path) -> Result<Vec<f32>, AsrError> {
    let mut reader = WavReader::open(path).map_err(|e| AsrError::Message(e.to_string()))?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;
    let samples: Result<Vec<f32>, _> = match spec.sample_format {
        hound::SampleFormat::Int => reader
            .samples::<i16>()
            .map(|s| s.map(|v| v as f32 / 32768.0))
            .collect(),
        hound::SampleFormat::Float => reader.samples::<f32>().collect(),
    };
    let samples = samples.map_err(|e| AsrError::Message(e.to_string()))?;
    let mut mono = Vec::with_capacity(samples.len() / channels);
    for frame in samples.chunks(channels) {
        mono.push(frame.iter().copied().sum::<f32>() / channels as f32);
    }
    if spec.sample_rate == 16_000 {
        return Ok(mono);
    }
    Ok(resample_linear(&mono, spec.sample_rate, 16_000))
}

fn resample_linear(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if input.is_empty() || from == 0 {
        return Vec::new();
    }
    let out_len = ((input.len() as u64) * to as u64 / from as u64) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src = i as f64 * from as f64 / to as f64;
        let i0 = src.floor() as usize;
        let i1 = (i0 + 1).min(input.len() - 1);
        let frac = (src - i0 as f64) as f32;
        out.push(input[i0] * (1.0 - frac) + input[i1] * frac);
    }
    out
}

fn gate_with_energy(pcm: &[f32]) -> Vec<f32> {
    // Lightweight speech gate used when Silero is unavailable for batch jobs.
    // Live/footer VAD still uses Silero ONNX.
    const FRAME: usize = 512;
    let mut out = Vec::new();
    for chunk in pcm.chunks(FRAME) {
        let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32).sqrt();
        if rms >= 0.01 {
            out.extend_from_slice(chunk);
        }
    }
    if out.is_empty() {
        pcm.to_vec()
    } else {
        out
    }
}
