//! Native Cohere transcription, domain corrections, live JSONL, and WhisperLiveLogger.

pub mod domain;
pub mod engine;
pub mod live;

pub use domain::{
    apply_domain_corrections, apply_domain_corrections_to_emission, get_hotwords, get_initial_prompt,
    LiveEmission, LiveWord,
};
pub use engine::{
    resolve_cohere_model, transcribe_pcm, transcribe_wav, CohereEngine, CohereModelChoice,
    TranscriptStyleChoice,
};
pub use live::{LiveTranscriber, LiveTranscriberConfig};
