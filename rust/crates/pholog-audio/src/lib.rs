//! Shared microphone capture, crash-safe WAV, Silero VAD, meter, and live CSV.

pub mod csv_writer;
pub mod hub;
pub mod meter;
pub mod vad;
pub mod wav;

pub use csv_writer::LiveLogCsvWriter;
pub use hub::{list_input_devices, AudioCallback, MicCaptureHub};
pub use meter::{block_dbfs, MeterState, METER_DB_FLOOR, METER_DB_RED, METER_DB_YELLOW};
pub use vad::{
    VadState, VadStatusMonitor, HANGOVER_S, IDLE_TIMEOUT_S, SILENCE_THRESHOLD, SPEECH_THRESHOLD,
    VAD_FRAME_SAMPLES,
};
pub use wav::{
    format_audio_file_started, format_audio_file_stopped, RawAudioRecorder, RecoverableWavWriter,
    DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE, PCM_FORMAT,
};

pub const SAMPLE_RATE: u32 = 16_000;
pub const CHANNELS: u16 = 1;
