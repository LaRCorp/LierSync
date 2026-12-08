// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::error::{LierError, Result};
use crate::fs_guard::{
    copy_file_with_mtime, global_echo_guard, is_internal_sync_artifact, parallel_map_results,
    promote_part_file, temp_part_path,
};
use crate::ignore::IgnoreRules;
use crate::merkle::{create_conflict_copy, hash_bytes, hash_file};
use crate::transport::TransferControl;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FolderFileInfo {
    pub rel_path: String,
    pub size: u64,
    pub mtime: i64,
    #[serde(default)]
    pub file_hash: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum DiffStatus {
    OnlyLeft,
    OnlyRight,
    Identical,
    Different,
    Conflict,
    Moved,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum SyncAction {
    CopyLeftToRight,
    CopyRightToLeft,
    DeleteLeft,
    DeleteRight,
    MoveRight,
    #[default]
    Skip,
    KeepNewer,
    KeepBoth,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum SyncPreset {
    #[default]
    TwoWay,
    MirrorLeftToRight,
    MirrorRightToLeft,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComparisonItem {
    pub rel_path: String,
    pub left: Option<FolderFileInfo>,
    pub right: Option<FolderFileInfo>,
    pub status: DiffStatus,
    pub action: SyncAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_right_path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ComparisonResult {
    pub left_root: String,
    pub right_root: String,
    pub left_root_hash: String,
    pub right_root_hash: String,
    pub items: Vec<ComparisonItem>,
}

impl ComparisonResult {
    pub fn counts(&self) -> ComparisonCounts {
        let mut c = ComparisonCounts::default();
        for item in &self.items {
            match item.status {
                DiffStatus::Identical => c.identical += 1,
                DiffStatus::OnlyLeft => c.only_left += 1,
                DiffStatus::OnlyRight => c.only_right += 1,
                DiffStatus::Different => c.different += 1,
                DiffStatus::Conflict => c.conflicts += 1,
                DiffStatus::Moved => c.moved += 1,
            }
            if matches!(
                item.action,
                SyncAction::DeleteLeft | SyncAction::DeleteRight
            ) {
                c.pending_deletes += 1;
            }
            if item.action != SyncAction::Skip {
                c.actionable += 1;
            }
        }
        c
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ComparisonCounts {
    pub identical: usize,
    pub only_left: usize,
    pub only_right: usize,
    pub different: usize,
    pub conflicts: usize,
    pub moved: usize,
    pub pending_deletes: usize,
    pub actionable: usize,
}

#[derive(Debug, Clone)]
pub struct FolderSyncProgress {
    pub done_items: usize,
    pub total_items: usize,
    pub current_path: String,
    pub bytes_done: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderSyncReport {
    pub copied_left_to_right: usize,
    pub copied_right_to_left: usize,
    pub deleted_left: usize,
    pub deleted_right: usize,
    pub moved_right: usize,
    pub conflicts_kept_both: usize,
    pub skipped: usize,
}

const SCAN_CACHE_FILE: &str = ".liersync-scan-cache.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedScanEntry {
    size: u64,
    mtime: i64,
    sha256: String,
}

fn load_scan_cache(root_dir: &Path) -> BTreeMap<String, CachedScanEntry> {
    let path = root_dir.join(SCAN_CACHE_FILE);
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_scan_cache(root_dir: &Path, cache: &BTreeMap<String, CachedScanEntry>) {
    if cache.is_empty() {
        return;
    }
    let path = root_dir.join(SCAN_CACHE_FILE);
    let part = temp_part_path(&path);
    if let Ok(bytes) = serde_json::to_vec(cache)
        && fs::write(&part, bytes).is_ok()
    {
        let _ = promote_part_file(&part, &path, 0);
    }
}

/// Recursively scan a folder, respecting `.liersyncignore` and skipping `.sync-conflict-*` copies.
/// Uses cached `(size, mtime) -> sha256` entries and multi-core parallel hashing when `compute_hash` is true.
pub fn scan_folder(
    root_dir: &Path,
    compute_hash: bool,
) -> Result<(String, BTreeMap<String, FolderFileInfo>)> {
    let mut files = BTreeMap::new();
    if !root_dir.exists() {
        return Ok((hash_bytes(b"empty"), files));
    }
    if let Err(e) = fs::read_dir(root_dir) {
        return Err(LierError::Protocol(format!(
            "Cannot read folder '{}': {e}",
            root_dir.display()
        )));
    }

    let ignore_rules = IgnoreRules::load_for_dir(root_dir);
    let mut pending_hashes: Vec<(String, std::path::PathBuf, u64, i64)> = Vec::new();
    let cached = if compute_hash {
        load_scan_cache(root_dir)
    } else {
        BTreeMap::new()
    };

    for entry in WalkDir::new(root_dir)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(root_dir) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if is_internal_sync_artifact(&rel_str) || ignore_rules.is_ignored(&rel_str, false) {
            continue;
        }
        let meta = entry.metadata()?;
        let size = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if compute_hash {
            if let Some(hit) = cached.get(&rel_str)
                && hit.size == size
                && hit.mtime == mtime
            {
                files.insert(
                    rel_str.clone(),
                    FolderFileInfo {
                        rel_path: rel_str,
                        size,
                        mtime,
                        file_hash: Some(hit.sha256.clone()),
                    },
                );
            } else {
                pending_hashes.push((rel_str, path.to_path_buf(), size, mtime));
            }
        } else {
            files.insert(
                rel_str.clone(),
                FolderFileInfo {
                    rel_path: rel_str,
                    size,
                    mtime,
                    file_hash: None,
                },
            );
        }
    }

    if compute_hash {
        let dirty_cache = !pending_hashes.is_empty() || cached.len() != files.len();
        if !pending_hashes.is_empty() {
            let computed = parallel_map_results(pending_hashes, |(rel, path, size, mtime)| {
                let sha = hash_file(path)?;
                Ok((rel.clone(), *size, *mtime, sha))
            })?;
            for (rel_str, size, mtime, sha) in computed {
                files.insert(
                    rel_str.clone(),
                    FolderFileInfo {
                        rel_path: rel_str,
                        size,
                        mtime,
                        file_hash: Some(sha),
                    },
                );
            }
        }
        if dirty_cache {
            let next_cache: BTreeMap<String, CachedScanEntry> = files
                .iter()
                .filter_map(|(rel, info)| {
                    info.file_hash.as_ref().map(|sha| {
                        (
                            rel.clone(),
                            CachedScanEntry {
                                size: info.size,
                                mtime: info.mtime,
                                sha256: sha.clone(),
                            },
                        )
                    })
                })
                .collect();
            save_scan_cache(root_dir, &next_cache);
        }
    }

    let mut root_hasher = Sha256::new();
    for (rel, info) in &files {
        root_hasher.update(rel.as_bytes());
        root_hasher.update(info.size.to_le_bytes());
        if let Some(h) = &info.file_hash {
            root_hasher.update(h.as_bytes());
        } else {
            root_hasher.update(info.mtime.to_le_bytes());
        }
    }
    let root_hash = format!("{:x}", root_hasher.finalize());
    Ok((root_hash, files))
}

/// Compare two scanned folder maps and assign default `SyncAction`s according to `preset`.
pub fn compare_folders(
    left_root: &str,
    left_hash: &str,
    left_files: &BTreeMap<String, FolderFileInfo>,
    right_root: &str,
    right_hash: &str,
    right_files: &BTreeMap<String, FolderFileInfo>,
    preset: SyncPreset,
) -> ComparisonResult {
    let mut all_paths = BTreeSet::new();
    for k in left_files.keys() {
        all_paths.insert(k.clone());
    }
    for k in right_files.keys() {
        all_paths.insert(k.clone());
    }

    let fast_identical_root = left_hash == right_hash && left_files.len() == right_files.len();
    let mut items = Vec::with_capacity(all_paths.len());

    for rel in all_paths {
        let left = left_files.get(&rel).cloned();
        let right = right_files.get(&rel).cloned();
        let status = match (&left, &right) {
            (Some(_), None) => DiffStatus::OnlyLeft,
            (None, Some(_)) => DiffStatus::OnlyRight,
            (Some(l), Some(r)) => {
                if fast_identical_root || entries_match(l, r) {
                    DiffStatus::Identical
                } else if (l.mtime - r.mtime).abs() <= 2 {
                    // Concurrent/ambiguous modification with close timestamps -> conflict
                    DiffStatus::Conflict
                } else {
                    DiffStatus::Different
                }
            }
            (None, None) => continue,
        };
        let action = default_action_for(status, left.as_ref(), right.as_ref(), preset);
        items.push(ComparisonItem {
            rel_path: rel,
            left,
            right,
            status,
            action,
            legacy_right_path: None,
        });
    }

    let mut result = ComparisonResult {
        left_root: left_root.to_string(),
        right_root: right_root.to_string(),
        left_root_hash: left_hash.to_string(),
        right_root_hash: right_hash.to_string(),
        items,
    };
    detect_moved_and_legacy_files(&mut result, preset);
    result
}

/// Find `(OnlyLeft, OnlyRight)` pairs that share an identical non-zero byte size so remote/local
/// callers can hash just those candidate files instead of hashing the entire tree.
pub fn find_size_matched_candidate_paths(
    left_files: &BTreeMap<String, FolderFileInfo>,
    right_files: &BTreeMap<String, FolderFileInfo>,
) -> (Vec<String>, Vec<String>) {
    let mut left_by_size: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for (rel, info) in left_files {
        if info.size > 0 && !right_files.contains_key(rel) {
            left_by_size.entry(info.size).or_default().push(rel.clone());
        }
    }
    let mut right_by_size: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for (rel, info) in right_files {
        if info.size > 0 && !left_files.contains_key(rel) && left_by_size.contains_key(&info.size) {
            right_by_size
                .entry(info.size)
                .or_default()
                .push(rel.clone());
        }
    }
    let mut l_cands = Vec::new();
    let mut r_cands = Vec::new();
    for (sz, r_list) in right_by_size {
        if let Some(l_list) = left_by_size.get(&sz) {
            l_cands.extend(l_list.iter().cloned());
            r_cands.extend(r_list);
        }
    }
    (l_cands, r_cands)
}

/// Scan two local folders and automatically verify SHA-256 on any size-matched `OnlyLeft`/`OnlyRight`
/// candidates so moved/renamed legacy files are detected even when `compute_hash == false`.
pub fn compare_folders_local_smart(
    left_dir: &Path,
    right_dir: &Path,
    compute_hash: bool,
    preset: SyncPreset,
) -> Result<ComparisonResult> {
    let (lh, mut l_files) = scan_folder(left_dir, compute_hash)?;
    let (rh, mut r_files) = scan_folder(right_dir, compute_hash)?;
    if !compute_hash {
        let (l_cands, r_cands) = find_size_matched_candidate_paths(&l_files, &r_files);
        for rel in l_cands {
            if let Ok(full) = safe_join_rel(left_dir, &rel)
                && let Ok(h) = hash_file(&full)
                && let Some(info) = l_files.get_mut(&rel)
            {
                info.file_hash = Some(h);
            }
        }
        for rel in r_cands {
            if let Ok(full) = safe_join_rel(right_dir, &rel)
                && let Ok(h) = hash_file(&full)
                && let Some(info) = r_files.get_mut(&rel)
            {
                info.file_hash = Some(h);
            }
        }
    }
    Ok(compare_folders(
        &left_dir.display().to_string(),
        &lh,
        &l_files,
        &right_dir.display().to_string(),
        &rh,
        &r_files,
        preset,
    ))
}

/// Pair `OnlyLeft` items with identical-content `(size, sha256)` `OnlyRight` legacy items into
/// `DiffStatus::Moved` + `SyncAction::MoveRight` so moved/renamed files are relocated cleanly on
/// the right side instead of duplicated or re-uploaded.
pub fn detect_moved_and_legacy_files(result: &mut ComparisonResult, preset: SyncPreset) {
    let mut right_by_key: BTreeMap<(u64, String), Vec<usize>> = BTreeMap::new();
    for (idx, item) in result.items.iter().enumerate() {
        if item.status == DiffStatus::OnlyRight
            && let Some(ref r) = item.right
            && r.size > 0
            && let Some(ref h) = r.file_hash
        {
            right_by_key
                .entry((r.size, h.clone()))
                .or_default()
                .push(idx);
        }
    }

    if right_by_key.is_empty() {
        return;
    }

    let mut consumed_right = BTreeSet::new();
    for idx in 0..result.items.len() {
        if result.items[idx].status != DiffStatus::OnlyLeft {
            continue;
        }
        let Some((sz, h)) = result.items[idx]
            .left
            .as_ref()
            .and_then(|l| (l.size > 0).then_some(l.size).zip(l.file_hash.clone()))
        else {
            continue;
        };
        let Some(candidates) = right_by_key.get(&(sz, h)) else {
            continue;
        };
        let Some(&r_idx) = candidates.iter().find(|&&ri| !consumed_right.contains(&ri)) else {
            continue;
        };

        consumed_right.insert(r_idx);
        let right_item = result.items[r_idx].clone();
        let legacy_rel = right_item.rel_path.clone();
        result.items[idx].right = right_item.right;
        result.items[idx].status = DiffStatus::Moved;
        result.items[idx].legacy_right_path = Some(legacy_rel);
        result.items[idx].action = match preset {
            SyncPreset::TwoWay | SyncPreset::MirrorLeftToRight => SyncAction::MoveRight,
            SyncPreset::MirrorRightToLeft => SyncAction::Skip,
        };
    }

    if !consumed_right.is_empty() {
        let mut idx = 0usize;
        result.items.retain(|_| {
            let keep = !consumed_right.contains(&idx);
            idx += 1;
            keep
        });
    }
}

fn entries_match(l: &FolderFileInfo, r: &FolderFileInfo) -> bool {
    if l.size != r.size {
        return false;
    }
    match (&l.file_hash, &r.file_hash) {
        (Some(lh), Some(rh)) => lh == rh,
        // Allow ±2s mtime tolerance across FAT32/exFAT/SAF/FTP rounding,
        // and treat equal-size files as identical when a side lacks mtime (0).
        _ => l.mtime == 0 || r.mtime == 0 || (l.mtime - r.mtime).abs() <= 2,
    }
}

pub fn default_action_for(
    status: DiffStatus,
    left: Option<&FolderFileInfo>,
    right: Option<&FolderFileInfo>,
    preset: SyncPreset,
) -> SyncAction {
    match (preset, status) {
        (_, DiffStatus::Identical) => SyncAction::Skip,
        // Never auto-overwrite conflicts without explicit user choice
        (_, DiffStatus::Conflict) => SyncAction::Skip,
        (SyncPreset::TwoWay, DiffStatus::OnlyLeft) => SyncAction::CopyLeftToRight,
        (SyncPreset::TwoWay, DiffStatus::OnlyRight) => SyncAction::CopyRightToLeft,
        (SyncPreset::TwoWay, DiffStatus::Different) => match (left, right) {
            (Some(l), Some(r)) if l.mtime >= r.mtime => SyncAction::CopyLeftToRight,
            (Some(_), Some(_)) => SyncAction::CopyRightToLeft,
            _ => SyncAction::Skip,
        },
        (SyncPreset::MirrorLeftToRight, DiffStatus::OnlyLeft)
        | (SyncPreset::MirrorLeftToRight, DiffStatus::Different) => SyncAction::CopyLeftToRight,
        (SyncPreset::MirrorLeftToRight, DiffStatus::OnlyRight) => SyncAction::DeleteRight,
        (SyncPreset::MirrorRightToLeft, DiffStatus::OnlyRight)
        | (SyncPreset::MirrorRightToLeft, DiffStatus::Different) => SyncAction::CopyRightToLeft,
        (SyncPreset::MirrorRightToLeft, DiffStatus::OnlyLeft) => SyncAction::DeleteLeft,
        (SyncPreset::TwoWay | SyncPreset::MirrorLeftToRight, DiffStatus::Moved) => {
            SyncAction::MoveRight
        }
        (SyncPreset::MirrorRightToLeft, DiffStatus::Moved) => SyncAction::Skip,
    }
}

pub fn apply_preset(result: &mut ComparisonResult, preset: SyncPreset) {
    for item in &mut result.items {
        item.action =
            default_action_for(item.status, item.left.as_ref(), item.right.as_ref(), preset);
    }
}

/// Resolve effective copy direction for `KeepNewer`.
pub fn resolve_effective_action(item: &ComparisonItem) -> SyncAction {
    if item.action != SyncAction::KeepNewer {
        return item.action;
    }
    match (&item.left, &item.right) {
        (Some(l), Some(r)) if l.mtime >= r.mtime => SyncAction::CopyLeftToRight,
        (Some(_), Some(_)) => SyncAction::CopyRightToLeft,
        (Some(_), None) => SyncAction::CopyLeftToRight,
        (None, Some(_)) => SyncAction::CopyRightToLeft,
        (None, None) => SyncAction::Skip,
    }
}

/// Execute planned actions locally between `left_dir` and `right_dir`.
pub fn execute_sync_local<F>(
    left_dir: &Path,
    right_dir: &Path,
    items: &[ComparisonItem],
    control: &TransferControl,
    on_progress: F,
) -> Result<FolderSyncReport>
where
    F: FnMut(FolderSyncProgress),
{
    execute_sync_local_tracked(left_dir, right_dir, items, control, on_progress, |_| {})
}

/// Execute planned actions locally while reporting each completed relative path for checkpointing.
pub fn execute_sync_local_tracked<F, D>(
    left_dir: &Path,
    right_dir: &Path,
    items: &[ComparisonItem],
    control: &TransferControl,
    mut on_progress: F,
    mut on_item_done: D,
) -> Result<FolderSyncReport>
where
    F: FnMut(FolderSyncProgress),
    D: FnMut(&str),
{
    let actionable: Vec<&ComparisonItem> = items
        .iter()
        .filter(|i| resolve_effective_action(i) != SyncAction::Skip)
        .collect();
    let total_items = actionable.len();
    let total_bytes: u64 = actionable
        .iter()
        .map(|i| match resolve_effective_action(i) {
            SyncAction::CopyLeftToRight => i.left.as_ref().map(|f| f.size).unwrap_or(0),
            SyncAction::CopyRightToLeft => i.right.as_ref().map(|f| f.size).unwrap_or(0),
            SyncAction::KeepBoth => {
                i.left.as_ref().map(|f| f.size).unwrap_or(0)
                    + i.right.as_ref().map(|f| f.size).unwrap_or(0)
            }
            _ => 0,
        })
        .sum();

    let mut report = FolderSyncReport {
        skipped: items.len().saturating_sub(total_items),
        ..Default::default()
    };
    let mut meta_items = Vec::new();
    let mut transfer_items = Vec::new();
    for item in actionable {
        match resolve_effective_action(item) {
            SyncAction::DeleteLeft | SyncAction::DeleteRight | SyncAction::MoveRight => {
                meta_items.push(item);
            }
            SyncAction::CopyLeftToRight | SyncAction::CopyRightToLeft | SyncAction::KeepBoth => {
                transfer_items.push(item);
            }
            SyncAction::Skip | SyncAction::KeepNewer => {}
        }
    }

    let mut done_items = 0usize;
    let mut bytes_done = 0u64;

    // Phase A: metadata operations (deletes & moves) run in order to prevent path collisions
    for item in meta_items {
        if control.is_cancelled() {
            return Err(LierError::Cancelled);
        }
        while control.is_paused() {
            if control.is_cancelled() {
                return Err(LierError::Cancelled);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        let left_path = safe_join_rel(left_dir, &item.rel_path)?;
        let right_path = safe_join_rel(right_dir, &item.rel_path)?;
        let eff = resolve_effective_action(item);

        on_progress(FolderSyncProgress {
            done_items,
            total_items,
            current_path: item.rel_path.clone(),
            bytes_done,
            total_bytes,
        });

        match eff {
            SyncAction::DeleteLeft => {
                if left_path.exists() {
                    global_echo_guard().record_write(&left_path);
                    fs::remove_file(&left_path)?;
                    report.deleted_left += 1;
                }
                on_item_done(&item.rel_path);
            }
            SyncAction::DeleteRight => {
                if right_path.exists() {
                    global_echo_guard().record_write(&right_path);
                    fs::remove_file(&right_path)?;
                    report.deleted_right += 1;
                }
                on_item_done(&item.rel_path);
            }
            SyncAction::MoveRight => {
                if let Some(ref legacy_rel) = item.legacy_right_path {
                    let legacy_path = safe_join_rel(right_dir, legacy_rel)?;
                    if legacy_path.exists() {
                        if let Some(parent) = right_path.parent() {
                            fs::create_dir_all(parent)?;
                        }
                        global_echo_guard().record_write(&legacy_path);
                        global_echo_guard().record_write(&right_path);
                        if right_path.exists() {
                            let _ = fs::remove_file(&right_path);
                        }
                        fs::rename(&legacy_path, &right_path)?;
                        report.moved_right += 1;
                        done_items += 1;
                        on_item_done(&item.rel_path);
                        continue;
                    }
                }
                if left_path.exists() {
                    copy_file_preserving_parents(&left_path, &right_path)?;
                    bytes_done += item.left.as_ref().map(|f| f.size).unwrap_or(0);
                    report.copied_left_to_right += 1;
                }
                on_item_done(&item.rel_path);
            }
            _ => {}
        }
        done_items += 1;
    }

    // Phase B: file copies across up to 4 concurrent local worker threads
    if !transfer_items.is_empty() {
        let workers = crate::fs_guard::parallel_worker_count()
            .min(4)
            .min(transfer_items.len());
        let next_idx = std::sync::atomic::AtomicUsize::new(0);
        let abort_flag = std::sync::atomic::AtomicBool::new(false);
        let (tx, rx) = std::sync::mpsc::channel::<Result<(String, u64, u8)>>();
        let mut first_err: Option<LierError> = None;

        std::thread::scope(|scope| {
            for _ in 0..workers {
                let tx_w = tx.clone();
                let items_ref = &transfer_items;
                let idx_ref = &next_idx;
                let abort_ref = &abort_flag;
                scope.spawn(move || {
                    loop {
                        if abort_ref.load(std::sync::atomic::Ordering::Relaxed) {
                            break;
                        }
                        if control.is_cancelled() {
                            let _ = tx_w.send(Err(LierError::Cancelled));
                            break;
                        }
                        while control.is_paused() {
                            if abort_ref.load(std::sync::atomic::Ordering::Relaxed) {
                                return;
                            }
                            if control.is_cancelled() {
                                let _ = tx_w.send(Err(LierError::Cancelled));
                                return;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(50));
                        }
                        let i = idx_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= items_ref.len() {
                            break;
                        }
                        let item = items_ref[i];
                        let step = (|| -> Result<(String, u64, u8)> {
                            let left_path = safe_join_rel(left_dir, &item.rel_path)?;
                            let right_path = safe_join_rel(right_dir, &item.rel_path)?;
                            let eff = resolve_effective_action(item);
                            let mut kind = 0u8;
                            let mut transferred = 0u64;
                            match eff {
                                SyncAction::CopyLeftToRight => {
                                    if left_path.exists() {
                                        copy_file_preserving_parents(&left_path, &right_path)?;
                                        transferred =
                                            item.left.as_ref().map(|f| f.size).unwrap_or(0);
                                        kind = 1;
                                    }
                                }
                                SyncAction::CopyRightToLeft => {
                                    if right_path.exists() {
                                        copy_file_preserving_parents(&right_path, &left_path)?;
                                        transferred =
                                            item.right.as_ref().map(|f| f.size).unwrap_or(0);
                                        kind = 2;
                                    }
                                }
                                SyncAction::KeepBoth => {
                                    if left_path.exists() && right_path.exists() {
                                        let _ = create_conflict_copy(&left_path)?;
                                        let _ = create_conflict_copy(&right_path)?;
                                        let l_size =
                                            item.left.as_ref().map(|f| f.size).unwrap_or(0);
                                        let r_size =
                                            item.right.as_ref().map(|f| f.size).unwrap_or(0);
                                        if l_size >= r_size {
                                            copy_file_preserving_parents(&left_path, &right_path)?;
                                        } else {
                                            copy_file_preserving_parents(&right_path, &left_path)?;
                                        }
                                        transferred = l_size + r_size;
                                        kind = 3;
                                    }
                                }
                                _ => {}
                            }
                            Ok((item.rel_path.clone(), transferred, kind))
                        })();
                        let is_err = step.is_err();
                        let _ = tx_w.send(step);
                        if is_err {
                            break;
                        }
                    }
                });
            }
            drop(tx);

            while let Ok(msg) = rx.recv() {
                match msg {
                    Ok((rel, transferred, kind)) => {
                        bytes_done += transferred;
                        done_items += 1;
                        match kind {
                            1 => report.copied_left_to_right += 1,
                            2 => report.copied_right_to_left += 1,
                            3 => report.conflicts_kept_both += 1,
                            _ => {}
                        }
                        on_item_done(&rel);
                        on_progress(FolderSyncProgress {
                            done_items,
                            total_items,
                            current_path: rel,
                            bytes_done,
                            total_bytes,
                        });
                    }
                    Err(e) => {
                        abort_flag.store(true, std::sync::atomic::Ordering::Relaxed);
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                }
            }
        });
        if let Some(err) = first_err {
            return Err(err);
        }
    }

    on_progress(FolderSyncProgress {
        done_items: total_items,
        total_items,
        current_path: String::new(),
        bytes_done: total_bytes,
        total_bytes,
    });

    Ok(report)
}

fn copy_file_preserving_parents(src: &Path, dst: &Path) -> Result<()> {
    copy_file_with_mtime(src, dst)
}

pub fn safe_join_rel(root: &Path, rel: &str) -> Result<std::path::PathBuf> {
    let clean = Path::new(rel);
    for comp in clean.components() {
        if matches!(
            comp,
            std::path::Component::ParentDir | std::path::Component::RootDir
        ) {
            return Err(LierError::Protocol(format!("Unsafe relative path: {rel}")));
        }
    }
    Ok(root.join(clean))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_and_compare_detects_all_diff_statuses_and_executes_sync() {
        let base = std::env::temp_dir().join(format!("liersync_ffs_{}", uuid::Uuid::new_v4()));
        let left = base.join("left");
        let right = base.join("right");
        fs::create_dir_all(&left).unwrap();
        fs::create_dir_all(&right).unwrap();

        fs::write(left.join("same.txt"), b"identical-content").unwrap();
        fs::write(right.join("same.txt"), b"identical-content").unwrap();
        fs::write(left.join("only_left.txt"), b"from-left").unwrap();
        fs::write(right.join("only_right.txt"), b"from-right").unwrap();
        fs::write(left.join("conflict.txt"), b"left-edit-a").unwrap();
        fs::write(right.join("conflict.txt"), b"right-edit-bb").unwrap();

        let (lh, lmap) = scan_folder(&left, true).unwrap();
        let (rh, rmap) = scan_folder(&right, true).unwrap();

        let mut cmp = compare_folders(
            &left.display().to_string(),
            &lh,
            &lmap,
            &right.display().to_string(),
            &rh,
            &rmap,
            SyncPreset::TwoWay,
        );

        let by_path = |p: &str| cmp.items.iter().find(|i| i.rel_path == p).unwrap().clone();
        assert_eq!(by_path("same.txt").status, DiffStatus::Identical);
        assert_eq!(by_path("only_left.txt").status, DiffStatus::OnlyLeft);
        assert_eq!(by_path("only_left.txt").action, SyncAction::CopyLeftToRight);
        assert_eq!(by_path("only_right.txt").status, DiffStatus::OnlyRight);
        assert_eq!(
            by_path("only_right.txt").action,
            SyncAction::CopyRightToLeft
        );
        assert_eq!(by_path("conflict.txt").status, DiffStatus::Conflict);
        assert_eq!(by_path("conflict.txt").action, SyncAction::Skip);

        // Resolve conflict explicitly to KeepBoth
        if let Some(c) = cmp.items.iter_mut().find(|i| i.rel_path == "conflict.txt") {
            c.action = SyncAction::KeepBoth;
        }

        let ctrl = TransferControl::new();
        let report = execute_sync_local(&left, &right, &cmp.items, &ctrl, |_| {}).unwrap();
        assert_eq!(report.copied_left_to_right, 1);
        assert_eq!(report.copied_right_to_left, 1);
        assert_eq!(report.conflicts_kept_both, 1);
        assert_eq!(report.skipped, 1);

        assert_eq!(fs::read(right.join("only_left.txt")).unwrap(), b"from-left");
        assert_eq!(
            fs::read(left.join("only_right.txt")).unwrap(),
            b"from-right"
        );

        // MirrorLeftToRight sets DeleteRight for OnlyRight
        let mut mirror = compare_folders(
            "left",
            &lh,
            &lmap,
            "right",
            &rh,
            &rmap,
            SyncPreset::MirrorLeftToRight,
        );
        assert_eq!(
            mirror
                .items
                .iter()
                .find(|i| i.rel_path == "only_right.txt")
                .unwrap()
                .action,
            SyncAction::DeleteRight
        );
        apply_preset(&mut mirror, SyncPreset::MirrorRightToLeft);
        assert_eq!(
            mirror
                .items
                .iter()
                .find(|i| i.rel_path == "only_left.txt")
                .unwrap()
                .action,
            SyncAction::DeleteLeft
        );

        // Equal size within 2s tolerance should be Identical (not Conflict)
        let mut t1 = BTreeMap::new();
        t1.insert(
            "track.mp3".into(),
            FolderFileInfo {
                rel_path: "track.mp3".into(),
                size: 4096,
                mtime: 1_700_000_000,
                file_hash: None,
            },
        );
        let mut t2 = BTreeMap::new();
        t2.insert(
            "track.mp3".into(),
            FolderFileInfo {
                rel_path: "track.mp3".into(),
                size: 4096,
                mtime: 1_700_000_002,
                file_hash: None,
            },
        );
        let tol = compare_folders("l", "a", &t1, "r", "b", &t2, SyncPreset::TwoWay);
        assert_eq!(tol.counts().identical, 1);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn moved_and_renamed_legacy_tracks_are_detected_and_moved() {
        let base = std::env::temp_dir().join(format!("liersync_moved_{}", uuid::Uuid::new_v4()));
        let pc_dir = base.join("pc");
        let phone_dir = base.join("phone");
        fs::create_dir_all(pc_dir.join("Albums/Artist")).unwrap();
        fs::create_dir_all(&phone_dir).unwrap();

        let track_bytes = b"exact-audio-track-payload-for-move-test-123456";
        fs::write(
            pc_dir.join("Albums/Artist/01 - Clean Title.mp3"),
            track_bytes,
        )
        .unwrap();
        fs::write(phone_dir.join("legacy_messy_name.mp3"), track_bytes).unwrap();

        let cmp =
            compare_folders_local_smart(&pc_dir, &phone_dir, false, SyncPreset::TwoWay).unwrap();
        assert_eq!(cmp.counts().moved, 1);
        assert_eq!(cmp.items.len(), 1);
        assert_eq!(cmp.items[0].status, DiffStatus::Moved);
        assert_eq!(cmp.items[0].action, SyncAction::MoveRight);
        assert_eq!(
            cmp.items[0].legacy_right_path.as_deref(),
            Some("legacy_messy_name.mp3")
        );

        let report = execute_sync_local(
            &pc_dir,
            &phone_dir,
            &cmp.items,
            &TransferControl::new(),
            |_| {},
        )
        .unwrap();
        assert_eq!(report.moved_right, 1);
        assert!(!phone_dir.join("legacy_messy_name.mp3").exists());
        assert_eq!(
            fs::read(phone_dir.join("Albums/Artist/01 - Clean Title.mp3")).unwrap(),
            track_bytes
        );

        let _ = fs::remove_dir_all(&base);
    }
}
