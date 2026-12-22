//! Background live Log History CSV writer.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use chrono::Local;
use crossbeam_channel::{bounded, Receiver, Sender};

const QUEUE_MAX: usize = 2000;

enum CsvCmd {
    Row { timestamp: String, message: String },
    Reconfigure { output_dir: Option<PathBuf>, enabled: Option<bool> },
    Stop,
}

pub struct LiveLogCsvWriter {
    enabled: Arc<AtomicBool>,
    started: AtomicBool,
    output_dir: Arc<Mutex<Option<PathBuf>>>,
    session_name: String,
    session_path: Arc<Mutex<Option<PathBuf>>>,
    tx: Option<Sender<CsvCmd>>,
    worker: Option<JoinHandle<()>>,
}

impl LiveLogCsvWriter {
    pub fn new(enabled: bool, output_dir: Option<PathBuf>) -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(enabled)),
            started: AtomicBool::new(false),
            output_dir: Arc::new(Mutex::new(output_dir)),
            session_name: Local::now().format("%Y%m%d_%H%M%S").to_string(),
            session_path: Arc::new(Mutex::new(None)),
            tx: None,
            worker: None,
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn session_path(&self) -> Option<PathBuf> {
        self.session_path.lock().unwrap().clone()
    }

    pub fn expected_session_path(&self) -> Option<PathBuf> {
        self.output_dir
            .lock()
            .unwrap()
            .as_ref()
            .map(|dir| dir.join(format!("live_log_{}.csv", self.session_name)))
    }

    pub fn start(&mut self, output_dir: Option<PathBuf>) {
        if let Some(dir) = output_dir {
            *self.output_dir.lock().unwrap() = Some(dir);
        }
        if self.started.load(Ordering::Relaxed) {
            if self.enabled() {
                if let Some(tx) = &self.tx {
                    let _ = tx.try_send(CsvCmd::Reconfigure {
                        output_dir: self.output_dir.lock().unwrap().clone(),
                        enabled: Some(true),
                    });
                }
            }
            return;
        }
        let (tx, rx) = bounded(QUEUE_MAX);
        let enabled = self.enabled.clone();
        let output_dir = self.output_dir.clone();
        let session_path = self.session_path.clone();
        let session_name = self.session_name.clone();
        self.worker = Some(thread::spawn(move || {
            writer_loop(rx, enabled, output_dir, session_path, session_name);
        }));
        self.tx = Some(tx);
        self.started.store(true, Ordering::Relaxed);
        if self.enabled() {
            if let Some(tx) = &self.tx {
                let _ = tx.try_send(CsvCmd::Reconfigure {
                    output_dir: self.output_dir.lock().unwrap().clone(),
                    enabled: Some(true),
                });
            }
        }
    }

    pub fn append(&self, timestamp: &str, message: &str) {
        if !self.enabled() || !self.started.load(Ordering::Relaxed) {
            return;
        }
        if let Some(tx) = &self.tx {
            if tx
                .try_send(CsvCmd::Row {
                    timestamp: timestamp.to_string(),
                    message: message.to_string(),
                })
                .is_err()
            {
                eprintln!("Warning: LiveLogCsvWriter queue full; dropping log CSV row");
            }
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(CsvCmd::Reconfigure {
                output_dir: None,
                enabled: Some(enabled),
            });
        }
    }

    pub fn reconfigure(&self, output_dir: PathBuf) {
        *self.output_dir.lock().unwrap() = Some(output_dir.clone());
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(CsvCmd::Reconfigure {
                output_dir: Some(output_dir),
                enabled: Some(self.enabled()),
            });
        }
    }

    pub fn stop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(CsvCmd::Stop);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.started.store(false, Ordering::Relaxed);
        self.enabled.store(false, Ordering::Relaxed);
    }
}

impl Drop for LiveLogCsvWriter {
    fn drop(&mut self) {
        self.stop();
    }
}

fn writer_loop(
    rx: Receiver<CsvCmd>,
    enabled: Arc<AtomicBool>,
    output_dir: Arc<Mutex<Option<PathBuf>>>,
    session_path: Arc<Mutex<Option<PathBuf>>>,
    session_name: String,
) {
    let mut file: Option<std::fs::File> = None;
    while let Ok(cmd) = rx.recv() {
        match cmd {
            CsvCmd::Stop => break,
            CsvCmd::Reconfigure {
                output_dir: dir,
                enabled: flag,
            } => {
                if let Some(flag) = flag {
                    enabled.store(flag, Ordering::Relaxed);
                }
                if !enabled.load(Ordering::Relaxed) {
                    file = None;
                    continue;
                }
                let dir = dir.or_else(|| output_dir.lock().unwrap().clone());
                if let Some(dir) = dir {
                    *output_dir.lock().unwrap() = Some(dir.clone());
                    match open_session_file(&dir, &session_name) {
                        Ok((opened, path)) => {
                            file = Some(opened);
                            *session_path.lock().unwrap() = Some(path);
                        }
                        Err(err) => {
                            eprintln!("Error opening live log CSV: {err}");
                            file = None;
                        }
                    }
                }
            }
            CsvCmd::Row { timestamp, message } => {
                if let Some(f) = file.as_mut() {
                    let line = format!(
                        "{},{}\n",
                        csv_escape(&timestamp),
                        csv_escape(&message)
                    );
                    if let Err(err) = f.write_all(line.as_bytes()).and_then(|_| f.flush()) {
                        eprintln!("Error writing live log CSV row: {err}");
                    }
                }
            }
        }
    }
}

fn open_session_file(output_dir: &Path, session_name: &str) -> std::io::Result<(std::fs::File, PathBuf)> {
    fs::create_dir_all(output_dir)?;
    let path = output_dir.join(format!("live_log_{session_name}.csv"));
    let write_header = !path.exists() || path.metadata().map(|m| m.len() == 0).unwrap_or(true);
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    if write_header {
        file.write_all(b"Timestamp,Message\n")?;
        file.flush()?;
    }
    Ok((file, path))
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\n']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::sleep;
    use std::time::Duration;
    use tempfile::tempdir;

    #[test]
    fn appends_header_and_rows() {
        let dir = tempdir().unwrap();
        let mut writer = LiveLogCsvWriter::new(true, Some(dir.path().to_path_buf()));
        writer.start(None);
        writer.append("2026-12-22 4:00:00 AM", "hello");
        sleep(Duration::from_millis(200));
        writer.stop();
        let path = writer.expected_session_path().unwrap();
        let text = fs::read_to_string(path).unwrap();
        assert!(text.starts_with("Timestamp,Message\n"));
        assert!(text.contains("hello"));
    }
}
