// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::error::{LierError, Result};
use crate::folder_sync::{
    ComparisonItem, FolderSyncProgress, FolderSyncReport, SyncAction, execute_sync_local_tracked,
    resolve_effective_action,
};
use crate::fs_guard::{promote_part_file, temp_part_path};
use crate::ftp_sync::{FtpTargetConfig, execute_sync_ftp_tracked};
use crate::identity::DeviceIdentity;
use crate::mtp_sync::execute_sync_mtp;
use crate::transport::{TransferControl, execute_sync_remote_tracked};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

pub const RESUME_CHECKPOINT_FILE: &str = ".liersync-resume.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncCheckpoint {
    pub session_id: String,
    pub mode: String, // "local" | "remote" | "ftp" | "mtp"
    pub left_dir: String,
    pub right_target: String,
    #[serde(default)]
    pub ftp_config_json: String,
    pub items: Vec<ComparisonItem>,
    #[serde(default)]
    pub completed_rel_paths: BTreeSet<String>,
    #[serde(default)]
    pub updated_at_secs: i64,
}

impl SyncCheckpoint {
    pub fn default_path(state_dir: &Path) -> PathBuf {
        state_dir.join(RESUME_CHECKPOINT_FILE)
    }

    fn done_log_path(checkpoint_path: &Path) -> PathBuf {
        let mut os = checkpoint_path.as_os_str().to_os_string();
        os.push(".done");
        PathBuf::from(os)
    }

    pub fn load(checkpoint_path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(checkpoint_path).ok()?;
        let mut cp: SyncCheckpoint = serde_json::from_str(&raw).ok()?;
        let done_log = Self::done_log_path(checkpoint_path);
        if let Ok(file) = fs::File::open(&done_log) {
            for line in BufReader::new(file).lines().map_while(|l| l.ok()) {
                let rel = line.trim();
                if !rel.is_empty() {
                    cp.completed_rel_paths.insert(rel.to_string());
                }
            }
        }
        Some(cp)
    }

    pub fn save(&self, checkpoint_path: &Path) -> Result<()> {
        if let Some(parent) = checkpoint_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let part = temp_part_path(checkpoint_path);
        let payload = serde_json::to_vec_pretty(self)?;
        fs::write(&part, payload)?;
        promote_part_file(&part, checkpoint_path, 0)?;

        // Rewrite companion done log so it stays synchronized with snapshot
        let done_log = Self::done_log_path(checkpoint_path);
        let mut out = fs::File::create(&done_log)?;
        for rel in &self.completed_rel_paths {
            writeln!(out, "{rel}")?;
        }
        out.flush()?;
        Ok(())
    }

    pub fn append_completed_rel(checkpoint_path: &Path, rel_path: &str) {
        let done_log = Self::done_log_path(checkpoint_path);
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&done_log) {
            let _ = writeln!(file, "{rel_path}");
            let _ = file.flush();
        }
    }

    pub fn clear(checkpoint_path: &Path) {
        let _ = fs::remove_file(checkpoint_path);
        let _ = fs::remove_file(Self::done_log_path(checkpoint_path));
    }

    pub fn remaining_items(&self) -> Vec<ComparisonItem> {
        self.items
            .iter()
            .filter(|i| {
                resolve_effective_action(i) != SyncAction::Skip
                    && !self.completed_rel_paths.contains(&i.rel_path)
            })
            .cloned()
            .collect()
    }

    pub fn remaining_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| {
                resolve_effective_action(i) != SyncAction::Skip
                    && !self.completed_rel_paths.contains(&i.rel_path)
            })
            .count()
    }

    pub fn ftp_config(&self) -> Result<FtpTargetConfig> {
        serde_json::from_str(&self.ftp_config_json)
            .map_err(|e| LierError::Protocol(format!("FTP config: {e}")))
    }

    pub fn encode_ftp_config(cfg: &FtpTargetConfig) -> String {
        serde_json::to_string(cfg).unwrap_or_default()
    }
}

pub enum SyncResumeTarget {
    Local {
        right_dir: PathBuf,
    },
    Remote {
        addr: SocketAddr,
        identity: DeviceIdentity,
        remote_dir: String,
    },
    Ftp {
        cfg: FtpTargetConfig,
    },
    Mtp {
        device_id: String,
        subpath: String,
    },
}

impl SyncResumeTarget {
    pub fn mode_str(&self) -> &'static str {
        match self {
            SyncResumeTarget::Local { .. } => "local",
            SyncResumeTarget::Remote { .. } => "remote",
            SyncResumeTarget::Ftp { .. } => "ftp",
            SyncResumeTarget::Mtp { .. } => "mtp",
        }
    }
}

/// Returns true when `err` represents a transient network/socket drop that can be retried
/// cleanly without altering the sync plan.
pub fn is_recoverable_network_error(err: &LierError) -> bool {
    match err {
        LierError::Cancelled | LierError::IntegrityMismatch(_) => false,
        LierError::Io(io_err) => matches!(
            io_err.kind(),
            std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::TimedOut
                | std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::NotConnected
                | std::io::ErrorKind::HostUnreachable
                | std::io::ErrorKind::NetworkUnreachable
        ),
        LierError::Protocol(msg) => {
            let low = msg.to_ascii_lowercase();
            let transient = low.contains("timeout")
                || low.contains("таймаут")
                || low.contains("timed out")
                || low.contains("eof")
                || low.contains("connection")
                || low.contains("broken pipe")
                || low.contains("reset")
                || low.contains("(421)")
                || low.contains("(425)")
                || low.contains("(426)")
                || low.contains("(451)");
            let fatal = low.contains("auth failed")
                || low.contains("530")
                || low.contains("rejected")
                || low.contains("unsafe relative path")
                || low.contains("invalid")
                || low.contains("cannot be empty");
            transient && !fatal
        }
        _ => false,
    }
}

fn merge_report(dst: &mut FolderSyncReport, add: &FolderSyncReport) {
    dst.copied_left_to_right += add.copied_left_to_right;
    dst.copied_right_to_left += add.copied_right_to_left;
    dst.deleted_left += add.deleted_left;
    dst.deleted_right += add.deleted_right;
    dst.moved_right += add.moved_right;
    dst.conflicts_kept_both += add.conflicts_kept_both;
    dst.skipped += add.skipped;
}

fn now_epoch_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Execute a sync plan with incremental `.liersync-resume.json` checkpointing and automatic
/// network-drop recovery (up to 45s wait window before returning so partial progress is saved).
#[allow(clippy::too_many_arguments)]
pub async fn execute_sync_resumable<F>(
    target: &SyncResumeTarget,
    left_dir: &Path,
    right_target_str: &str,
    ftp_config_json: &str,
    items: Vec<ComparisonItem>,
    checkpoint_path: Option<&Path>,
    initial_completed: BTreeSet<String>,
    control: &TransferControl,
    on_progress: F,
) -> Result<FolderSyncReport>
where
    F: FnMut(FolderSyncProgress) + Send + 'static,
{
    let total_all_actionable: usize = items
        .iter()
        .filter(|i| resolve_effective_action(i) != SyncAction::Skip)
        .count();
    let total_all_bytes: u64 = items
        .iter()
        .filter(|i| resolve_effective_action(i) != SyncAction::Skip)
        .map(|i| match resolve_effective_action(i) {
            SyncAction::CopyLeftToRight | SyncAction::MoveRight => {
                i.left.as_ref().map(|f| f.size).unwrap_or(0)
            }
            SyncAction::CopyRightToLeft => i.right.as_ref().map(|f| f.size).unwrap_or(0),
            SyncAction::KeepBoth => {
                i.left.as_ref().map(|f| f.size).unwrap_or(0)
                    + i.right.as_ref().map(|f| f.size).unwrap_or(0)
            }
            _ => 0,
        })
        .sum();

    let completed_set = Arc::new(Mutex::new(initial_completed.clone()));
    if let Some(cp_path) = checkpoint_path {
        let cp = SyncCheckpoint {
            session_id: uuid::Uuid::new_v4().to_string(),
            mode: target.mode_str().to_string(),
            left_dir: left_dir.display().to_string(),
            right_target: right_target_str.to_string(),
            ftp_config_json: ftp_config_json.to_string(),
            items: items.clone(),
            completed_rel_paths: initial_completed,
            updated_at_secs: now_epoch_secs(),
        };
        let _ = cp.save(cp_path);
    }

    let mut aggregate = FolderSyncReport {
        skipped: items.len().saturating_sub(total_all_actionable),
        ..Default::default()
    };

    let progress_cb = Arc::new(Mutex::new(on_progress));
    const MAX_NET_RETRIES: usize = 15;
    let mut attempt = 0usize;

    loop {
        control.check_or_wait().await?;

        let (done_before, done_bytes_before, remaining): (usize, u64, Vec<ComparisonItem>) = {
            let guard = completed_set.lock().unwrap();
            let mut rem = Vec::new();
            let mut db = 0u64;
            let mut dc = 0usize;
            for it in &items {
                let eff = resolve_effective_action(it);
                if eff == SyncAction::Skip {
                    continue;
                }
                let sz = match eff {
                    SyncAction::CopyLeftToRight | SyncAction::MoveRight => {
                        it.left.as_ref().map(|f| f.size).unwrap_or(0)
                    }
                    SyncAction::CopyRightToLeft => it.right.as_ref().map(|f| f.size).unwrap_or(0),
                    SyncAction::KeepBoth => {
                        it.left.as_ref().map(|f| f.size).unwrap_or(0)
                            + it.right.as_ref().map(|f| f.size).unwrap_or(0)
                    }
                    _ => 0,
                };
                if guard.contains(&it.rel_path) {
                    dc += 1;
                    db += sz;
                } else {
                    rem.push(it.clone());
                }
            }
            (dc, db, rem)
        };

        if remaining.is_empty() {
            if let Some(cp_path) = checkpoint_path {
                SyncCheckpoint::clear(cp_path);
            }
            break;
        }

        let cp_owned = checkpoint_path.map(Path::to_path_buf);
        let completed_clone = Arc::clone(&completed_set);
        let prog_clone = Arc::clone(&progress_cb);

        let mut on_item_done = move |rel: &str| {
            if let Ok(mut g) = completed_clone.lock() {
                g.insert(rel.to_string());
            }
            if let Some(ref cp) = cp_owned {
                SyncCheckpoint::append_completed_rel(cp, rel);
            }
        };

        let mut on_sub_progress = move |mut prog: FolderSyncProgress| {
            prog.done_items = (done_before + prog.done_items).min(total_all_actionable);
            prog.total_items = total_all_actionable;
            prog.bytes_done = (done_bytes_before + prog.bytes_done).min(total_all_bytes);
            prog.total_bytes = total_all_bytes;
            if let Ok(mut cb) = prog_clone.lock() {
                cb(prog);
            }
        };

        let attempt_res = match target {
            SyncResumeTarget::Local { right_dir } => {
                let ld = left_dir.to_path_buf();
                let rd = right_dir.clone();
                let ctrl_c = control.clone();
                tokio::task::spawn_blocking(move || {
                    execute_sync_local_tracked(
                        &ld,
                        &rd,
                        &remaining,
                        &ctrl_c,
                        &mut on_sub_progress,
                        &mut on_item_done,
                    )
                })
                .await
                .unwrap_or_else(|e| Err(LierError::Protocol(e.to_string())))
            }
            SyncResumeTarget::Remote {
                addr,
                identity,
                remote_dir,
            } => {
                execute_sync_remote_tracked(
                    *addr,
                    identity,
                    left_dir,
                    remote_dir,
                    &remaining,
                    control,
                    &mut on_sub_progress,
                    &mut on_item_done,
                )
                .await
            }
            SyncResumeTarget::Ftp { cfg } => {
                execute_sync_ftp_tracked(
                    left_dir,
                    cfg,
                    &remaining,
                    control,
                    &mut on_sub_progress,
                    &mut on_item_done,
                )
                .await
            }
            SyncResumeTarget::Mtp { device_id, subpath } => {
                let ld = left_dir.to_path_buf();
                let did = device_id.clone();
                let sub = subpath.clone();
                let ctrl_c = control.clone();
                tokio::task::spawn_blocking(move || {
                    execute_sync_mtp(&ld, &did, &sub, &remaining, &ctrl_c, on_sub_progress)
                })
                .await
                .unwrap_or_else(|e| Err(LierError::Protocol(e.to_string())))
            }
        };

        match attempt_res {
            Ok(partial) => {
                merge_report(&mut aggregate, &partial);
                if let Some(cp_path) = checkpoint_path {
                    SyncCheckpoint::clear(cp_path);
                }
                break;
            }
            Err(err) if is_recoverable_network_error(&err) && attempt < MAX_NET_RETRIES => {
                attempt += 1;
                if let Ok(mut cb) = progress_cb.lock() {
                    cb(FolderSyncProgress {
                        done_items: done_before,
                        total_items: total_all_actionable,
                        current_path: format!("WAITING_NET:{attempt}/{MAX_NET_RETRIES}"),
                        bytes_done: done_bytes_before,
                        total_bytes: total_all_bytes,
                    });
                }
                // Wait 3 seconds in responsive 250ms slices so Pause/Cancel is instant
                for _ in 0..12 {
                    control.check_or_wait().await?;
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
            Err(err) => {
                return Err(err);
            }
        }
    }

    if let Ok(mut cb) = progress_cb.lock() {
        cb(FolderSyncProgress {
            done_items: total_all_actionable,
            total_items: total_all_actionable,
            current_path: String::new(),
            bytes_done: total_all_bytes,
            total_bytes: total_all_bytes,
        });
    }

    Ok(aggregate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder_sync::FolderFileInfo;

    #[test]
    fn checkpoint_persists_and_tracks_remaining_items() {
        let base = std::env::temp_dir().join(format!("liersync_cp_{}", uuid::Uuid::new_v4()));
        let cp_path = SyncCheckpoint::default_path(&base);
        let items = vec![
            ComparisonItem {
                rel_path: "a.mp3".into(),
                left: Some(FolderFileInfo {
                    rel_path: "a.mp3".into(),
                    size: 10,
                    mtime: 100,
                    file_hash: None,
                }),
                right: None,
                status: crate::folder_sync::DiffStatus::OnlyLeft,
                action: SyncAction::CopyLeftToRight,
                legacy_right_path: None,
            },
            ComparisonItem {
                rel_path: "b.mp3".into(),
                left: Some(FolderFileInfo {
                    rel_path: "b.mp3".into(),
                    size: 20,
                    mtime: 100,
                    file_hash: None,
                }),
                right: None,
                status: crate::folder_sync::DiffStatus::OnlyLeft,
                action: SyncAction::CopyLeftToRight,
                legacy_right_path: None,
            },
        ];

        let cp = SyncCheckpoint {
            session_id: "s1".into(),
            mode: "local".into(),
            left_dir: "/l".into(),
            right_target: "/r".into(),
            ftp_config_json: String::new(),
            items,
            completed_rel_paths: BTreeSet::new(),
            updated_at_secs: 1,
        };
        cp.save(&cp_path).unwrap();
        SyncCheckpoint::append_completed_rel(&cp_path, "a.mp3");

        let loaded = SyncCheckpoint::load(&cp_path).unwrap();
        assert_eq!(loaded.remaining_count(), 1);
        assert_eq!(loaded.remaining_items()[0].rel_path, "b.mp3");

        SyncCheckpoint::clear(&cp_path);
        assert!(SyncCheckpoint::load(&cp_path).is_none());
        let _ = fs::remove_dir_all(&base);
    }
}
