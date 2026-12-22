use markers_core::{LslMarkerLogger, MarkerSink};
use recorder_core::engine::LslRecordingEngine;
use recorder_core::xdf::reader::read_xdf_file;
use recorder_core::{RecordingEngine, RecordingSessionParams};

#[test]
fn textlogger_loopback_records_into_xdf() {
    if !lsl_ffi::is_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let txt_src = format!("pholog_rs_txt_{}", std::process::id());
    let brd_src = format!("pholog_rs_brd_{}", std::process::id());
    let mut logger = LslMarkerLogger::with_names_and_sources(
        "TextLogger",
        &txt_src,
        "EventBoard",
        &brd_src,
    )
    .expect("marker outlets");
    let mut recorder = LslRecordingEngine::new();
    for uid in logger.outlet_uids() {
        recorder.register_in_process_uid(uid);
    }
    recorder.refresh_with_timeout(1.5).unwrap();
    let streams = recorder
        .discovered_streams()
        .iter()
        .filter(|s| s.source_id == txt_src || s.source_id == brd_src)
        .cloned()
        .collect::<Vec<_>>();
    assert!(
        streams.iter().any(|s| s.source_id == txt_src),
        "test TextLogger should be discoverable"
    );
    let path = dir.path().join("loopback_log.xdf");
    recorder
        .start(RecordingSessionParams {
            filename: path.clone(),
            streams,
            watch_predicates: Vec::new(),
            sync_options: Default::default(),
            collect_offsets: true,
        })
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(400));
    logger.emit_text("hello-from-rust").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(900));
    recorder.stop().unwrap();
    let xdf = read_xdf_file(&path).unwrap();
    let text = xdf
        .streams
        .values()
        .find(|s| s.source_id == txt_src)
        .expect("TextLogger stream");
    let found = match &text.samples {
        recorder_core::xdf::reader::TypedSamples::String(rows) => {
            rows.iter().any(|row| row.iter().any(|v| v.contains("hello-from-rust")))
        }
        _ => false,
    };
    assert!(found, "recorded TextLogger samples should contain the marker");
}
