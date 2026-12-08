// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::config::{LegacyFilePolicy, SyncDirection, SyncEndpoint};
use crate::error::{LierError, Result};
use crate::folder_sync::{
    ComparisonItem, ComparisonResult, DiffStatus, FolderSyncReport, SyncAction, SyncPreset,
    compare_folders_local_smart, execute_sync_local, safe_join_rel,
};
use crate::fs_guard::{copy_file_with_mtime, global_echo_guard};
use crate::ftp_sync::{archive_ftp_files, compare_folders_ftp, execute_sync_ftp};
use crate::identity::DeviceIdentity;
use crate::merkle::{ConflictResolutionPolicy, SyncPreview, hash_file};
use crate::mtp_sync::{archive_mtp_files, compare_folders_mtp, execute_sync_mtp};
use crate::transport::{
    TransferControl, TransferProgress, compare_folder_with_peer, compare_folders_remote,
    execute_sync_remote, expand_paths_for_send, sync_folder_with_policy,
};
use chrono::Local;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct EndpointSyncReport {
    pub items_transferred: usize,
    pub archived_legacy: usize,
    pub deleted_legacy: usize,
}

/// Summary returned by `compare_shared_folder_endpoint_detailed`.
#[derive(Debug, Clone)]
pub struct EndpointComparePreview {
    pub preview: SyncPreview,
    pub legacy_count: usize,
}

fn unique_dest_in(candidate: &Path) -> PathBuf {
    if !candidate.exists() {
        return candidate.to_path_buf();
    }
    let parent = candidate.parent().unwrap_or_else(|| Path::new("."));
    let stem = candidate
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = candidate.extension().and_then(|e| e.to_str());
    for i in 1..10_000 {
        let name = match ext {
            Some(e) => format!("{stem} ({i}).{e}"),
            None => format!("{stem} ({i})"),
        };
        let next = parent.join(name);
        if !next.exists() {
            return next;
        }
    }
    parent.join(format!("{}_{stem}", uuid::Uuid::new_v4()))
}

/// Copy queued files and folders into a local target folder (e.g. flash drive, external HDD, SMB share)
/// with SHA-256 verification, mtime preservation, pause/cancel support, and progress telemetry.
pub async fn send_quick_local_controlled<F>(
    target_dir: PathBuf,
    paths: Vec<PathBuf>,
    control: &TransferControl,
    mut on_progress: F,
) -> Result<usize>
where
    F: FnMut(TransferProgress) + Send + 'static,
{
    let control = control.clone();
    tokio::task::spawn_blocking(move || {
        if control.is_cancelled() {
            return Err(LierError::Cancelled);
        }
        let items = expand_paths_for_send(&paths)?;
        if items.is_empty() {
            return Ok(0);
        }
        fs::create_dir_all(&target_dir)?;
        let total_files = items.len();
        let total_bytes: u64 = items.iter().map(|i| i.size).sum();
        let mut sent_bytes = 0u64;

        for (idx, item) in items.iter().enumerate() {
            if control.is_cancelled() {
                return Err(LierError::Cancelled);
            }
            while control.is_paused() {
                if control.is_cancelled() {
                    return Err(LierError::Cancelled);
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: 0,
                file_total_bytes: item.size,
                total_sent_bytes: sent_bytes,
                total_bytes,
                rel_path: item.rel_path.clone(),
            });

            let candidate = safe_join_rel(&target_dir, &item.rel_path)?;
            let dest = unique_dest_in(&candidate);
            let src_hash = hash_file(&item.abs_path)?;
            copy_file_with_mtime(&item.abs_path, &dest)?;
            let dst_hash = hash_file(&dest)?;
            if src_hash != dst_hash {
                let _ = fs::remove_file(&dest);
                return Err(LierError::IntegrityMismatch(dest.display().to_string()));
            }
            sent_bytes += item.size;
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: item.size,
                file_total_bytes: item.size,
                total_sent_bytes: sent_bytes,
                total_bytes,
                rel_path: item.rel_path.clone(),
            });
        }
        Ok(total_files)
    })
    .await
    .map_err(|e| LierError::Protocol(e.to_string()))?
}

/// Pull files/folders from a local source path into `receive_dir` with progress and SHA-256 verification.
pub async fn pull_quick_local_controlled<F>(
    source_path: PathBuf,
    receive_dir: PathBuf,
    control: &TransferControl,
    mut on_progress: F,
) -> Result<Vec<(String, PathBuf, u64)>>
where
    F: FnMut(TransferProgress) + Send + 'static,
{
    let control = control.clone();
    tokio::task::spawn_blocking(move || {
        if control.is_cancelled() {
            return Err(LierError::Cancelled);
        }
        if !source_path.exists() {
            return Err(LierError::Protocol(format!(
                "Source path not found: {}",
                source_path.display()
            )));
        }
        let items = expand_paths_for_send(&[source_path])?;
        if items.is_empty() {
            return Ok(Vec::new());
        }
        fs::create_dir_all(&receive_dir)?;
        let total_files = items.len();
        let total_bytes: u64 = items.iter().map(|i| i.size).sum();
        let mut done_bytes = 0u64;
        let mut out = Vec::with_capacity(total_files);

        for (idx, item) in items.iter().enumerate() {
            if control.is_cancelled() {
                return Err(LierError::Cancelled);
            }
            while control.is_paused() {
                if control.is_cancelled() {
                    return Err(LierError::Cancelled);
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: 0,
                file_total_bytes: item.size,
                total_sent_bytes: done_bytes,
                total_bytes,
                rel_path: item.rel_path.clone(),
            });
            let candidate = safe_join_rel(&receive_dir, &item.rel_path)?;
            let dest = unique_dest_in(&candidate);
            let src_hash = hash_file(&item.abs_path)?;
            copy_file_with_mtime(&item.abs_path, &dest)?;
            let dst_hash = hash_file(&dest)?;
            if src_hash != dst_hash {
                let _ = fs::remove_file(&dest);
                return Err(LierError::IntegrityMismatch(dest.display().to_string()));
            }
            done_bytes += item.size;
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: item.size,
                file_total_bytes: item.size,
                total_sent_bytes: done_bytes,
                total_bytes,
                rel_path: item.rel_path.clone(),
            });
            out.push((item.rel_path.clone(), dest, item.size));
        }
        Ok(out)
    })
    .await
    .map_err(|e| LierError::Protocol(e.to_string()))?
}

/// Apply `SyncDirection`, `ConflictResolutionPolicy`, and `LegacyFilePolicy` onto a `ComparisonResult`.
pub fn apply_shared_folder_policies(
    result: &mut ComparisonResult,
    direction: SyncDirection,
    conflict_policy: ConflictResolutionPolicy,
    legacy_policy: LegacyFilePolicy,
) {
    let resolve_conflict = match conflict_policy {
        ConflictResolutionPolicy::KeepBothCopy => SyncAction::KeepBoth,
        ConflictResolutionPolicy::KeepLocal => SyncAction::CopyLeftToRight,
        ConflictResolutionPolicy::KeepRemote => SyncAction::CopyRightToLeft,
    };

    for item in &mut result.items {
        item.action = match direction {
            SyncDirection::Bidirectional => match item.status {
                DiffStatus::Identical => SyncAction::Skip,
                DiffStatus::OnlyLeft => SyncAction::CopyLeftToRight,
                DiffStatus::OnlyRight => SyncAction::CopyRightToLeft,
                DiffStatus::Moved => SyncAction::MoveRight,
                DiffStatus::Different => SyncAction::KeepNewer,
                DiffStatus::Conflict => resolve_conflict,
            },
            SyncDirection::SendOnly => match item.status {
                DiffStatus::Identical => SyncAction::Skip,
                DiffStatus::OnlyLeft | DiffStatus::Different => SyncAction::CopyLeftToRight,
                DiffStatus::Moved => SyncAction::MoveRight,
                DiffStatus::Conflict => match conflict_policy {
                    ConflictResolutionPolicy::KeepBothCopy => SyncAction::KeepBoth,
                    ConflictResolutionPolicy::KeepRemote => SyncAction::CopyRightToLeft,
                    ConflictResolutionPolicy::KeepLocal => SyncAction::CopyLeftToRight,
                },
                DiffStatus::OnlyRight => match legacy_policy {
                    LegacyFilePolicy::Keep => SyncAction::Skip,
                    LegacyFilePolicy::Archive | LegacyFilePolicy::Delete => SyncAction::DeleteRight,
                },
            },
            SyncDirection::ReceiveOnly => match item.status {
                DiffStatus::Identical => SyncAction::Skip,
                DiffStatus::OnlyRight | DiffStatus::Different | DiffStatus::Moved => {
                    SyncAction::CopyRightToLeft
                }
                DiffStatus::Conflict => match conflict_policy {
                    ConflictResolutionPolicy::KeepBothCopy => SyncAction::KeepBoth,
                    ConflictResolutionPolicy::KeepLocal => SyncAction::CopyLeftToRight,
                    ConflictResolutionPolicy::KeepRemote => SyncAction::CopyRightToLeft,
                },
                DiffStatus::OnlyLeft => match legacy_policy {
                    LegacyFilePolicy::Keep => SyncAction::Skip,
                    LegacyFilePolicy::Archive | LegacyFilePolicy::Delete => SyncAction::DeleteLeft,
                },
            },
        };
    }
}

fn comparison_to_preview(result: &ComparisonResult) -> EndpointComparePreview {
    let mut to_download = Vec::new();
    let mut to_upload = Vec::new();
    let mut conflicts = Vec::new();
    let mut legacy_count = 0usize;

    for item in &result.items {
        if item.status == DiffStatus::Conflict {
            conflicts.push(item.rel_path.clone());
        }
        let l_size = item.left.as_ref().map(|f| f.size).unwrap_or(0);
        let r_size = item.right.as_ref().map(|f| f.size).unwrap_or(0);
        match item.action {
            SyncAction::CopyLeftToRight | SyncAction::MoveRight => {
                to_upload.push((item.rel_path.clone(), l_size));
            }
            SyncAction::CopyRightToLeft => {
                to_download.push((item.rel_path.clone(), r_size));
            }
            SyncAction::DeleteLeft | SyncAction::DeleteRight => {
                legacy_count += 1;
            }
            SyncAction::KeepBoth => {
                if !conflicts.contains(&item.rel_path) {
                    conflicts.push(item.rel_path.clone());
                }
            }
            SyncAction::KeepNewer => match (&item.left, &item.right) {
                (Some(l), Some(r)) if l.mtime >= r.mtime => {
                    to_upload.push((item.rel_path.clone(), l.size));
                }
                _ => to_download.push((item.rel_path.clone(), r_size)),
            },
            SyncAction::Skip => {}
        }
    }

    EndpointComparePreview {
        preview: SyncPreview {
            to_download,
            to_upload,
            conflicts,
        },
        legacy_count,
    }
}

fn archive_local_files(root_dir: &Path, rel_paths: &[String], stamp: &str) -> Result<usize> {
    if rel_paths.is_empty() {
        return Ok(0);
    }
    let archive_root = root_dir.join(".liersync-archive").join(stamp);
    let mut moved = 0usize;
    for rel in rel_paths {
        let src = safe_join_rel(root_dir, rel)?;
        if src.is_file() {
            let dst = unique_dest_in(&safe_join_rel(&archive_root, rel)?);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            global_echo_guard().record_write(&src);
            global_echo_guard().record_write(&dst);
            if fs::rename(&src, &dst).is_err() {
                copy_file_with_mtime(&src, &dst)?;
                let _ = fs::remove_file(&src);
            }
            moved += 1;
        }
    }
    Ok(moved)
}

fn extract_legacy_paths_for_archive(
    items: &mut [ComparisonItem],
    direction: SyncDirection,
) -> Vec<String> {
    let mut paths = Vec::new();
    let target_action = match direction {
        SyncDirection::SendOnly => SyncAction::DeleteRight,
        SyncDirection::ReceiveOnly => SyncAction::DeleteLeft,
        SyncDirection::Bidirectional => return paths,
    };
    for item in items {
        if item.action == target_action {
            paths.push(item.rel_path.clone());
            item.action = SyncAction::Skip;
        }
    }
    paths
}

fn base_preset_for_direction(direction: SyncDirection) -> SyncPreset {
    match direction {
        SyncDirection::Bidirectional => SyncPreset::TwoWay,
        SyncDirection::SendOnly => SyncPreset::MirrorLeftToRight,
        SyncDirection::ReceiveOnly => SyncPreset::MirrorRightToLeft,
    }
}

fn parse_peer_socket_addr(raw: &str) -> Result<SocketAddr> {
    raw.trim()
        .parse::<SocketAddr>()
        .map_err(|_| LierError::Protocol(format!("Invalid peer SocketAddr: '{raw}'")))
}

fn count_report_actions(rep: &FolderSyncReport) -> usize {
    rep.copied_left_to_right
        + rep.copied_right_to_left
        + rep.moved_right
        + rep.deleted_left
        + rep.deleted_right
        + rep.conflicts_kept_both
}

/// Compare a shared folder against any `SyncEndpoint` (`Peer`, `Local`, `Ftp`, `Mtp`).
pub async fn compare_shared_folder_endpoint(
    local_dir: &Path,
    folder_id: &str,
    endpoint: &SyncEndpoint,
    identity: &DeviceIdentity,
    direction: SyncDirection,
    conflict_policy: ConflictResolutionPolicy,
    legacy_policy: LegacyFilePolicy,
) -> Result<EndpointComparePreview> {
    let preset = base_preset_for_direction(direction);
    match endpoint {
        SyncEndpoint::Peer {
            addr,
            remote_folder,
        } => {
            let sock = parse_peer_socket_addr(addr)?;
            if let Some(rf) = remote_folder
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let mut cmp =
                    compare_folders_remote(sock, identity, local_dir, rf, false, preset).await?;
                apply_shared_folder_policies(&mut cmp, direction, conflict_policy, legacy_policy);
                Ok(comparison_to_preview(&cmp))
            } else {
                let preview =
                    compare_folder_with_peer(sock, identity, folder_id, local_dir).await?;
                Ok(EndpointComparePreview {
                    preview,
                    legacy_count: 0,
                })
            }
        }
        SyncEndpoint::Local { path } => {
            let local_buf = local_dir.to_path_buf();
            let right_buf = PathBuf::from(path.trim());
            let mut cmp = tokio::task::spawn_blocking(move || {
                compare_folders_local_smart(&local_buf, &right_buf, false, preset)
            })
            .await
            .map_err(|e| LierError::Protocol(e.to_string()))??;
            apply_shared_folder_policies(&mut cmp, direction, conflict_policy, legacy_policy);
            Ok(comparison_to_preview(&cmp))
        }
        SyncEndpoint::Ftp { .. } => {
            let cfg = endpoint
                .to_ftp_config()
                .ok_or_else(|| LierError::Protocol("Invalid FTP endpoint".into()))?;
            let mut cmp = compare_folders_ftp(local_dir, &cfg, false, preset).await?;
            apply_shared_folder_policies(&mut cmp, direction, conflict_policy, legacy_policy);
            Ok(comparison_to_preview(&cmp))
        }
        SyncEndpoint::Mtp {
            device_id, subpath, ..
        } => {
            let local_buf = local_dir.to_path_buf();
            let dev = device_id.clone();
            let sub = subpath.clone();
            let mut cmp = tokio::task::spawn_blocking(move || {
                compare_folders_mtp(&local_buf, &dev, &sub, false, preset)
            })
            .await
            .map_err(|e| LierError::Protocol(e.to_string()))??;
            apply_shared_folder_policies(&mut cmp, direction, conflict_policy, legacy_policy);
            Ok(comparison_to_preview(&cmp))
        }
    }
}

/// Synchronize a shared folder against any `SyncEndpoint` (`Peer`, `Local`, `Ftp`, `Mtp`),
/// respecting `SyncDirection`, `ConflictResolutionPolicy`, and `LegacyFilePolicy`.
#[allow(clippy::too_many_arguments)]
pub async fn sync_shared_folder_endpoint(
    local_dir: &Path,
    folder_id: &str,
    endpoint: &SyncEndpoint,
    identity: &DeviceIdentity,
    direction: SyncDirection,
    conflict_policy: ConflictResolutionPolicy,
    legacy_policy: LegacyFilePolicy,
    control: &TransferControl,
) -> Result<EndpointSyncReport> {
    let preset = base_preset_for_direction(direction);
    let stamp = Local::now().format("%Y%m%d_%H%M%S").to_string();

    match endpoint {
        SyncEndpoint::Peer {
            addr,
            remote_folder,
        } => {
            let sock = parse_peer_socket_addr(addr)?;
            if let Some(rf) = remote_folder
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let mut cmp =
                    compare_folders_remote(sock, identity, local_dir, rf, false, preset).await?;
                apply_shared_folder_policies(&mut cmp, direction, conflict_policy, legacy_policy);
                let mut archived_legacy = 0usize;
                if legacy_policy == LegacyFilePolicy::Archive
                    && direction == SyncDirection::ReceiveOnly
                {
                    let legacy_paths = extract_legacy_paths_for_archive(&mut cmp.items, direction);
                    archived_legacy = archive_local_files(local_dir, &legacy_paths, &stamp)?;
                }
                let rep =
                    execute_sync_remote(sock, identity, local_dir, rf, &cmp.items, control, |_| {})
                        .await?;
                Ok(EndpointSyncReport {
                    items_transferred: count_report_actions(&rep),
                    archived_legacy,
                    deleted_legacy: rep.deleted_left + rep.deleted_right,
                })
            } else {
                let chunks = sync_folder_with_policy(
                    sock,
                    identity,
                    folder_id,
                    local_dir,
                    direction,
                    conflict_policy,
                )
                .await?;
                Ok(EndpointSyncReport {
                    items_transferred: chunks,
                    archived_legacy: 0,
                    deleted_legacy: 0,
                })
            }
        }
        SyncEndpoint::Local { path } => {
            let local_buf = local_dir.to_path_buf();
            let right_buf = PathBuf::from(path.trim());
            let ctrl = control.clone();
            tokio::task::spawn_blocking(move || {
                fs::create_dir_all(&local_buf)?;
                fs::create_dir_all(&right_buf)?;
                let mut cmp = compare_folders_local_smart(&local_buf, &right_buf, false, preset)?;
                apply_shared_folder_policies(&mut cmp, direction, conflict_policy, legacy_policy);
                let mut archived_legacy = 0usize;
                if legacy_policy == LegacyFilePolicy::Archive {
                    let legacy_paths = extract_legacy_paths_for_archive(&mut cmp.items, direction);
                    let archive_side = match direction {
                        SyncDirection::SendOnly => &right_buf,
                        SyncDirection::ReceiveOnly => &local_buf,
                        SyncDirection::Bidirectional => &right_buf,
                    };
                    archived_legacy = archive_local_files(archive_side, &legacy_paths, &stamp)?;
                }
                let rep = execute_sync_local(&local_buf, &right_buf, &cmp.items, &ctrl, |_| {})?;
                Ok(EndpointSyncReport {
                    items_transferred: count_report_actions(&rep),
                    archived_legacy,
                    deleted_legacy: rep.deleted_left + rep.deleted_right,
                })
            })
            .await
            .map_err(|e| LierError::Protocol(e.to_string()))?
        }
        SyncEndpoint::Ftp { .. } => {
            let cfg = endpoint
                .to_ftp_config()
                .ok_or_else(|| LierError::Protocol("Invalid FTP endpoint".into()))?;
            fs::create_dir_all(local_dir)?;
            let mut cmp = compare_folders_ftp(local_dir, &cfg, false, preset).await?;
            apply_shared_folder_policies(&mut cmp, direction, conflict_policy, legacy_policy);
            let mut archived_legacy = 0usize;
            if legacy_policy == LegacyFilePolicy::Archive {
                let legacy_paths = extract_legacy_paths_for_archive(&mut cmp.items, direction);
                archived_legacy = match direction {
                    SyncDirection::SendOnly => {
                        archive_ftp_files(&cfg, &legacy_paths, &stamp).await?
                    }
                    SyncDirection::ReceiveOnly => {
                        archive_local_files(local_dir, &legacy_paths, &stamp)?
                    }
                    SyncDirection::Bidirectional => 0,
                };
            }
            let rep = execute_sync_ftp(local_dir, &cfg, &cmp.items, control, |_| {}).await?;
            Ok(EndpointSyncReport {
                items_transferred: count_report_actions(&rep),
                archived_legacy,
                deleted_legacy: rep.deleted_left + rep.deleted_right,
            })
        }
        SyncEndpoint::Mtp {
            device_id, subpath, ..
        } => {
            let local_buf = local_dir.to_path_buf();
            let dev = device_id.clone();
            let sub = subpath.clone();
            let ctrl = control.clone();
            tokio::task::spawn_blocking(move || {
                fs::create_dir_all(&local_buf)?;
                let mut cmp = compare_folders_mtp(&local_buf, &dev, &sub, false, preset)?;
                apply_shared_folder_policies(&mut cmp, direction, conflict_policy, legacy_policy);
                let mut archived_legacy = 0usize;
                if legacy_policy == LegacyFilePolicy::Archive {
                    let legacy_paths = extract_legacy_paths_for_archive(&mut cmp.items, direction);
                    archived_legacy = match direction {
                        SyncDirection::SendOnly => {
                            archive_mtp_files(&local_buf, &dev, &sub, &legacy_paths, &stamp)?
                        }
                        SyncDirection::ReceiveOnly => {
                            archive_local_files(&local_buf, &legacy_paths, &stamp)?
                        }
                        SyncDirection::Bidirectional => 0,
                    };
                }
                let rep = execute_sync_mtp(&local_buf, &dev, &sub, &cmp.items, &ctrl, |_| {})?;
                Ok(EndpointSyncReport {
                    items_transferred: count_report_actions(&rep),
                    archived_legacy,
                    deleted_legacy: rep.deleted_left + rep.deleted_right,
                })
            })
            .await
            .map_err(|e| LierError::Protocol(e.to_string()))?
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test]
    async fn quick_local_send_and_pull_roundtrip() {
        let base = std::env::temp_dir().join(format!("liersync_qlocal_{}", Uuid::new_v4()));
        let src_dir = base.join("src");
        let target_dir = base.join("usb_drive");
        let rx_dir = base.join("downloads");
        fs::create_dir_all(&src_dir).unwrap();

        let f1 = src_dir.join("notes.txt");
        fs::write(&f1, b"hello quick local").unwrap();

        let ctrl = TransferControl::new();
        let sent = send_quick_local_controlled(target_dir.clone(), vec![f1], &ctrl, |_| {})
            .await
            .unwrap();
        assert_eq!(sent, 1);
        assert_eq!(
            fs::read(target_dir.join("notes.txt")).unwrap(),
            b"hello quick local"
        );

        let pulled = pull_quick_local_controlled(
            target_dir.join("notes.txt"),
            rx_dir.clone(),
            &ctrl,
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(pulled.len(), 1);
        assert_eq!(
            fs::read(rx_dir.join("notes.txt")).unwrap(),
            b"hello quick local"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn endpoint_sync_local_send_only_respects_keep_archive_delete() {
        let base = std::env::temp_dir().join(format!("liersync_leg_{}", Uuid::new_v4()));
        let left = base.join("left");
        let right = base.join("right");
        fs::create_dir_all(&left).unwrap();
        fs::create_dir_all(&right).unwrap();

        fs::write(left.join("fresh.txt"), b"new").unwrap();
        fs::write(right.join("legacy.txt"), b"old").unwrap();

        let id = DeviceIdentity {
            device_id: "test".into(),
            device_name: "Test".into(),
            os: "test".into(),
            fingerprint: "fp".into(),
        };
        let ep = SyncEndpoint::Local {
            path: right.display().to_string(),
        };
        let ctrl = TransferControl::new();

        // 1. Keep: legacy.txt stays untouched
        let r1 = sync_shared_folder_endpoint(
            &left,
            "f1",
            &ep,
            &id,
            SyncDirection::SendOnly,
            ConflictResolutionPolicy::KeepLocal,
            LegacyFilePolicy::Keep,
            &ctrl,
        )
        .await
        .unwrap();
        assert_eq!(r1.items_transferred, 1);
        assert!(right.join("fresh.txt").exists());
        assert!(right.join("legacy.txt").exists());

        // 2. Archive: legacy.txt moves into .liersync-archive/
        let r2 = sync_shared_folder_endpoint(
            &left,
            "f1",
            &ep,
            &id,
            SyncDirection::SendOnly,
            ConflictResolutionPolicy::KeepLocal,
            LegacyFilePolicy::Archive,
            &ctrl,
        )
        .await
        .unwrap();
        assert_eq!(r2.archived_legacy, 1);
        assert!(!right.join("legacy.txt").exists());
        assert!(right.join(".liersync-archive").exists());

        // 3. Delete: another old file is removed
        fs::write(right.join("extra.txt"), b"del").unwrap();
        let r3 = sync_shared_folder_endpoint(
            &left,
            "f1",
            &ep,
            &id,
            SyncDirection::SendOnly,
            ConflictResolutionPolicy::KeepLocal,
            LegacyFilePolicy::Delete,
            &ctrl,
        )
        .await
        .unwrap();
        assert_eq!(r3.deleted_legacy, 1);
        assert!(!right.join("extra.txt").exists());

        let _ = fs::remove_dir_all(&base);
    }
}
