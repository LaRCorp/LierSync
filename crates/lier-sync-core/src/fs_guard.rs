// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::error::Result;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

const DEFAULT_ECHO_TTL: Duration = Duration::from_secs(8);

static GLOBAL_ECHO_GUARD: OnceLock<SyncEchoGuard> = OnceLock::new();

pub fn global_echo_guard() -> &'static SyncEchoGuard {
    GLOBAL_ECHO_GUARD.get_or_init(SyncEchoGuard::new)
}

/// Normalize path keys across Windows slashes/casing for reliable suppression lookups.
fn normalize_path_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let slashed = trimmed.replace('\\', "/");
    if cfg!(windows) {
        slashed.to_ascii_lowercase()
    } else {
        slashed
    }
}

/// Tracks filesystem paths recently written/moved/deleted by LierSync so folder watchers
/// and auto-sync loops do not echo our own transfers back to the sender.
#[derive(Debug, Default)]
pub struct SyncEchoGuard {
    paths: Mutex<HashMap<String, Instant>>,
}

impl SyncEchoGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_write(&self, path: &Path) {
        self.record_write_for(path, DEFAULT_ECHO_TTL);
    }

    pub fn record_write_for(&self, path: &Path, ttl: Duration) {
        let deadline = Instant::now() + ttl;
        let Ok(mut map) = self.paths.lock() else {
            return;
        };
        let now = Instant::now();
        if map.len() > 2048 {
            map.retain(|_, exp| *exp > now);
        }
        map.insert(normalize_path_key(path), deadline);
        if let Ok(canon) = fs::canonicalize(path) {
            map.insert(normalize_path_key(&canon), deadline);
        }
    }

    pub fn is_suppressed(&self, path: &Path) -> bool {
        let Ok(mut map) = self.paths.lock() else {
            return false;
        };
        let now = Instant::now();
        let key = normalize_path_key(path);
        if let Some(exp) = map.get(&key) {
            if *exp > now {
                return true;
            }
            map.remove(&key);
        }
        if let Ok(canon) = fs::canonicalize(path) {
            let ckey = normalize_path_key(&canon);
            if let Some(exp) = map.get(&ckey) {
                if *exp > now {
                    return true;
                }
                map.remove(&ckey);
            }
        }
        false
    }
}

/// Returns true for internal staging/metadata/conflict artifacts created by LierSync.
pub fn is_internal_sync_artifact(rel_path: &str) -> bool {
    rel_path.contains(".sync-conflict-")
        || rel_path.contains(".liersync_part")
        || rel_path.starts_with(".liersync-")
        || rel_path.contains("/.liersync-")
}

/// Build an unambiguous `.liersync_part` staging path (`track.mp3` -> `track.mp3.liersync_part`).
pub fn temp_part_path(dest: &Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".liersync_part");
    PathBuf::from(os)
}

/// Build a sidecar `.meta` path beside a `.liersync_part` staging file.
pub fn part_meta_path(part_path: &Path) -> PathBuf {
    let mut os = part_path.as_os_str().to_os_string();
    os.push(".meta");
    PathBuf::from(os)
}

/// Read file modification time as Unix epoch seconds (`0` if unavailable).
pub fn get_file_mtime(path: &Path) -> i64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Best-effort preservation of Unix epoch seconds modification time on a file.
pub fn set_file_mtime(path: &Path, epoch_secs: i64) -> std::io::Result<()> {
    if epoch_secs <= 0 || !path.exists() {
        return Ok(());
    }
    let target = UNIX_EPOCH + Duration::from_secs(epoch_secs as u64);
    let file = OpenOptions::new().write(true).open(path)?;
    file.set_modified(target)?;
    Ok(())
}

/// Atomically promote a staged `.liersync_part` file to `dest_path`, preserving `mtime`
/// and recording the write in `global_echo_guard()`.
pub fn promote_part_file(part_path: &Path, dest_path: &Path, mtime_secs: i64) -> Result<()> {
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let guard = global_echo_guard();
    guard.record_write(part_path);
    guard.record_write(dest_path);

    let _ = set_file_mtime(part_path, mtime_secs);
    if dest_path.exists() {
        let _ = fs::remove_file(dest_path);
    }
    fs::rename(part_path, dest_path)?;
    let _ = set_file_mtime(dest_path, mtime_secs);
    guard.record_write(dest_path);
    Ok(())
}

/// Copy `src` to `dst` through `.liersync_part`, preserving `mtime` and marking echo suppression.
pub fn copy_file_with_mtime(src: &Path, dst: &Path) -> Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let mtime = get_file_mtime(src);
    let part = temp_part_path(dst);
    let guard = global_echo_guard();
    guard.record_write(&part);
    guard.record_write(dst);

    if let Err(e) = fs::copy(src, &part) {
        let _ = fs::remove_file(&part);
        return Err(e.into());
    }
    // Ensure copied bytes are synced before atomic replace when possible
    if let Ok(f) = File::open(&part) {
        let _ = f.sync_all();
    }
    promote_part_file(&part, dst, mtime)
}

/// Optimal bounded worker thread count for CPU/I/O-bound hashing and file ops (2..=6).
pub fn parallel_worker_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(2, 6)
}

/// Process a vector of inputs across a bounded worker thread pool, preserving order.
pub fn parallel_map_results<T, R, F>(items: Vec<T>, worker: F) -> Result<Vec<R>>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> Result<R> + Sync,
{
    if items.is_empty() {
        return Ok(Vec::new());
    }
    if items.len() == 1 {
        return Ok(vec![worker(&items[0])?]);
    }
    let workers = parallel_worker_count().min(items.len());
    let next_idx = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<Result<R>>>> = (0..items.len()).map(|_| Mutex::new(None)).collect();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    if idx >= items.len() {
                        break;
                    }
                    let res = worker(&items[idx]);
                    if let Ok(mut slot) = results[idx].lock() {
                        *slot = Some(res);
                    }
                }
            });
        }
    });

    let mut out = Vec::with_capacity(items.len());
    for slot in results {
        let res = slot
            .into_inner()
            .ok()
            .flatten()
            .unwrap_or_else(|| Err(crate::error::LierError::Protocol("Worker panicked".into())))?;
        out.push(res);
    }
    Ok(out)
}

/// Enable TCP_NODELAY and larger kernel socket buffers (512 KiB) for high-throughput LAN/Wi-Fi transfers.
pub fn tune_tcp_stream(stream: &tokio::net::TcpStream) {
    let _ = stream.set_nodelay(true);
    let sock = socket2::SockRef::from(stream);
    let _ = sock.set_send_buffer_size(512 * 1024);
    let _ = sock.set_recv_buffer_size(512 * 1024);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_part_path_keeps_original_extension_distinct() {
        let mp3 = temp_part_path(Path::new("Music/song.mp3"));
        let flac = temp_part_path(Path::new("Music/song.flac"));
        assert_ne!(mp3, flac);
        assert!(mp3.to_string_lossy().ends_with("song.mp3.liersync_part"));
    }

    #[test]
    fn echo_guard_suppresses_recent_writes_and_expires() {
        let guard = SyncEchoGuard::new();
        let p = PathBuf::from("Music/Track01.flac");
        assert!(!guard.is_suppressed(&p));
        guard.record_write_for(&p, Duration::from_millis(250));
        assert!(guard.is_suppressed(&p));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!guard.is_suppressed(&p));
    }

    #[test]
    fn copy_file_with_mtime_preserves_timestamp() {
        let base = std::env::temp_dir().join(format!("liersync_mfg_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        let src = base.join("src.mp3");
        let dst = base.join("sub").join("dst.mp3");
        fs::write(&src, b"audio-data").unwrap();
        let expected_mtime = 1_700_000_123i64;
        set_file_mtime(&src, expected_mtime).unwrap();

        copy_file_with_mtime(&src, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"audio-data");
        assert!((get_file_mtime(&dst) - expected_mtime).abs() <= 2);

        let _ = fs::remove_dir_all(&base);
    }
}
