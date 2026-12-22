use std::path::PathBuf;

use clap::Parser;
use pholog_asr::{
    transcribe_wav, CohereEngine, CohereModelChoice, TranscriptStyleChoice,
};

#[derive(Parser, Debug)]
#[command(about = "Batch-transcribe PhoLog raw audio WAVs with Cohere Transcribe 2")]
struct Args {
    /// WAV file or directory of *_audio.wav files
    path: PathBuf,
    #[arg(long, default_value = "cohere-transcribe-2-nano")]
    model: String,
    #[arg(long, alias = "cohere_transcript_mode", default_value = "verbatim")]
    cohere_transcript_mode: String,
    #[arg(long, default_value = "en")]
    language: String,
    #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
    vad: bool,
}

fn main() -> anyhow_main::Result<()> {
    let args = Args::parse();
    let choice = CohereModelChoice::from_name(&args.model);
    let style = TranscriptStyleChoice::from_name(&args.cohere_transcript_mode);
    let mut engine = CohereEngine::load(choice, Some(args.language), style)
        .map_err(|e| anyhow_main::Error(e.to_string()))?;

    let files = collect_wavs(&args.path)?;
    for wav in files {
        let result = transcribe_wav(&mut engine, &wav, args.vad)
            .map_err(|e| anyhow_main::Error(e.to_string()))?;
        println!("{}: {}", wav.display(), result.text);
        let out = wav.with_extension("cohere.json");
        let payload = serde_json::json!({
            "text": result.text,
            "words": result.words,
            "backend": "cohere",
            "model": args.model,
        });
        std::fs::write(&out, serde_json::to_string_pretty(&payload).unwrap())?;
        println!("wrote {}", out.display());
    }
    Ok(())
}

fn collect_wavs(path: &PathBuf) -> std::io::Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.clone()]);
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("wav") {
            out.push(p);
        }
    }
    out.sort();
    Ok(out)
}

mod anyhow_main {
    #[derive(Debug)]
    pub struct Error(pub String);
    impl std::fmt::Display for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{}", self.0)
        }
    }
    impl std::error::Error for Error {}
    impl From<std::io::Error> for Error {
        fn from(value: std::io::Error) -> Self {
            Self(value.to_string())
        }
    }
    pub type Result<T> = std::result::Result<T, Error>;
}
