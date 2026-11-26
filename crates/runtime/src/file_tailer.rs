use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::time::Duration;

use devdock_core::{LogEntry, LogStream, RuntimeEvent, ServiceId};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{self, MissedTickBehavior};
use tracing::{debug, warn};

use crate::log_buffer::LogHub;

const TAIL_POLL_INTERVAL: Duration = Duration::from_millis(200);
const INITIAL_EXISTING_TAIL_BYTES: u64 = 64 * 1024;

#[derive(Default)]
struct TailState {
    offsets: HashMap<PathBuf, u64>,
    pending_bytes: HashMap<PathBuf, Vec<u8>>,
    first_scan: bool,
}

/// Spawns a background task polling `.log` and `.txt` files inside `dir`.
pub fn spawn_dir_tailer(
    service_id: ServiceId,
    dir: PathBuf,
    log_hub: LogHub,
    events: async_channel::Sender<RuntimeEvent>,
    mut stop_rx: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = time::interval(TAIL_POLL_INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

        let mut state = TailState {
            first_scan: true,
            ..TailState::default()
        };

        loop {
            if *stop_rx.borrow() {
                break;
            }

            poll_directory_once(&service_id, &dir, &log_hub, &events, &mut state).await;
            state.first_scan = false;

            tokio::select! {
                _ = ticker.tick() => {}
                changed = stop_rx.changed() => {
                    if changed.is_err() || *stop_rx.borrow() {
                        break;
                    }
                }
            }
        }
    })
}

async fn poll_directory_once(
    service_id: &ServiceId,
    dir: &Path,
    log_hub: &LogHub,
    events: &async_channel::Sender<RuntimeEvent>,
    state: &mut TailState,
) {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return;
    };

    let mut files = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if is_supported_log_file(&path).await {
            files.push(path);
        }
    }
    files.sort();

    for path in files {
        read_appended_lines(service_id, &path, log_hub, events, state).await;
    }
}

async fn is_supported_log_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    if !ext.eq_ignore_ascii_case("log") && !ext.eq_ignore_ascii_case("txt") {
        return false;
    }
    tokio::fs::metadata(path)
        .await
        .is_ok_and(|meta| meta.is_file())
}

async fn read_appended_lines(
    service_id: &ServiceId,
    path: &Path,
    log_hub: &LogHub,
    events: &async_channel::Sender<RuntimeEvent>,
    state: &mut TailState,
) {
    let Ok(meta) = tokio::fs::metadata(path).await else {
        return;
    };
    let file_len = meta.len();

    let offset = state.offsets.entry(path.to_path_buf()).or_insert_with(|| {
        if state.first_scan {
            file_len.saturating_sub(INITIAL_EXISTING_TAIL_BYTES)
        } else {
            0
        }
    });

    if file_len < *offset {
        debug!(file = %path.display(), "log file truncated; rewinding offset to 0");
        *offset = 0;
        state.pending_bytes.remove(path);
    }

    if file_len == *offset {
        return;
    }

    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return;
    };
    if let Err(err) = file.seek(SeekFrom::Start(*offset)).await {
        warn!(file = %path.display(), error = %err, "failed to seek tailed log file");
        return;
    }

    let mut chunk = Vec::new();
    if let Err(err) = file.read_to_end(&mut chunk).await {
        warn!(file = %path.display(), error = %err, "failed to read tailed log file");
        return;
    }
    *offset += chunk.len() as u64;

    if chunk.is_empty() {
        return;
    }

    let pending = state.pending_bytes.entry(path.to_path_buf()).or_default();
    pending.extend_from_slice(&chunk);

    let file_label = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(ToOwned::to_owned);

    while let Some(newline_pos) = pending.iter().position(|&byte| byte == b'\n') {
        let raw_line: Vec<u8> = pending.drain(..=newline_pos).collect();
        let line_without_nl = raw_line.strip_suffix(b"\n").unwrap_or(&raw_line);
        let text = String::from_utf8_lossy(line_without_nl)
            .trim_end_matches('\r')
            .to_string();

        let mut entry = LogEntry::new(service_id.clone(), LogStream::ExternalFile, text);
        if let Some(name) = &file_label {
            entry = entry.with_source_file(name.clone());
        }

        log_hub.push(entry.clone());
        let _ = events.send(RuntimeEvent::LogAppended(entry)).await;
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn tails_appended_and_truncated_log_files() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("devdock-tailer-{unique}"));
        std::fs::create_dir_all(&dir).expect("create temp log dir");

        let log_hub = LogHub::default();
        let (tx, rx) = async_channel::unbounded();
        let (stop_tx, stop_rx) = watch::channel(false);
        let id = ServiceId::from("bundle");

        let handle = spawn_dir_tailer(id.clone(), dir.clone(), log_hub.clone(), tx, stop_rx);

        let log_path = dir.join("worker.log");
        {
            let mut f = std::fs::File::create(&log_path).expect("create log file");
            writeln!(f, "first line").expect("write line 1");
            writeln!(f, "second line").expect("write line 2");
        }

        let mut captured = Vec::new();
        while captured.len() < 2 {
            let evt = timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("timely log event")
                .expect("open channel");
            if let RuntimeEvent::LogAppended(entry) = evt {
                assert_eq!(entry.stream, LogStream::ExternalFile);
                assert_eq!(entry.source_file.as_deref(), Some("worker.log"));
                captured.push(entry.line);
            }
        }
        assert_eq!(captured, vec!["first line", "second line"]);

        // Truncate and write shorter text to verify offset rewind.
        {
            let mut f = std::fs::File::create(&log_path).expect("truncate log file");
            writeln!(f, "rotated").expect("write rotated line");
        }

        let rotated = loop {
            let evt = timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("timely rotated event")
                .expect("open channel");
            if let RuntimeEvent::LogAppended(entry) = evt {
                break entry.line;
            }
        };
        assert_eq!(rotated, "rotated");

        let _ = stop_tx.send(true);
        let _ = handle.await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
