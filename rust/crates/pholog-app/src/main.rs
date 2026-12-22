mod app;
mod session;
mod singleton;
mod tray;

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use pholog_settings::resolve_xdf_folder;

use crate::app::PhoLogApp;
use crate::singleton::SingleInstanceGuard;

#[derive(Parser, Debug)]
#[command(about = "PhoLog LSL logger (Rust)")]
struct Args {
    /// Override the singleton lock and allow multiple instances
    #[arg(long = "unsafe", alias = "unsafe-mode")]
    unsafe_mode: bool,
    /// XDF output folder
    #[arg(long)]
    xdf_folder: Option<PathBuf>,
    /// Headless marker + XDF smoke test, then exit
    #[arg(long)]
    smoke: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let _guard = if args.unsafe_mode {
        None
    } else {
        Some(SingleInstanceGuard::acquire_default()?)
    };

    let xdf_folder = resolve_xdf_folder(args.xdf_folder.as_deref());
    if args.smoke {
        return run_smoke(&xdf_folder);
    }

    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([980.0, 860.0])
            .with_title("LSL Logger with XDF Recording"),
        ..Default::default()
    };
    eframe::run_native(
        "PhoLog",
        native_options,
        Box::new(move |cc| Ok(Box::new(PhoLogApp::new(cc, xdf_folder.clone())))),
    )
    .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    Ok(())
}

fn run_smoke(xdf_folder: &std::path::Path) -> Result<()> {
    use markers_core::{LslMarkerLogger, MarkerSink};
    use recorder_core::engine::LslRecordingEngine;
    use recorder_core::xdf::reader::read_xdf_file;
    use recorder_core::{RecordingEngine, RecordingSessionParams};

    std::fs::create_dir_all(xdf_folder)?;
    if !lsl_ffi::is_available() {
        anyhow::bail!("liblsl is not available");
    }
    let mut logger = LslMarkerLogger::new()?;
    let mut recorder = LslRecordingEngine::new();
    for uid in logger.outlet_uids() {
        recorder.register_in_process_uid(uid);
    }
    recorder.refresh_with_timeout(1.0)?;
    let streams = recorder
        .discovered_streams()
        .iter()
        .filter(|s| s.name == "TextLogger" || s.name == "EventBoard")
        .cloned()
        .collect::<Vec<_>>();
    let path = xdf_folder.join(format!(
        "smoke_{}_log.xdf",
        chrono::Local::now().format("%Y%m%d_%H%M%S")
    ));
    recorder.start(RecordingSessionParams {
        filename: path.clone(),
        streams,
        watch_predicates: Vec::new(),
        sync_options: Default::default(),
        collect_offsets: true,
    })?;
    std::thread::sleep(std::time::Duration::from_millis(400));
    logger.emit_text("smoke-test-marker")?;
    std::thread::sleep(std::time::Duration::from_millis(800));
    recorder.stop()?;
    let xdf = read_xdf_file(&path)?;
    let text = xdf
        .stream_by_name("TextLogger")
        .ok_or_else(|| anyhow::anyhow!("TextLogger missing from smoke XDF"))?;
    println!(
        "smoke ok: {} samples in TextLogger, file {}",
        text.samples.len(),
        path.display()
    );
    Ok(())
}
