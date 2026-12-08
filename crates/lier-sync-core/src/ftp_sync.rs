// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::error::{LierError, Result};
use crate::folder_sync::{
    ComparisonItem, ComparisonResult, FolderFileInfo, FolderSyncProgress, FolderSyncReport,
    SyncAction, SyncPreset, compare_folders, find_size_matched_candidate_paths,
    resolve_effective_action, safe_join_rel, scan_folder,
};
use crate::fs_guard::{
    get_file_mtime, global_echo_guard, is_internal_sync_artifact, part_meta_path,
    promote_part_file, temp_part_path, tune_tcp_stream,
};
use crate::merkle::{create_conflict_copy, hash_bytes, hash_file};
use crate::transport::{TransferControl, TransferProgress, expand_paths_for_send};
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use tokio::task::JoinSet;
use tokio::time::timeout;

const FTP_IO_TIMEOUT: Duration = Duration::from_secs(20);
const FTP_CHUNK_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FtpTargetConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub remote_dir: String,
}

impl Default for FtpTargetConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 2121,
            username: String::new(),
            password: String::new(),
            remote_dir: "/".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtpDirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: i64,
}

struct FtpSession {
    host: String,
    reader: BufReader<TcpStream>,
}

impl FtpSession {
    async fn connect(cfg: &FtpTargetConfig) -> Result<Self> {
        let host = cfg.host.trim();
        if host.is_empty() {
            return Err(LierError::Protocol("FTP host cannot be empty".into()));
        }
        let addr = format!("{host}:{}", cfg.port);
        let stream = timeout(FTP_IO_TIMEOUT, TcpStream::connect(&addr))
            .await
            .map_err(|_| LierError::Protocol(format!("FTP connect timeout: {addr}")))??;
        tune_tcp_stream(&stream);

        let mut sess = Self {
            host: host.to_string(),
            reader: BufReader::new(stream),
        };

        let (code, msg) = sess.read_response().await?;
        if code / 100 != 2 {
            return Err(LierError::Protocol(format!(
                "FTP greeting error {code}: {msg}"
            )));
        }

        let user = if cfg.username.trim().is_empty() {
            "anonymous"
        } else {
            cfg.username.trim()
        };
        let pass = if cfg.password.is_empty() && user == "anonymous" {
            "liersync@local"
        } else {
            cfg.password.as_str()
        };

        let (ucode, umsg) = sess.command(&format!("USER {user}")).await?;
        if ucode == 331 {
            let (pcode, pmsg) = sess.command(&format!("PASS {pass}")).await?;
            if pcode / 100 != 2 {
                return Err(LierError::Protocol(format!(
                    "FTP auth failed ({pcode}): {pmsg}"
                )));
            }
        } else if ucode / 100 != 2 {
            return Err(LierError::Protocol(format!(
                "FTP USER rejected ({ucode}): {umsg}"
            )));
        }

        let (tcode, tmsg) = sess.command("TYPE I").await?;
        if tcode / 100 != 2 {
            return Err(LierError::Protocol(format!(
                "FTP TYPE I failed ({tcode}): {tmsg}"
            )));
        }
        // Enable UTF-8 on servers that require it; ignore 500/502 if unsupported.
        let _ = sess.command("OPTS UTF8 ON").await;

        Ok(sess)
    }

    async fn read_response(&mut self) -> Result<(u16, String)> {
        let mut first_line = String::new();
        let n = timeout(FTP_IO_TIMEOUT, self.reader.read_line(&mut first_line))
            .await
            .map_err(|_| LierError::Protocol("FTP response timeout".into()))??;
        if n == 0 {
            return Err(LierError::Protocol(
                "FTP server closed control connection".into(),
            ));
        }

        let trimmed = first_line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.len() < 3 || !trimmed[..3].chars().all(|c| c.is_ascii_digit()) {
            return Err(LierError::Protocol(format!(
                "Invalid FTP response: {trimmed}"
            )));
        }
        let code: u16 = trimmed[..3].parse().unwrap_or(0);
        let mut full = trimmed.to_string();

        if trimmed.as_bytes().get(3) == Some(&b'-') {
            let end_prefix = format!("{code:03} ");
            loop {
                let mut line = String::new();
                let m = timeout(FTP_IO_TIMEOUT, self.reader.read_line(&mut line))
                    .await
                    .map_err(|_| LierError::Protocol("FTP multiline response timeout".into()))??;
                if m == 0 {
                    break;
                }
                let t = line.trim_end_matches(&['\r', '\n'][..]);
                full.push('\n');
                full.push_str(t);
                if t.starts_with(&end_prefix) {
                    break;
                }
            }
        }
        Ok((code, full))
    }

    async fn command(&mut self, cmd: &str) -> Result<(u16, String)> {
        let line = format!("{cmd}\r\n");
        timeout(
            FTP_IO_TIMEOUT,
            self.reader.get_mut().write_all(line.as_bytes()),
        )
        .await
        .map_err(|_| LierError::Protocol("FTP write command timeout".into()))??;
        timeout(FTP_IO_TIMEOUT, self.reader.get_mut().flush())
            .await
            .map_err(|_| LierError::Protocol("FTP flush command timeout".into()))??;
        self.read_response().await
    }

    async fn open_data_stream(&mut self) -> Result<TcpStream> {
        // Prefer EPSV so IPv6 & NATed IPv4 hosts work seamlessly.
        let (ecode, emsg) = self.command("EPSV").await?;
        let data_port = if ecode == 229 {
            parse_epsv_port(&emsg)
        } else {
            None
        };

        let port = match data_port {
            Some(p) => p,
            None => {
                let (pcode, pmsg) = self.command("PASV").await?;
                if pcode != 227 {
                    return Err(LierError::Protocol(format!(
                        "FTP PASV failed ({pcode}): {pmsg}"
                    )));
                }
                parse_pasv_port(&pmsg)
                    .ok_or_else(|| LierError::Protocol(format!("Malformed PASV reply: {pmsg}")))?
            }
        };

        let addr = format!("{}:{port}", self.host);
        let dstream = timeout(FTP_IO_TIMEOUT, TcpStream::connect(&addr))
            .await
            .map_err(|_| LierError::Protocol(format!("FTP data connect timeout: {addr}")))??;
        tune_tcp_stream(&dstream);
        Ok(dstream)
    }

    async fn list_dir(&mut self, dir_path: &str) -> Result<Vec<FtpDirEntry>> {
        let mut data = self.open_data_stream().await?;
        let (mut code, _) = self.command(&format!("MLSD {dir_path}")).await?;
        let mut used_mlsd = true;

        if code / 100 != 1 {
            drop(data);
            // Retry via CWD + MLSD (some mobile FTP servers only support MLSD on cwd without arg)
            let (ccode, _) = self.command(&format!("CWD {dir_path}")).await?;
            let mut mlsd_cwd_stream = None;
            if ccode / 100 == 2 {
                let s = self.open_data_stream().await?;
                let (mcode, _) = self.command("MLSD").await?;
                code = mcode;
                if code / 100 == 1 {
                    mlsd_cwd_stream = Some(s);
                } else {
                    drop(s);
                }
            }
            if let Some(s) = mlsd_cwd_stream {
                data = s;
            } else {
                used_mlsd = false;
                data = self.open_data_stream().await?;
                let (lcode, lmsg) = if ccode / 100 == 2 {
                    self.command("LIST").await?
                } else {
                    self.command(&format!("LIST {dir_path}")).await?
                };
                if lcode / 100 != 1 {
                    return Err(LierError::Protocol(format!(
                        "FTP LIST failed for '{dir_path}' ({lcode}): {lmsg}"
                    )));
                }
            }
        }

        let mut raw = Vec::new();
        timeout(FTP_IO_TIMEOUT, data.read_to_end(&mut raw))
            .await
            .map_err(|_| LierError::Protocol("FTP read directory listing timeout".into()))??;
        drop(data);

        let (done_code, done_msg) = self.read_response().await?;
        if done_code / 100 != 2 {
            return Err(LierError::Protocol(format!(
                "FTP listing transfer failed ({done_code}): {done_msg}"
            )));
        }

        let text = String::from_utf8_lossy(&raw);
        let entries = if used_mlsd {
            parse_mlsd_listing(&text)
        } else {
            parse_list_listing(&text)
        };
        Ok(entries)
    }

    async fn download_bytes(&mut self, remote_file: &str) -> Result<Vec<u8>> {
        let mut data = self.open_data_stream().await?;
        let (code, msg) = self.command(&format!("RETR {remote_file}")).await?;
        if code / 100 != 1 {
            return Err(LierError::Protocol(format!(
                "FTP RETR failed for '{remote_file}' ({code}): {msg}"
            )));
        }
        let mut out = Vec::new();
        timeout(FTP_IO_TIMEOUT, data.read_to_end(&mut out))
            .await
            .map_err(|_| LierError::Protocol("FTP RETR stream timeout".into()))??;
        drop(data);
        let (dcode, dmsg) = self.read_response().await?;
        if dcode / 100 != 2 {
            return Err(LierError::Protocol(format!(
                "FTP RETR end error ({dcode}): {dmsg}"
            )));
        }
        Ok(out)
    }

    async fn fetch_mtime(&mut self, remote_file: &str) -> i64 {
        if let Ok((213, msg)) = self.command(&format!("MDTM {remote_file}")).await {
            let ts = msg.split_once(' ').map(|(_, rest)| rest).unwrap_or("");
            return parse_mlsd_timestamp(ts);
        }
        0
    }

    async fn download_to_file(
        &mut self,
        remote_file: &str,
        local_dest: &Path,
        expected_remote: Option<(u64, i64)>,
        control: &TransferControl,
    ) -> Result<()> {
        control.check_or_wait().await?;
        if let Some(parent) = local_dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = temp_part_path(local_dest);
        let meta_path = part_meta_path(&tmp);
        global_echo_guard().record_write(&tmp);
        global_echo_guard().record_write(local_dest);

        let existing_len = fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
        let can_resume = existing_len > 0
            && expected_remote.is_some_and(|(sz, mt)| {
                sz > 0
                    && existing_len < sz
                    && fs::read_to_string(&meta_path)
                        .map(|s| s.trim() == format!("{sz}:{mt}"))
                        .unwrap_or(false)
            });

        let mut data = self.open_data_stream().await?;
        let mut resumed = false;
        if can_resume && let Ok((350, _)) = self.command(&format!("REST {existing_len}")).await {
            resumed = true;
        }
        let (code, msg) = self.command(&format!("RETR {remote_file}")).await?;
        if code / 100 != 1 {
            return Err(LierError::Protocol(format!(
                "FTP RETR failed for '{remote_file}' ({code}): {msg}"
            )));
        }
        if let Some((sz, mt)) = expected_remote {
            let _ = fs::write(&meta_path, format!("{sz}:{mt}"));
        }
        {
            let file = if resumed {
                let mut f = fs::OpenOptions::new()
                    .create(true)
                    .read(true)
                    .write(true)
                    .open(&tmp)?;
                f.seek(SeekFrom::Start(existing_len))?;
                f
            } else {
                File::create(&tmp)?
            };
            let mut out = BufWriter::with_capacity(FTP_CHUNK_BYTES, file);
            let mut buf = vec![0u8; FTP_CHUNK_BYTES];
            loop {
                control.check_or_wait().await?;
                let n = timeout(FTP_IO_TIMEOUT, data.read(&mut buf))
                    .await
                    .map_err(|_| LierError::Protocol("FTP file download chunk timeout".into()))??;
                if n == 0 {
                    break;
                }
                global_echo_guard().record_write(&tmp);
                out.write_all(&buf[..n])?;
            }
            out.flush()?;
        }
        drop(data);

        let (dcode, dmsg) = self.read_response().await?;
        if dcode / 100 != 2 {
            // Preserve partial file on transient 4xx abort so resume works; remove on permanent 5xx
            if dcode >= 500 {
                let _ = fs::remove_file(&tmp);
                let _ = fs::remove_file(&meta_path);
            }
            return Err(LierError::Protocol(format!(
                "FTP RETR end error ({dcode}): {dmsg}"
            )));
        }
        let _ = fs::remove_file(&meta_path);
        let mut remote_mtime = expected_remote.map(|(_, mt)| mt).unwrap_or(0);
        if remote_mtime <= 0 {
            remote_mtime = self.fetch_mtime(remote_file).await;
        }
        promote_part_file(&tmp, local_dest, remote_mtime)?;
        Ok(())
    }

    async fn ensure_remote_dir(&mut self, dir: &str, cache: &mut HashSet<String>) -> Result<()> {
        let trimmed = dir.trim_matches('/');
        if trimmed.is_empty() {
            return Ok(());
        }
        let mut accum = String::new();
        for seg in trimmed.split('/') {
            if seg.is_empty() {
                continue;
            }
            accum.push('/');
            accum.push_str(seg);
            if cache.contains(&accum) {
                continue;
            }
            let _ = self.command(&format!("MKD {accum}")).await?;
            cache.insert(accum.clone());
        }
        Ok(())
    }

    async fn upload_from_file(
        &mut self,
        remote_file: &str,
        local_src: &Path,
        dir_cache: &mut HashSet<String>,
        control: &TransferControl,
    ) -> Result<()> {
        control.check_or_wait().await?;
        if let Some((parent, _)) = remote_file.rsplit_once('/')
            && !parent.is_empty()
        {
            self.ensure_remote_dir(parent, dir_cache).await?;
        }

        let mut data = self.open_data_stream().await?;
        let (code, msg) = self.command(&format!("STOR {remote_file}")).await?;
        if code / 100 != 1 {
            return Err(LierError::Protocol(format!(
                "FTP STOR failed for '{remote_file}' ({code}): {msg}"
            )));
        }

        let mut file = File::open(local_src)?;
        let mut buf = vec![0u8; FTP_CHUNK_BYTES];
        loop {
            control.check_or_wait().await?;
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            timeout(FTP_IO_TIMEOUT, data.write_all(&buf[..n]))
                .await
                .map_err(|_| LierError::Protocol("FTP upload chunk timeout".into()))??;
        }
        timeout(FTP_IO_TIMEOUT, data.flush())
            .await
            .map_err(|_| LierError::Protocol("FTP upload flush timeout".into()))??;
        drop(data);

        let (dcode, dmsg) = self.read_response().await?;
        if dcode / 100 != 2 {
            return Err(LierError::Protocol(format!(
                "FTP STOR end error ({dcode}): {dmsg}"
            )));
        }
        // Best-effort preserve source mtime on remote FTP server via MFMT
        let local_mtime = get_file_mtime(local_src);
        if local_mtime > 0
            && let Some(dt) = DateTime::<Utc>::from_timestamp(local_mtime, 0)
        {
            let ts = dt.format("%Y%m%d%H%M%S").to_string();
            let _ = self.command(&format!("MFMT {ts} {remote_file}")).await;
        }
        Ok(())
    }

    async fn delete_file(&mut self, remote_file: &str) -> Result<()> {
        let (code, msg) = self.command(&format!("DELE {remote_file}")).await?;
        if code / 100 != 2 {
            return Err(LierError::Protocol(format!(
                "FTP DELE failed for '{remote_file}' ({code}): {msg}"
            )));
        }
        Ok(())
    }

    async fn rename_remote_file(
        &mut self,
        from_file: &str,
        to_file: &str,
        dir_cache: &mut HashSet<String>,
    ) -> Result<bool> {
        if let Some((parent, _)) = to_file.rsplit_once('/')
            && !parent.is_empty()
        {
            self.ensure_remote_dir(parent, dir_cache).await?;
        }
        let (c1, _) = self.command(&format!("RNFR {from_file}")).await?;
        if c1 / 100 != 3 {
            return Ok(false);
        }
        let (c2, _) = self.command(&format!("RNTO {to_file}")).await?;
        Ok(c2 / 100 == 2)
    }

    async fn quit(mut self) {
        let _ = self.command("QUIT").await;
    }
}

fn normalize_ftp_root(raw: &str) -> String {
    let s = raw.trim().replace('\\', "/");
    let trimmed = s.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

fn join_ftp_path(root: &str, rel: &str) -> String {
    let base = normalize_ftp_root(root);
    let clean_rel = rel.trim_start_matches('/').replace('\\', "/");
    if base == "/" {
        format!("/{clean_rel}")
    } else if clean_rel.is_empty() {
        base
    } else {
        format!("{base}/{clean_rel}")
    }
}

async fn scan_ftp_recursive(
    sess: &mut FtpSession,
    remote_root: &str,
    compute_hash: bool,
) -> Result<(String, BTreeMap<String, FolderFileInfo>)> {
    let root = normalize_ftp_root(remote_root);
    let mut files = BTreeMap::new();
    let mut stack = vec![(root, String::new())];
    let mut visited = HashSet::new();

    while let Some((abs_dir, rel_prefix)) = stack.pop() {
        if !visited.insert(abs_dir.clone()) {
            continue;
        }
        let entries = match sess.list_dir(&abs_dir).await {
            Ok(list) => list,
            Err(_) if abs_dir == normalize_ftp_root(remote_root) => {
                // Treat missing root as empty so initial push to new FTP folder succeeds.
                return Ok((hash_bytes(b"empty"), files));
            }
            Err(e) => return Err(e),
        };

        for entry in entries {
            if entry.name == "." || entry.name == ".." || is_internal_sync_artifact(&entry.name) {
                continue;
            }
            let rel = if rel_prefix.is_empty() {
                entry.name.clone()
            } else {
                format!("{rel_prefix}/{}", entry.name)
            };
            let abs = join_ftp_path(&abs_dir, &entry.name);
            if entry.is_dir {
                stack.push((abs, rel));
            } else {
                let file_hash = if compute_hash {
                    let bytes = sess.download_bytes(&abs).await?;
                    Some(hash_bytes(&bytes))
                } else {
                    None
                };
                files.insert(
                    rel.clone(),
                    FolderFileInfo {
                        rel_path: rel,
                        size: entry.size,
                        mtime: entry.mtime,
                        file_hash,
                    },
                );
            }
        }
    }

    let mut hasher = Sha256::new();
    for (rel, info) in &files {
        hasher.update(rel.as_bytes());
        hasher.update(info.size.to_le_bytes());
        hasher.update(info.mtime.to_le_bytes());
    }
    let root_hash = hex_encode(&hasher.finalize());
    Ok((root_hash, files))
}

fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Compare a local directory against a remote FTP folder.
pub async fn compare_folders_ftp(
    local_dir: &Path,
    ftp: &FtpTargetConfig,
    compute_hash: bool,
    preset: SyncPreset,
) -> Result<ComparisonResult> {
    let (left_hash, mut left_files) = scan_folder(local_dir, compute_hash)?;
    let mut sess = FtpSession::connect(ftp).await?;
    let scan_res = scan_ftp_recursive(&mut sess, &ftp.remote_dir, compute_hash).await;
    let Ok((right_hash, mut right_files)) = scan_res else {
        sess.quit().await;
        return scan_res.map(|_| unreachable!());
    };

    if !compute_hash {
        let (l_cands, r_cands) = find_size_matched_candidate_paths(&left_files, &right_files);
        for rel in l_cands {
            if let Ok(full) = safe_join_rel(local_dir, &rel)
                && let Ok(h) = hash_file(&full)
                && let Some(info) = left_files.get_mut(&rel)
            {
                info.file_hash = Some(h);
            }
        }
        for rel in r_cands {
            let abs = join_ftp_path(&ftp.remote_dir, &rel);
            if let Ok(bytes) = sess.download_bytes(&abs).await
                && let Some(info) = right_files.get_mut(&rel)
            {
                info.file_hash = Some(hash_bytes(&bytes));
            }
        }
    }
    sess.quit().await;

    let remote_label = format!(
        "ftp://{}:{}{}",
        ftp.host.trim(),
        ftp.port,
        normalize_ftp_root(&ftp.remote_dir)
    );
    Ok(compare_folders(
        &local_dir.display().to_string(),
        &left_hash,
        &left_files,
        &remote_label,
        &right_hash,
        &right_files,
        preset,
    ))
}

/// Execute planned folder sync actions between a local directory and an FTP folder.
pub async fn execute_sync_ftp<F>(
    local_dir: &Path,
    ftp: &FtpTargetConfig,
    items: &[ComparisonItem],
    control: &TransferControl,
    on_progress: F,
) -> Result<FolderSyncReport>
where
    F: FnMut(FolderSyncProgress),
{
    execute_sync_ftp_tracked(local_dir, ftp, items, control, on_progress, |_| {}).await
}

/// Execute planned FTP folder sync actions while reporting each completed relative path for checkpointing.
pub async fn execute_sync_ftp_tracked<F, D>(
    local_dir: &Path,
    ftp: &FtpTargetConfig,
    items: &[ComparisonItem],
    control: &TransferControl,
    mut on_progress: F,
    mut on_item_done: D,
) -> Result<FolderSyncReport>
where
    F: FnMut(FolderSyncProgress),
    D: FnMut(&str),
{
    control.check_or_wait().await?;
    let actionable: Vec<&ComparisonItem> = items
        .iter()
        .filter(|i| i.action != SyncAction::Skip)
        .collect();
    let total_items = actionable.len();
    let total_bytes: u64 = actionable
        .iter()
        .map(|i| {
            i.left
                .as_ref()
                .map(|f| f.size)
                .or_else(|| i.right.as_ref().map(|f| f.size))
                .unwrap_or(0)
        })
        .sum();

    let mut report = FolderSyncReport {
        skipped: items.len().saturating_sub(total_items),
        ..Default::default()
    };
    if actionable.is_empty() {
        return Ok(report);
    }

    let mut sess = FtpSession::connect(ftp).await?;
    let mut dir_cache = HashSet::new();
    let mut done_items = 0usize;
    let mut bytes_done = 0u64;

    let mut meta_items = Vec::new();
    let mut transfer_items = Vec::new();
    for item in actionable {
        match resolve_effective_action(item) {
            SyncAction::DeleteLeft | SyncAction::DeleteRight | SyncAction::MoveRight => {
                meta_items.push(item.clone());
            }
            SyncAction::CopyLeftToRight | SyncAction::CopyRightToLeft | SyncAction::KeepBoth => {
                transfer_items.push(item.clone());
            }
            SyncAction::Skip | SyncAction::KeepNewer => {}
        }
    }

    // Phase A: metadata operations (deletes & moves) run first sequentially to avoid races
    for item in &meta_items {
        control.check_or_wait().await?;
        let eff = resolve_effective_action(item);
        on_progress(FolderSyncProgress {
            done_items,
            total_items,
            current_path: item.rel_path.clone(),
            bytes_done,
            total_bytes,
        });

        let remote_file = join_ftp_path(&ftp.remote_dir, &item.rel_path);
        match eff {
            SyncAction::DeleteLeft => {
                let local_path = safe_join_rel(local_dir, &item.rel_path)?;
                global_echo_guard().record_write(&local_path);
                if local_path.exists() {
                    fs::remove_file(&local_path)?;
                    report.deleted_left += 1;
                }
                on_item_done(&item.rel_path);
            }
            SyncAction::DeleteRight => {
                sess.delete_file(&remote_file).await?;
                report.deleted_right += 1;
                on_item_done(&item.rel_path);
            }
            SyncAction::MoveRight => {
                let mut moved = false;
                if let Some(ref legacy_rel) = item.legacy_right_path {
                    let legacy_remote = join_ftp_path(&ftp.remote_dir, legacy_rel);
                    if sess
                        .rename_remote_file(&legacy_remote, &remote_file, &mut dir_cache)
                        .await
                        .unwrap_or(false)
                    {
                        report.moved_right += 1;
                        moved = true;
                    }
                }
                if !moved {
                    let local_path = safe_join_rel(local_dir, &item.rel_path)?;
                    if local_path.is_file() {
                        sess.upload_from_file(&remote_file, &local_path, &mut dir_cache, control)
                            .await?;
                        if let Some(ref legacy_rel) = item.legacy_right_path {
                            let legacy_remote = join_ftp_path(&ftp.remote_dir, legacy_rel);
                            let _ = sess.delete_file(&legacy_remote).await;
                        }
                        bytes_done += item.left.as_ref().map(|f| f.size).unwrap_or(0);
                        report.moved_right += 1;
                    }
                }
                on_item_done(&item.rel_path);
            }
            _ => {}
        }
        done_items += 1;
    }

    // Phase B: parallel FTP file transfers (primary + optional 2nd worker if server accepts)
    if !transfer_items.is_empty() {
        let mut sessions = vec![sess];
        if transfer_items.len() >= 3
            && let Ok(extra) = FtpSession::connect(ftp).await
        {
            sessions.push(extra);
        }

        let queue = Arc::new(AsyncMutex::new(VecDeque::from(transfer_items)));
        let abort_flag = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = mpsc::unbounded_channel::<Result<(String, u64, u8)>>();
        let mut join_set = JoinSet::new();
        let remote_root = ftp.remote_dir.clone();
        let local_root = local_dir.to_path_buf();

        for (w_idx, mut wsess) in sessions.into_iter().enumerate() {
            let mut w_dir_cache = if w_idx == 0 {
                std::mem::take(&mut dir_cache)
            } else {
                HashSet::new()
            };
            let q = Arc::clone(&queue);
            let abort = Arc::clone(&abort_flag);
            let tx_w = tx.clone();
            let ctrl_w = control.clone();
            let lroot = local_root.clone();
            let rroot = remote_root.clone();
            join_set.spawn(async move {
                loop {
                    if abort.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Err(e) = ctrl_w.check_or_wait().await {
                        let _ = tx_w.send(Err(e));
                        break;
                    }
                    let next_item = { q.lock().await.pop_front() };
                    let Some(item) = next_item else {
                        break;
                    };
                    let remote_file = join_ftp_path(&rroot, &item.rel_path);
                    let eff = resolve_effective_action(&item);
                    let step = async {
                        let mut kind = 0u8;
                        let mut transferred = 0u64;
                        match eff {
                            SyncAction::CopyLeftToRight => {
                                let local_path = safe_join_rel(&lroot, &item.rel_path)?;
                                if local_path.is_file() {
                                    wsess
                                        .upload_from_file(
                                            &remote_file,
                                            &local_path,
                                            &mut w_dir_cache,
                                            &ctrl_w,
                                        )
                                        .await?;
                                    transferred = item.left.as_ref().map(|f| f.size).unwrap_or(0);
                                    kind = 1;
                                }
                            }
                            SyncAction::CopyRightToLeft => {
                                let local_path = safe_join_rel(&lroot, &item.rel_path)?;
                                let expected_remote =
                                    item.right.as_ref().map(|f| (f.size, f.mtime));
                                wsess
                                    .download_to_file(
                                        &remote_file,
                                        &local_path,
                                        expected_remote,
                                        &ctrl_w,
                                    )
                                    .await?;
                                transferred = item.right.as_ref().map(|f| f.size).unwrap_or(0);
                                kind = 2;
                            }
                            SyncAction::KeepBoth => {
                                let local_path = safe_join_rel(&lroot, &item.rel_path)?;
                                if local_path.exists()
                                    && let Some(conflict_path) = create_conflict_copy(&local_path)?
                                {
                                    global_echo_guard().record_write(&conflict_path);
                                    let conflict_rel = conflict_path
                                        .strip_prefix(&lroot)
                                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                                        .unwrap_or_else(|_| item.rel_path.clone());
                                    let conflict_remote = join_ftp_path(&rroot, &conflict_rel);
                                    wsess
                                        .upload_from_file(
                                            &conflict_remote,
                                            &conflict_path,
                                            &mut w_dir_cache,
                                            &ctrl_w,
                                        )
                                        .await?;
                                }
                                let expected_remote =
                                    item.right.as_ref().map(|f| (f.size, f.mtime));
                                wsess
                                    .download_to_file(
                                        &remote_file,
                                        &local_path,
                                        expected_remote,
                                        &ctrl_w,
                                    )
                                    .await?;
                                transferred = item.right.as_ref().map(|f| f.size).unwrap_or(0);
                                kind = 3;
                            }
                            _ => {}
                        }
                        Ok::<(String, u64, u8), LierError>((item.rel_path, transferred, kind))
                    }
                    .await;
                    let is_err = step.is_err();
                    let _ = tx_w.send(step);
                    if is_err {
                        break;
                    }
                }
                wsess.quit().await;
            });
        }
        drop(tx);

        let mut first_err: Option<LierError> = None;
        while let Some(msg) = rx.recv().await {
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
                    abort_flag.store(true, Ordering::Relaxed);
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        while join_set.join_next().await.is_some() {}
        if let Some(err) = first_err {
            return Err(err);
        }
    } else {
        sess.quit().await;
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

/// Upload queued files and folders to an FTP target directory with pause/cancel and progress telemetry.
pub async fn send_quick_ftp_controlled<F>(
    ftp: &FtpTargetConfig,
    paths: &[PathBuf],
    control: &TransferControl,
    mut on_progress: F,
) -> Result<usize>
where
    F: FnMut(TransferProgress),
{
    control.check_or_wait().await?;
    let items = expand_paths_for_send(paths)?;
    if items.is_empty() {
        return Ok(0);
    }
    let total_files = items.len();
    let total_bytes: u64 = items.iter().map(|i| i.size).sum();

    let mut sess = FtpSession::connect(ftp).await?;
    let mut dir_cache = HashSet::new();
    sess.ensure_remote_dir(&normalize_ftp_root(&ftp.remote_dir), &mut dir_cache)
        .await?;

    let mut sent_bytes_all = 0u64;
    let res: Result<usize> = async {
        for (idx, item) in items.iter().enumerate() {
            control.check_or_wait().await?;
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: 0,
                file_total_bytes: item.size,
                total_sent_bytes: sent_bytes_all,
                total_bytes,
                rel_path: item.rel_path.clone(),
            });
            let remote_file = join_ftp_path(&ftp.remote_dir, &item.rel_path);
            sess.upload_from_file(&remote_file, &item.abs_path, &mut dir_cache, control)
                .await?;
            sent_bytes_all += item.size;
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: item.size,
                file_total_bytes: item.size,
                total_sent_bytes: sent_bytes_all,
                total_bytes,
                rel_path: item.rel_path.clone(),
            });
        }
        Ok(total_files)
    }
    .await;

    sess.quit().await;
    res
}

/// Download all files from an FTP directory into `receive_dir` with progress and resume support.
pub async fn pull_quick_ftp_controlled<F>(
    ftp: &FtpTargetConfig,
    receive_dir: &Path,
    control: &TransferControl,
    mut on_progress: F,
) -> Result<Vec<(String, PathBuf, u64)>>
where
    F: FnMut(TransferProgress),
{
    control.check_or_wait().await?;
    fs::create_dir_all(receive_dir)?;
    let mut sess = FtpSession::connect(ftp).await?;
    let scan_res = scan_ftp_recursive(&mut sess, &ftp.remote_dir, false).await;
    let Ok((_, files)) = scan_res else {
        sess.quit().await;
        return scan_res.map(|_| unreachable!());
    };
    if files.is_empty() {
        sess.quit().await;
        return Ok(Vec::new());
    }

    let total_files = files.len();
    let total_bytes: u64 = files.values().map(|f| f.size).sum();
    let mut done_bytes = 0u64;
    let mut pulled = Vec::with_capacity(total_files);

    let res: Result<Vec<(String, PathBuf, u64)>> = async {
        for (idx, (rel, info)) in files.iter().enumerate() {
            control.check_or_wait().await?;
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: 0,
                file_total_bytes: info.size,
                total_sent_bytes: done_bytes,
                total_bytes,
                rel_path: rel.clone(),
            });
            let remote_file = join_ftp_path(&ftp.remote_dir, rel);
            let candidate = safe_join_rel(receive_dir, rel)?;
            let dest = unique_quick_dest(&candidate);
            sess.download_to_file(&remote_file, &dest, Some((info.size, info.mtime)), control)
                .await?;
            done_bytes += info.size;
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: info.size,
                file_total_bytes: info.size,
                total_sent_bytes: done_bytes,
                total_bytes,
                rel_path: rel.clone(),
            });
            pulled.push((rel.clone(), dest, info.size));
        }
        Ok(pulled)
    }
    .await;

    sess.quit().await;
    res
}

/// Move extra/old files on an FTP server into `.liersync-archive/<stamp>/` instead of deleting them.
pub async fn archive_ftp_files(
    ftp: &FtpTargetConfig,
    rel_paths: &[String],
    archive_stamp: &str,
) -> Result<usize> {
    if rel_paths.is_empty() {
        return Ok(0);
    }
    let mut sess = FtpSession::connect(ftp).await?;
    let mut dir_cache = HashSet::new();
    let mut moved = 0usize;
    for rel in rel_paths {
        let from_file = join_ftp_path(&ftp.remote_dir, rel);
        let archive_rel = format!(".liersync-archive/{archive_stamp}/{rel}");
        let to_file = join_ftp_path(&ftp.remote_dir, &archive_rel);
        if sess
            .rename_remote_file(&from_file, &to_file, &mut dir_cache)
            .await
            .unwrap_or(false)
        {
            moved += 1;
        }
    }
    sess.quit().await;
    Ok(moved)
}

fn unique_quick_dest(candidate: &Path) -> PathBuf {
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

fn parse_epsv_port(reply: &str) -> Option<u16> {
    let start = reply.find("|||")? + 3;
    let rest = &reply[start..];
    let end = rest.find('|')?;
    rest[..end].parse::<u16>().ok()
}

fn parse_pasv_port(reply: &str) -> Option<u16> {
    let start = reply.find('(')? + 1;
    let end = reply[start..].find(')')? + start;
    let nums: Vec<u16> = reply[start..end]
        .split(',')
        .filter_map(|s| s.trim().parse::<u16>().ok())
        .collect();
    if nums.len() >= 6 {
        Some((nums[4] << 8) | nums[5])
    } else {
        None
    }
}

fn parse_mlsd_timestamp(raw: &str) -> i64 {
    let digits: String = raw.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() < 14 {
        return 0;
    }
    let y = digits[0..4].parse::<i32>().ok();
    let m = digits[4..6].parse::<u32>().ok();
    let d = digits[6..8].parse::<u32>().ok();
    let hh = digits[8..10].parse::<u32>().ok();
    let mm = digits[10..12].parse::<u32>().ok();
    let ss = digits[12..14].parse::<u32>().ok();
    if let (Some(y), Some(m), Some(d), Some(hh), Some(mm), Some(ss)) = (y, m, d, hh, mm, ss)
        && let (Some(date), Some(time)) = (
            NaiveDate::from_ymd_opt(y, m, d),
            NaiveTime::from_hms_opt(hh, mm, ss),
        )
    {
        return NaiveDateTime::new(date, time).and_utc().timestamp();
    }
    0
}

pub fn parse_mlsd_listing(raw: &str) -> Vec<FtpDirEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim_end_matches(&['\r', '\n'][..]);
        if line.is_empty() {
            continue;
        }
        let Some((facts_str, name_part)) = line.split_once(' ') else {
            continue;
        };
        let name = name_part.trim().to_string();
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        let mut is_dir = false;
        let mut is_special = false;
        let mut size = 0u64;
        let mut mtime = 0i64;

        for fact in facts_str.split(';') {
            if let Some((k, v)) = fact.split_once('=') {
                let kl = k.trim().to_ascii_lowercase();
                let vl = v.trim();
                match kl.as_str() {
                    "type" => match vl.to_ascii_lowercase().as_str() {
                        "dir" => is_dir = true,
                        "cdir" | "pdir" => is_special = true,
                        _ => {}
                    },
                    "size" | "sizd" => {
                        size = vl.parse::<u64>().unwrap_or(0);
                    }
                    "modify" => {
                        mtime = parse_mlsd_timestamp(vl);
                    }
                    _ => {}
                }
            }
        }
        if is_special {
            continue;
        }
        out.push(FtpDirEntry {
            name,
            is_dir,
            size,
            mtime,
        });
    }
    out
}

pub fn parse_list_listing(raw: &str) -> Vec<FtpDirEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("total ") {
            continue;
        }
        // Standard Unix `ls -l`: perms links owner group size mon day year/time name
        if line.starts_with('d') || line.starts_with('-') || line.starts_with('l') {
            let mut parts = line.split_whitespace();
            let perms = parts.next().unwrap_or("");
            let is_dir = perms.starts_with('d');
            let _links = parts.next();
            let _owner = parts.next();
            let _group = parts.next();
            let size = parts
                .next()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let _mon = parts.next();
            let _day = parts.next();
            let _time_or_yr = parts.next();
            let remainder: Vec<&str> = parts.collect();
            if remainder.is_empty() {
                continue;
            }
            let mut name = remainder.join(" ");
            if perms.starts_with('l')
                && let Some((src, _)) = name.split_once(" -> ")
            {
                name = src.to_string();
            }
            if name == "." || name == ".." {
                continue;
            }
            out.push(FtpDirEntry {
                name,
                is_dir,
                size,
                mtime: 0,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn mlsd_and_unix_list_parsers_work() {
        let mlsd = "type=cdir;modify=20260101120000; .\r\n\
                    type=dir;modify=20260201100000; Docs\r\n\
                    type=file;size=42;modify=20260201123045; hello world.txt\r\n";
        let entries = parse_mlsd_listing(mlsd);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_dir);
        assert_eq!(entries[0].name, "Docs");
        assert!(!entries[1].is_dir);
        assert_eq!(entries[1].name, "hello world.txt");
        assert_eq!(entries[1].size, 42);
        assert!(entries[1].mtime > 0);

        let unix = "total 8\r\ndrwxr-xr-x 2 user group 4096 Feb 1 10:00 Sub\r\n-rw-r--r-- 1 user group 123 Feb 1 10:01 report.pdf\r\n";
        let uentries = parse_list_listing(unix);
        assert_eq!(uentries.len(), 2);
        assert!(uentries[0].is_dir);
        assert_eq!(uentries[1].name, "report.pdf");
        assert_eq!(uentries[1].size, 123);
    }

    #[tokio::test]
    async fn ftp_compare_and_sync_end_to_end() {
        let base = std::env::temp_dir().join(format!("liersync_ftp_{}", uuid::Uuid::new_v4()));
        let ftp_root = base.join("ftp_root");
        let local_root = base.join("local");
        fs::create_dir_all(ftp_root.join("sub")).unwrap();
        fs::create_dir_all(&local_root).unwrap();

        fs::write(ftp_root.join("sub/from_phone.txt"), b"from-ftp-server").unwrap();
        fs::write(ftp_root.join("same.txt"), b"same-content").unwrap();
        fs::write(ftp_root.join("remove_me.txt"), b"stale").unwrap();
        fs::write(local_root.join("same.txt"), b"same-content").unwrap();
        fs::write(local_root.join("from_pc.txt"), b"push-to-ftp").unwrap();

        // Start a minimal in-memory-root loopback FTP server backed by `ftp_root`
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv_root = ftp_root.clone();

        let server_task = tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    break;
                };
                let root = srv_root.clone();
                tokio::spawn(async move {
                    let mut reader = BufReader::new(sock);
                    let _ = reader
                        .get_mut()
                        .write_all(b"220 LierSyncMockFTP ready\r\n")
                        .await;
                    let mut pending_data: Option<TcpListener> = None;
                    let mut line = String::new();
                    while reader.read_line(&mut line).await.unwrap_or(0) > 0 {
                        let cmd_line = line.trim_end_matches(&['\r', '\n'][..]).to_string();
                        line.clear();
                        let (verb, arg) = cmd_line
                            .split_once(' ')
                            .map(|(v, a)| (v.to_ascii_uppercase(), a.trim().to_string()))
                            .unwrap_or_else(|| (cmd_line.to_ascii_uppercase(), String::new()));

                        match verb.as_str() {
                            "USER" => {
                                let _ = reader
                                    .get_mut()
                                    .write_all(b"331 Password required\r\n")
                                    .await;
                            }
                            "PASS" | "TYPE" | "OPTS" => {
                                let _ = reader.get_mut().write_all(b"200 OK\r\n").await;
                            }
                            "EPSV" => {
                                let dl = TcpListener::bind("127.0.0.1:0").await.unwrap();
                                let dport = dl.local_addr().unwrap().port();
                                pending_data = Some(dl);
                                let resp =
                                    format!("229 Entering Extended Passive Mode (|||{dport}|)\r\n");
                                let _ = reader.get_mut().write_all(resp.as_bytes()).await;
                            }
                            "MLSD" => {
                                let dl = pending_data.take().unwrap();
                                let _ = reader.get_mut().write_all(b"150 Opening MLSD\r\n").await;
                                let (mut dstream, _) = dl.accept().await.unwrap();
                                let rel = arg.trim_start_matches('/');
                                let target = if rel.is_empty() {
                                    root.clone()
                                } else {
                                    root.join(rel)
                                };
                                let mut out = String::new();
                                if let Ok(rd) = fs::read_dir(&target) {
                                    for ent in rd.flatten() {
                                        let meta = ent.metadata().unwrap();
                                        let name = ent.file_name().to_string_lossy().to_string();
                                        if meta.is_dir() {
                                            out.push_str(&format!(
                                                "type=dir;modify=20260201120000; {name}\r\n"
                                            ));
                                        } else {
                                            out.push_str(&format!(
                                                "type=file;size={};modify=20260201120000; {name}\r\n",
                                                meta.len()
                                            ));
                                        }
                                    }
                                }
                                let _ = dstream.write_all(out.as_bytes()).await;
                                drop(dstream);
                                let _ = reader
                                    .get_mut()
                                    .write_all(b"226 Transfer complete\r\n")
                                    .await;
                            }
                            "MKD" => {
                                let rel = arg.trim_start_matches('/');
                                let _ = fs::create_dir_all(root.join(rel));
                                let _ = reader.get_mut().write_all(b"257 Created\r\n").await;
                            }
                            "RETR" => {
                                let dl = pending_data.take().unwrap();
                                let rel = arg.trim_start_matches('/');
                                let data = fs::read(root.join(rel)).unwrap();
                                let _ = reader.get_mut().write_all(b"150 Opening binary\r\n").await;
                                let (mut dstream, _) = dl.accept().await.unwrap();
                                let _ = dstream.write_all(&data).await;
                                drop(dstream);
                                let _ = reader
                                    .get_mut()
                                    .write_all(b"226 Transfer complete\r\n")
                                    .await;
                            }
                            "STOR" => {
                                let dl = pending_data.take().unwrap();
                                let rel = arg.trim_start_matches('/');
                                let dest = root.join(rel);
                                if let Some(p) = dest.parent() {
                                    let _ = fs::create_dir_all(p);
                                }
                                let _ = reader
                                    .get_mut()
                                    .write_all(b"150 Ready to receive\r\n")
                                    .await;
                                let (mut dstream, _) = dl.accept().await.unwrap();
                                let mut buf = Vec::new();
                                let _ = dstream.read_to_end(&mut buf).await;
                                fs::write(dest, buf).unwrap();
                                drop(dstream);
                                let _ = reader
                                    .get_mut()
                                    .write_all(b"226 Transfer complete\r\n")
                                    .await;
                            }
                            "DELE" => {
                                let rel = arg.trim_start_matches('/');
                                let _ = fs::remove_file(root.join(rel));
                                let _ = reader.get_mut().write_all(b"250 Deleted\r\n").await;
                            }
                            "QUIT" => {
                                let _ = reader.get_mut().write_all(b"221 Bye\r\n").await;
                                break;
                            }
                            _ => {
                                let _ = reader.get_mut().write_all(b"502 Unsupported\r\n").await;
                            }
                        }
                    }
                });
            }
        });

        let cfg = FtpTargetConfig {
            host: "127.0.0.1".into(),
            port,
            username: "user".into(),
            password: "secret".into(),
            remote_dir: "/".into(),
        };

        let mut cmp = compare_folders_ftp(&local_root, &cfg, true, SyncPreset::TwoWay)
            .await
            .unwrap();
        assert_eq!(cmp.counts().identical, 1);
        assert_eq!(cmp.counts().only_left, 1);
        assert_eq!(cmp.counts().only_right, 2);

        for item in &mut cmp.items {
            if item.rel_path == "remove_me.txt" {
                item.action = SyncAction::DeleteRight;
            }
        }

        let rep = execute_sync_ftp(
            &local_root,
            &cfg,
            &cmp.items,
            &TransferControl::new(),
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(rep.copied_left_to_right, 1);
        assert_eq!(rep.copied_right_to_left, 1);
        assert_eq!(rep.deleted_right, 1);
        assert_eq!(
            fs::read(ftp_root.join("from_pc.txt")).unwrap(),
            b"push-to-ftp"
        );
        assert_eq!(
            fs::read(local_root.join("sub/from_phone.txt")).unwrap(),
            b"from-ftp-server"
        );
        assert!(!ftp_root.join("remove_me.txt").exists());

        // Quick Send upload + Quick Pull download over FTP
        let q_src = base.join("quick_up.txt");
        let q_rx = base.join("quick_rx");
        fs::write(&q_src, b"quick-ftp-payload").unwrap();
        let up_cfg = FtpTargetConfig {
            remote_dir: "/Quick".into(),
            ..cfg.clone()
        };
        let uploaded =
            send_quick_ftp_controlled(&up_cfg, &[q_src], &TransferControl::new(), |_| {})
                .await
                .unwrap();
        assert_eq!(uploaded, 1);
        assert_eq!(
            fs::read(ftp_root.join("Quick/quick_up.txt")).unwrap(),
            b"quick-ftp-payload"
        );

        let pulled = pull_quick_ftp_controlled(&up_cfg, &q_rx, &TransferControl::new(), |_| {})
            .await
            .unwrap();
        assert_eq!(pulled.len(), 1);
        assert_eq!(
            fs::read(q_rx.join("quick_up.txt")).unwrap(),
            b"quick-ftp-payload"
        );

        server_task.abort();
        let _ = fs::remove_dir_all(&base);
    }
}
