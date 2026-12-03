// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::error::{LierError, Result};
use crate::fs_guard::{
    global_echo_guard, is_internal_sync_artifact, promote_part_file, set_file_mtime, temp_part_path,
    tune_tcp_stream,
};
use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;

#[derive(Debug, Clone)]
pub enum FtpServerEvent {
    ClientConnected {
        peer: String,
    },
    TransferProgress {
        peer: String,
        op: String,
        rel_path: String,
        bytes: u64,
        total_bytes: u64,
    },
    TransferCompleted {
        peer: String,
        op: String,
        rel_path: String,
        bytes: u64,
    },
    ClientDisconnected {
        peer: String,
    },
}

const FTP_SRV_CHUNK: usize = 256 * 1024;
const FTP_SRV_IO_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FtpServerConfig {
    pub bind_addr: SocketAddr,
    pub root_dir: PathBuf,
    pub username: String,
    pub password: String,
    pub read_only: bool,
}

impl Default for FtpServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 2121),
            root_dir: std::env::temp_dir().join("LierSyncFtp"),
            username: String::new(),
            password: String::new(),
            read_only: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FtpServerHandle {
    addr: SocketAddr,
    root_dir: PathBuf,
    running: Arc<AtomicBool>,
    shutdown_tx: watch::Sender<bool>,
}

impl FtpServerHandle {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
        let _ = self.shutdown_tx.send(true);
    }
}

/// Start an asynchronous built-in FTP server exposing `config.root_dir` over LAN/USB/Wi-Fi.
pub async fn start_ftp_server(config: FtpServerConfig) -> Result<FtpServerHandle> {
    start_ftp_server_with_events(config, None).await
}

/// Start the built-in FTP server and stream live client/transfer events.
pub async fn start_ftp_server_with_events(
    config: FtpServerConfig,
    events: Option<mpsc::Sender<FtpServerEvent>>,
) -> Result<FtpServerHandle> {
    fs::create_dir_all(&config.root_dir)?;
    let listener = TcpListener::bind(config.bind_addr).await?;
    let local_addr = listener.local_addr()?;
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let running = Arc::new(AtomicBool::new(true));
    let running_loop = Arc::clone(&running);
    let cfg = Arc::new(config);
    let root_clone = cfg.root_dir.clone();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                res = listener.accept() => {
                    match res {
                        Ok((stream, peer_addr)) => {
                            let c = Arc::clone(&cfg);
                            let ev = events.clone();
                            let mut client_shutdown = shutdown_rx.clone();
                            tokio::spawn(async move {
                                tokio::select! {
                                    _ = handle_ftp_client(stream, peer_addr, c, ev) => {}
                                    _ = client_shutdown.changed() => {}
                                }
                            });
                        }
                        Err(_) => break,
                    }
                }
            }
        }
        running_loop.store(false, Ordering::Relaxed);
    });

    Ok(FtpServerHandle {
        addr: local_addr,
        root_dir: root_clone,
        running,
        shutdown_tx,
    })
}

async fn write_reply(reader: &mut BufReader<TcpStream>, line: &str) -> Result<()> {
    let payload = if line.ends_with("\r\n") {
        line.to_string()
    } else {
        format!("{line}\r\n")
    };
    timeout(
        FTP_SRV_IO_TIMEOUT,
        reader.get_mut().write_all(payload.as_bytes()),
    )
    .await
    .map_err(|_| LierError::Protocol("FTP server control write timeout".into()))??;
    timeout(FTP_SRV_IO_TIMEOUT, reader.get_mut().flush())
        .await
        .map_err(|_| LierError::Protocol("FTP server control flush timeout".into()))??;
    Ok(())
}

/// Normalize a virtual path against `cwd` and map safely inside `root_dir`.
fn resolve_virtual_path(root_dir: &Path, cwd: &str, arg: &str) -> (String, PathBuf) {
    let trimmed = arg.trim().replace('\\', "/");
    let raw_virt = if trimmed.is_empty() {
        cwd.to_string()
    } else if trimmed.starts_with('/') {
        trimmed
    } else if cwd == "/" {
        format!("/{trimmed}")
    } else {
        format!("{cwd}/{trimmed}")
    };

    let mut stack: Vec<String> = Vec::new();
    for seg in raw_virt.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            s => {
                // Skip OS path prefix shenanigans
                let clean_path = Path::new(s);
                for comp in clean_path.components() {
                    if let Component::Normal(part) = comp {
                        stack.push(part.to_string_lossy().into_owned());
                    }
                }
            }
        }
    }

    let virt = if stack.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", stack.join("/"))
    };

    let mut disk = root_dir.to_path_buf();
    for seg in &stack {
        disk.push(seg);
    }
    (virt, disk)
}

fn format_mlsd_mtime(meta: &fs::Metadata) -> String {
    meta.modified()
        .ok()
        .map(|st| {
            let dt: DateTime<Utc> = st.into();
            dt.format("%Y%m%d%H%M%S").to_string()
        })
        .unwrap_or_else(|| "19700101000000".to_string())
}

fn format_list_mtime(meta: &fs::Metadata) -> String {
    meta.modified()
        .ok()
        .map(|st| {
            let dt: DateTime<Utc> = st.into();
            dt.format("%b %d %H:%M").to_string()
        })
        .unwrap_or_else(|| "Jan 01 00:00".to_string())
}

async fn accept_data_conn(pending: &mut Option<TcpListener>) -> Option<TcpStream> {
    let listener = pending.take()?;
    timeout(FTP_SRV_IO_TIMEOUT, listener.accept())
        .await
        .ok()
        .and_then(|r| r.ok())
        .map(|(s, _)| {
            tune_tcp_stream(&s);
            s
        })
}

async fn emit_ftp(events: &Option<mpsc::Sender<FtpServerEvent>>, ev: FtpServerEvent) {
    if let Some(tx) = events {
        let _ = tx.send(ev).await;
    }
}

async fn handle_ftp_client(
    stream: TcpStream,
    peer_addr: SocketAddr,
    cfg: Arc<FtpServerConfig>,
    events: Option<mpsc::Sender<FtpServerEvent>>,
) {
    tune_tcp_stream(&stream);
    let peer_label = peer_addr.ip().to_string();
    let ctrl_local_ip = stream
        .local_addr()
        .map(|a| a.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let mut reader = BufReader::new(stream);
    if write_reply(&mut reader, "220 LierSync FTP Server ready")
        .await
        .is_err()
    {
        return;
    }

    let auth_required = !cfg.username.trim().is_empty();
    let mut authed = !auth_required;
    let mut last_user = String::new();
    let mut cwd = "/".to_string();
    let mut pending_data: Option<TcpListener> = None;
    let mut rename_from: Option<PathBuf> = None;
    let mut rest_offset: u64 = 0;

    let mut line = String::new();
    loop {
        line.clear();
        let read_res = timeout(FTP_SRV_IO_TIMEOUT * 4, reader.read_line(&mut line)).await;
        let Ok(Ok(n)) = read_res else {
            break;
        };
        if n == 0 {
            break;
        }

        let cmd_line = line.trim_end_matches(&['\r', '\n'][..]);
        let (verb, arg) = cmd_line
            .split_once(' ')
            .map(|(v, a)| (v.to_ascii_uppercase(), a.to_string()))
            .unwrap_or_else(|| (cmd_line.to_ascii_uppercase(), String::new()));

        match verb.as_str() {
            "USER" => {
                last_user = arg.trim().to_string();
                if !auth_required {
                    authed = true;
                    emit_ftp(
                        &events,
                        FtpServerEvent::ClientConnected {
                            peer: peer_label.clone(),
                        },
                    )
                    .await;
                    let _ = write_reply(&mut reader, "230 Anonymous login ok").await;
                } else {
                    authed = false;
                    let _ = write_reply(&mut reader, "331 Password required").await;
                }
            }
            "PASS" => {
                if !auth_required || (last_user == cfg.username.trim() && arg == cfg.password) {
                    authed = true;
                    emit_ftp(
                        &events,
                        FtpServerEvent::ClientConnected {
                            peer: peer_label.clone(),
                        },
                    )
                    .await;
                    let _ = write_reply(&mut reader, "230 Login successful").await;
                } else {
                    authed = false;
                    let _ = write_reply(&mut reader, "530 Login incorrect").await;
                }
            }
            "QUIT" => {
                let _ = write_reply(&mut reader, "221 Goodbye").await;
                break;
            }
            "SYST" => {
                let _ = write_reply(&mut reader, "215 UNIX Type: L8").await;
            }
            "FEAT" => {
                let _ = write_reply(
                    &mut reader,
                    "211-Features:\r\n UTF8\r\n MLSD\r\n MLST type*;size*;modify*;\r\n SIZE\r\n MDTM\r\n MFMT\r\n REST STREAM\r\n PASV\r\n EPSV\r\n211 End",
                )
                .await;
            }
            "OPTS" | "TYPE" | "NOOP" | "MODE" | "STRU" => {
                let _ = write_reply(&mut reader, "200 OK").await;
            }
            _ if !authed => {
                let _ = write_reply(&mut reader, "530 Please login with USER and PASS").await;
            }
            "PWD" | "XPWD" => {
                let _ =
                    write_reply(&mut reader, &format!("257 \"{cwd}\" is current directory")).await;
            }
            "CWD" | "XCWD" => {
                let (virt, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, &arg);
                if disk.is_dir() {
                    cwd = virt;
                    let _ = write_reply(&mut reader, "250 Directory changed").await;
                } else {
                    let _ = write_reply(&mut reader, "550 Directory not found").await;
                }
            }
            "CDUP" | "XCUP" => {
                let (virt, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, "..");
                if disk.is_dir() {
                    cwd = virt;
                }
                let _ = write_reply(&mut reader, "250 OK").await;
            }
            "EPSV" => {
                let bind_ip = if ctrl_local_ip.is_unspecified() {
                    IpAddr::V4(Ipv4Addr::LOCALHOST)
                } else {
                    ctrl_local_ip
                };
                match TcpListener::bind(SocketAddr::new(bind_ip, 0)).await {
                    Ok(dl) => {
                        let port = dl.local_addr().map(|a| a.port()).unwrap_or(0);
                        pending_data = Some(dl);
                        let _ = write_reply(
                            &mut reader,
                            &format!("229 Entering Extended Passive Mode (|||{port}|)"),
                        )
                        .await;
                    }
                    Err(e) => {
                        let _ = write_reply(
                            &mut reader,
                            &format!("425 Cannot open passive socket: {e}"),
                        )
                        .await;
                    }
                }
            }
            "PASV" => {
                let v4 = match ctrl_local_ip {
                    IpAddr::V4(ip) if !ip.is_unspecified() => ip,
                    _ => Ipv4Addr::LOCALHOST,
                };
                match TcpListener::bind(SocketAddr::new(IpAddr::V4(v4), 0)).await {
                    Ok(dl) => {
                        let port = dl.local_addr().map(|a| a.port()).unwrap_or(0);
                        pending_data = Some(dl);
                        let octets = v4.octets();
                        let p1 = port >> 8;
                        let p2 = port & 0xFF;
                        let _ = write_reply(
                            &mut reader,
                            &format!(
                                "227 Entering Passive Mode ({},{},{},{},{p1},{p2})",
                                octets[0], octets[1], octets[2], octets[3]
                            ),
                        )
                        .await;
                    }
                    Err(e) => {
                        let _ =
                            write_reply(&mut reader, &format!("425 Cannot open PASV: {e}")).await;
                    }
                }
            }
            "MLSD" | "LIST" | "NLST" => {
                let (_, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, &arg);
                if !disk.is_dir() {
                    let _ = write_reply(&mut reader, "550 Not a directory").await;
                    continue;
                }
                if pending_data.is_none() {
                    let _ = write_reply(&mut reader, "425 Use PASV or EPSV first").await;
                    continue;
                }
                let _ = write_reply(
                    &mut reader,
                    "150 Opening data connection for directory list",
                )
                .await;
                let Some(mut dstream) = accept_data_conn(&mut pending_data).await else {
                    let _ =
                        write_reply(&mut reader, "425 Failed to establish data connection").await;
                    continue;
                };

                let mut listing = String::new();
                if let Ok(rd) = fs::read_dir(&disk) {
                    for ent in rd.flatten() {
                        let Ok(meta) = ent.metadata() else {
                            continue;
                        };
                        let name = ent.file_name().to_string_lossy().into_owned();
                        if is_internal_sync_artifact(&name) {
                            continue;
                        }
                        if verb == "MLSD" {
                            let modify = format_mlsd_mtime(&meta);
                            if meta.is_dir() {
                                listing.push_str(&format!("type=dir;modify={modify}; {name}\r\n"));
                            } else {
                                listing.push_str(&format!(
                                    "type=file;size={};modify={modify}; {name}\r\n",
                                    meta.len()
                                ));
                            }
                        } else if verb == "LIST" {
                            let perms = if meta.is_dir() {
                                "drwxr-xr-x"
                            } else {
                                "-rw-r--r--"
                            };
                            let ts = format_list_mtime(&meta);
                            listing.push_str(&format!(
                                "{perms} 1 user group {:>10} {ts} {name}\r\n",
                                meta.len()
                            ));
                        } else {
                            listing.push_str(&format!("{name}\r\n"));
                        }
                    }
                }

                let ok = timeout(FTP_SRV_IO_TIMEOUT, dstream.write_all(listing.as_bytes()))
                    .await
                    .is_ok_and(|r| r.is_ok());
                let _ = dstream.shutdown().await;
                if ok {
                    let _ = write_reply(&mut reader, "226 Directory send OK").await;
                } else {
                    let _ = write_reply(&mut reader, "426 Transfer aborted").await;
                }
            }
            "SIZE" => {
                let (_, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, &arg);
                match fs::metadata(&disk) {
                    Ok(m) if m.is_file() => {
                        let _ = write_reply(&mut reader, &format!("213 {}", m.len())).await;
                    }
                    _ => {
                        let _ = write_reply(&mut reader, "550 File not found").await;
                    }
                }
            }
            "MDTM" => {
                let (_, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, &arg);
                match fs::metadata(&disk) {
                    Ok(m) => {
                        let _ = write_reply(&mut reader, &format!("213 {}", format_mlsd_mtime(&m)))
                            .await;
                    }
                    Err(_) => {
                        let _ = write_reply(&mut reader, "550 File not found").await;
                    }
                }
            }
            "REST" => {
                match arg.trim().parse::<u64>() {
                    Ok(off) => {
                        rest_offset = off;
                        let _ = write_reply(
                            &mut reader,
                            &format!("350 Restarting at {off}. Send STORE or RETRIEVE"),
                        )
                        .await;
                    }
                    Err(_) => {
                        let _ = write_reply(&mut reader, "501 Invalid REST offset").await;
                    }
                }
            }
            "MFMT" => {
                if cfg.read_only {
                    let _ = write_reply(&mut reader, "550 Server is in read-only mode").await;
                    continue;
                }
                let trimmed = arg.trim();
                let Some((ts_raw, path_raw)) = trimmed.split_once(' ') else {
                    let _ = write_reply(&mut reader, "501 Syntax: MFMT YYYYMMDDHHMMSS path").await;
                    continue;
                };
                let ts_digits: String = ts_raw.chars().take(14).collect();
                let Ok(dt) = NaiveDateTime::parse_from_str(&ts_digits, "%Y%m%d%H%M%S") else {
                    let _ = write_reply(&mut reader, "501 Invalid MFMT timestamp").await;
                    continue;
                };
                let (virt, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, path_raw);
                if !disk.is_file() {
                    let _ = write_reply(&mut reader, "550 File not found").await;
                    continue;
                }
                global_echo_guard().record_write(&disk);
                match set_file_mtime(&disk, dt.and_utc().timestamp()) {
                    Ok(()) => {
                        let _ = write_reply(&mut reader, &format!("213 Modify={ts_digits}; {virt}")).await;
                    }
                    Err(_) => {
                        let _ = write_reply(&mut reader, "550 Failed to update mtime").await;
                    }
                }
            }
            "RETR" => {
                let start_off = std::mem::take(&mut rest_offset);
                let (virt, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, &arg);
                if !disk.is_file() {
                    let _ = write_reply(&mut reader, "550 File not found").await;
                    continue;
                }
                if pending_data.is_none() {
                    let _ = write_reply(&mut reader, "425 Use PASV or EPSV first").await;
                    continue;
                }
                let _ = write_reply(&mut reader, "150 Opening binary data connection").await;
                let Some(mut dstream) = accept_data_conn(&mut pending_data).await else {
                    let _ = write_reply(&mut reader, "425 Data connection failed").await;
                    continue;
                };

                let total_len = fs::metadata(&disk).map(|m| m.len()).unwrap_or(0);
                let mut sent_bytes = start_off.min(total_len);
                let send_ok = async {
                    let mut file = File::open(&disk)?;
                    if start_off > 0 {
                        file.seek(SeekFrom::Start(sent_bytes))?;
                    }
                    let mut buf = vec![0u8; FTP_SRV_CHUNK];
                    let mut last_emit = Instant::now();
                    loop {
                        let n = file.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        timeout(FTP_SRV_IO_TIMEOUT, dstream.write_all(&buf[..n]))
                            .await
                            .map_err(|_| LierError::Protocol("FTP server RETR timeout".into()))??;
                        sent_bytes += n as u64;
                        if last_emit.elapsed() >= Duration::from_millis(250) {
                            last_emit = Instant::now();
                            emit_ftp(
                                &events,
                                FtpServerEvent::TransferProgress {
                                    peer: peer_label.clone(),
                                    op: "out".into(),
                                    rel_path: virt.trim_start_matches('/').to_string(),
                                    bytes: sent_bytes,
                                    total_bytes: total_len,
                                },
                            )
                            .await;
                        }
                    }
                    timeout(FTP_SRV_IO_TIMEOUT, dstream.flush())
                        .await
                        .map_err(|_| {
                            LierError::Protocol("FTP server RETR flush timeout".into())
                        })??;
                    Ok::<(), LierError>(())
                }
                .await
                .is_ok();
                let _ = dstream.shutdown().await;
                if send_ok {
                    emit_ftp(
                        &events,
                        FtpServerEvent::TransferCompleted {
                            peer: peer_label.clone(),
                            op: "out".into(),
                            rel_path: virt.trim_start_matches('/').to_string(),
                            bytes: total_len,
                        },
                    )
                    .await;
                    let _ = write_reply(&mut reader, "226 Transfer complete").await;
                } else {
                    let _ = write_reply(&mut reader, "426 Read failed").await;
                }
            }
            "STOR" | "APPE" => {
                let start_off = std::mem::take(&mut rest_offset);
                if cfg.read_only {
                    let _ = write_reply(&mut reader, "550 Server is in read-only mode").await;
                    continue;
                }
                let (virt, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, &arg);
                if disk == cfg.root_dir {
                    let _ = write_reply(&mut reader, "553 Invalid filename").await;
                    continue;
                }
                if pending_data.is_none() {
                    let _ = write_reply(&mut reader, "425 Use PASV or EPSV first").await;
                    continue;
                }
                if let Some(parent) = disk.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = write_reply(&mut reader, "150 Ready to receive file").await;
                let Some(mut dstream) = accept_data_conn(&mut pending_data).await else {
                    let _ = write_reply(&mut reader, "425 Data connection failed").await;
                    continue;
                };

                let is_append = verb == "APPE";
                let tmp = if is_append {
                    disk.clone()
                } else {
                    temp_part_path(&disk)
                };
                global_echo_guard().record_write(&tmp);
                global_echo_guard().record_write(&disk);

                let mut written_bytes = start_off;
                let recv_res: Result<()> = async {
                    let mut out = if is_append {
                        fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&tmp)?
                    } else if start_off > 0 {
                        let mut f = fs::OpenOptions::new()
                            .create(true)
                            .read(true)
                            .write(true)
                            .open(&tmp)?;
                        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
                        written_bytes = start_off.min(len);
                        f.seek(SeekFrom::Start(written_bytes))?;
                        f
                    } else {
                        written_bytes = 0;
                        File::create(&tmp)?
                    };
                    let mut buf = vec![0u8; FTP_SRV_CHUNK];
                    let mut last_emit = Instant::now();
                    loop {
                        let n = timeout(FTP_SRV_IO_TIMEOUT, dstream.read(&mut buf))
                            .await
                            .map_err(|_| LierError::Protocol("FTP server STOR timeout".into()))??;
                        if n == 0 {
                            break;
                        }
                        global_echo_guard().record_write(&tmp);
                        out.write_all(&buf[..n])?;
                        written_bytes += n as u64;
                        if last_emit.elapsed() >= Duration::from_millis(250) {
                            last_emit = Instant::now();
                            emit_ftp(
                                &events,
                                FtpServerEvent::TransferProgress {
                                    peer: peer_label.clone(),
                                    op: "in".into(),
                                    rel_path: virt.trim_start_matches('/').to_string(),
                                    bytes: written_bytes,
                                    total_bytes: 0,
                                },
                            )
                            .await;
                        }
                    }
                    out.flush()?;
                    drop(out);
                    if !is_append {
                        promote_part_file(&tmp, &disk, 0)?;
                    } else {
                        global_echo_guard().record_write(&disk);
                    }
                    Ok(())
                }
                .await;

                if recv_res.is_ok() {
                    emit_ftp(
                        &events,
                        FtpServerEvent::TransferCompleted {
                            peer: peer_label.clone(),
                            op: "in".into(),
                            rel_path: virt.trim_start_matches('/').to_string(),
                            bytes: written_bytes,
                        },
                    )
                    .await;
                    let _ = write_reply(&mut reader, "226 Transfer complete").await;
                } else {
                    let _ = write_reply(&mut reader, "451 Failed writing file").await;
                }
            }
            "DELE" => {
                if cfg.read_only {
                    let _ = write_reply(&mut reader, "550 Server is in read-only mode").await;
                    continue;
                }
                let (virt, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, &arg);
                global_echo_guard().record_write(&disk);
                match fs::remove_file(&disk) {
                    Ok(()) => {
                        emit_ftp(
                            &events,
                            FtpServerEvent::TransferCompleted {
                                peer: peer_label.clone(),
                                op: "del".into(),
                                rel_path: virt.trim_start_matches('/').to_string(),
                                bytes: 0,
                            },
                        )
                        .await;
                        let _ = write_reply(&mut reader, "250 File deleted").await;
                    }
                    Err(_) => {
                        let _ = write_reply(&mut reader, "550 Delete failed").await;
                    }
                }
            }
            "MKD" | "XMKD" => {
                if cfg.read_only {
                    let _ = write_reply(&mut reader, "550 Server is in read-only mode").await;
                    continue;
                }
                let (virt, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, &arg);
                match fs::create_dir_all(&disk) {
                    Ok(()) => {
                        let _ = write_reply(&mut reader, &format!("257 \"{virt}\" created")).await;
                    }
                    Err(_) => {
                        let _ = write_reply(&mut reader, "550 Create directory failed").await;
                    }
                }
            }
            "RMD" | "XRMD" => {
                if cfg.read_only {
                    let _ = write_reply(&mut reader, "550 Server is in read-only mode").await;
                    continue;
                }
                let (_, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, &arg);
                if disk == cfg.root_dir {
                    let _ = write_reply(&mut reader, "550 Cannot remove root directory").await;
                    continue;
                }
                match fs::remove_dir(&disk) {
                    Ok(()) => {
                        let _ = write_reply(&mut reader, "250 Directory removed").await;
                    }
                    Err(_) => {
                        let _ = write_reply(&mut reader, "550 Remove directory failed").await;
                    }
                }
            }
            "RNFR" => {
                let (_, disk) = resolve_virtual_path(&cfg.root_dir, &cwd, &arg);
                if disk.exists() {
                    rename_from = Some(disk);
                    let _ = write_reply(&mut reader, "350 Ready for RNTO").await;
                } else {
                    rename_from = None;
                    let _ = write_reply(&mut reader, "550 Source not found").await;
                }
            }
            "RNTO" => {
                if cfg.read_only {
                    rename_from = None;
                    let _ = write_reply(&mut reader, "550 Server is in read-only mode").await;
                    continue;
                }
                let Some(src) = rename_from.take() else {
                    let _ = write_reply(&mut reader, "503 Send RNFR first").await;
                    continue;
                };
                let (virt, dst) = resolve_virtual_path(&cfg.root_dir, &cwd, &arg);
                global_echo_guard().record_write(&src);
                global_echo_guard().record_write(&dst);
                match fs::rename(&src, &dst) {
                    Ok(()) => {
                        emit_ftp(
                            &events,
                            FtpServerEvent::TransferCompleted {
                                peer: peer_label.clone(),
                                op: "move".into(),
                                rel_path: virt.trim_start_matches('/').to_string(),
                                bytes: 0,
                            },
                        )
                        .await;
                        let _ = write_reply(&mut reader, "250 Rename successful").await;
                    }
                    Err(_) => {
                        let _ = write_reply(&mut reader, "550 Rename failed").await;
                    }
                }
            }
            _ => {
                let _ = write_reply(&mut reader, "502 Command not implemented").await;
            }
        }
    }
    if authed {
        emit_ftp(
            &events,
            FtpServerEvent::ClientDisconnected {
                peer: peer_label,
            },
        )
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder_sync::{SyncAction, SyncPreset};
    use crate::ftp_sync::{FtpTargetConfig, compare_folders_ftp, execute_sync_ftp};
    use crate::transport::TransferControl;

    #[test]
    fn resolve_virtual_path_prevents_root_escape() {
        let root = Path::new("/tmp/root_ftp");
        let (v1, d1) = resolve_virtual_path(root, "/sub", "../../etc/passwd");
        assert_eq!(v1, "/etc/passwd");
        assert_eq!(d1, root.join("etc").join("passwd"));

        let (v2, d2) = resolve_virtual_path(root, "/", "../../..");
        assert_eq!(v2, "/");
        assert_eq!(d2, root);
    }

    #[tokio::test]
    async fn ftp_server_works_with_ftp_sync_client() {
        let base = std::env::temp_dir().join(format!("liersync_ftpsrv_{}", uuid::Uuid::new_v4()));
        let srv_root = base.join("srv");
        let client_dir = base.join("client");
        fs::create_dir_all(srv_root.join("photos")).unwrap();
        fs::create_dir_all(&client_dir).unwrap();

        fs::write(srv_root.join("photos/phone.jpg"), b"jpg-bytes").unwrap();
        fs::write(srv_root.join("old.txt"), b"remove-on-server").unwrap();
        fs::write(client_dir.join("pc_note.txt"), b"hello-phone-ftp").unwrap();

        let handle = start_ftp_server(FtpServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            root_dir: srv_root.clone(),
            username: "lier".into(),
            password: "secret".into(),
            read_only: false,
        })
        .await
        .unwrap();
        assert!(handle.is_running());

        let cfg = FtpTargetConfig {
            host: "127.0.0.1".into(),
            port: handle.addr().port(),
            username: "lier".into(),
            password: "secret".into(),
            remote_dir: "/".into(),
        };

        let mut cmp = compare_folders_ftp(&client_dir, &cfg, true, SyncPreset::TwoWay)
            .await
            .unwrap();
        for item in &mut cmp.items {
            if item.rel_path == "old.txt" {
                item.action = SyncAction::DeleteRight;
            }
        }

        let report = execute_sync_ftp(
            &client_dir,
            &cfg,
            &cmp.items,
            &TransferControl::new(),
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(report.copied_left_to_right, 1);
        assert_eq!(report.copied_right_to_left, 1);
        assert_eq!(report.deleted_right, 1);
        assert_eq!(
            fs::read(srv_root.join("pc_note.txt")).unwrap(),
            b"hello-phone-ftp"
        );
        assert_eq!(
            fs::read(client_dir.join("photos/phone.jpg")).unwrap(),
            b"jpg-bytes"
        );
        assert!(!srv_root.join("old.txt").exists());

        handle.stop();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!handle.is_running());
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn ftp_mtime_events_and_rest_resume_work() {
        use crate::fs_guard::{get_file_mtime, part_meta_path, temp_part_path};

        let base = std::env::temp_dir().join(format!("liersync_ftpmfmt_{}", uuid::Uuid::new_v4()));
        let srv_root = base.join("srv");
        let client_dir = base.join("client");
        fs::create_dir_all(&srv_root).unwrap();
        fs::create_dir_all(&client_dir).unwrap();

        let track_bytes: Vec<u8> = (0..180_000).map(|i| (i % 251) as u8).collect();
        fs::write(srv_root.join("track_srv.mp3"), &track_bytes).unwrap();
        let old_srv_mtime = 1_700_000_200i64;
        set_file_mtime(&srv_root.join("track_srv.mp3"), old_srv_mtime).unwrap();

        fs::write(client_dir.join("track_pc.mp3"), b"pc-track-bytes").unwrap();
        let old_pc_mtime = 1_699_000_100i64;
        set_file_mtime(&client_dir.join("track_pc.mp3"), old_pc_mtime).unwrap();

        // Pre-seed a partial download file + matching .meta to verify REST resume
        let local_dst = client_dir.join("track_srv.mp3");
        let part = temp_part_path(&local_dst);
        let meta = part_meta_path(&part);
        fs::write(&part, &track_bytes[..50_000]).unwrap();
        fs::write(&meta, format!("{}:{}", track_bytes.len(), old_srv_mtime)).unwrap();

        let (ev_tx, mut ev_rx) = mpsc::channel(32);
        let handle = start_ftp_server_with_events(
            FtpServerConfig {
                bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
                root_dir: srv_root.clone(),
                username: String::new(),
                password: String::new(),
                read_only: false,
            },
            Some(ev_tx),
        )
        .await
        .unwrap();

        let cfg = FtpTargetConfig {
            host: "127.0.0.1".into(),
            port: handle.addr().port(),
            username: String::new(),
            password: String::new(),
            remote_dir: "/".into(),
        };

        let cmp1 = compare_folders_ftp(&client_dir, &cfg, false, SyncPreset::TwoWay)
            .await
            .unwrap();
        execute_sync_ftp(
            &client_dir,
            &cfg,
            &cmp1.items,
            &TransferControl::new(),
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(fs::read(&local_dst).unwrap(), track_bytes);
        assert!((get_file_mtime(&local_dst) - old_srv_mtime).abs() <= 2);
        assert!((get_file_mtime(&srv_root.join("track_pc.mp3")) - old_pc_mtime).abs() <= 2);

        // Second compare (even WITHOUT hash) must find both identical — no echo re-sync!
        let cmp2 = compare_folders_ftp(&client_dir, &cfg, false, SyncPreset::TwoWay)
            .await
            .unwrap();
        assert_eq!(cmp2.counts().actionable, 0);

        let mut saw_completed = false;
        while let Ok(ev) = ev_rx.try_recv() {
            if matches!(ev, FtpServerEvent::TransferCompleted { .. }) {
                saw_completed = true;
            }
        }
        assert!(saw_completed);

        handle.stop();
        let _ = fs::remove_dir_all(&base);
    }
}
