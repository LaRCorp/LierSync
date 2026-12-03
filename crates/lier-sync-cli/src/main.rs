// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use anyhow::Result;
use clap::{Parser, Subcommand};
use lier_sync_core::{
    ClipboardGuard, ComparisonResult, CoreEvent, DEFAULT_P2P_PORT, DeviceIdentity,
    DiscoveryService, FolderSyncReport, FtpServerConfig, FtpTargetConfig, SharedFolderRegistry,
    SyncPreset, TransferControl, compare_folder_with_peer, compare_folders_ftp,
    compare_folders_local_smart, compare_folders_mtp, detect_local_ipv4s, execute_sync_ftp,
    execute_sync_local, execute_sync_mtp, get_clipboard_text, list_mtp_devices,
    send_clipboard_text, send_quick_batch, start_ftp_server, start_p2p_server,
    sync_folder_from_peer,
};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Parser)]
#[command(
    name = "lier-sync-cli",
    version,
    about = "LierSync CLI — P2P file & clipboard sync"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Listen for incoming Quick Send files, Sync requests, and Clipboard pushes
    Serve {
        #[arg(short, long, default_value_t = DEFAULT_P2P_PORT)]
        port: u16,
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Optional shared folder mapping in the form id=path
        #[arg(long)]
        share: Vec<String>,
    },
    /// Discover LierSync devices on the local network
    Discover {
        #[arg(short, long, default_value_t = 5)]
        seconds: u64,
    },
    /// Send one or more files/folders directly to a peer (Quick Send mode)
    Send {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(long)]
        to: SocketAddr,
    },
    /// Compare local folder against a remote peer's shared folder
    Compare {
        #[arg(long)]
        from: SocketAddr,
        #[arg(long)]
        folder_id: String,
        #[arg(long)]
        dir: PathBuf,
    },
    /// Sync a local folder from a remote peer's shared folder ID (Merkle mode)
    Sync {
        #[arg(long)]
        from: SocketAddr,
        #[arg(long)]
        folder_id: String,
        #[arg(long)]
        dir: PathBuf,
    },
    /// List connected USB MTP devices (phones/tablets)
    MtpDevices,
    /// One-time comparison of two folders (local path, ftp://..., or mtp://...)
    FolderCompare {
        #[arg(long)]
        left: PathBuf,
        /// Right target: local path, ftp://[user[:pass]@]host[:port]/path, or mtp://<index_or_id>/path
        #[arg(long)]
        right: String,
        #[arg(long, default_value_t = false)]
        hash: bool,
        /// Preset: two-way | mirror-right | mirror-left
        #[arg(long, default_value = "two-way")]
        preset: String,
    },
    /// One-time synchronization of two folders (local path, ftp://..., or mtp://...)
    FolderSync {
        #[arg(long)]
        left: PathBuf,
        /// Right target: local path, ftp://[user[:pass]@]host[:port]/path, or mtp://<index_or_id>/path
        #[arg(long)]
        right: String,
        #[arg(long, default_value_t = false)]
        hash: bool,
        /// Preset: two-way | mirror-right | mirror-left
        #[arg(long, default_value = "two-way")]
        preset: String,
    },
    /// Start built-in FTP server exposing a local folder over LAN/Wi-Fi/USB
    FtpServe {
        /// Root directory to serve (defaults to Downloads\LierSync)
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long, default_value_t = 2121)]
        port: u16,
        #[arg(long, default_value = "")]
        user: String,
        #[arg(long, default_value = "")]
        pass: String,
        #[arg(long, default_value_t = false)]
        read_only: bool,
    },
    /// Push current clipboard text to a peer
    Clipboard {
        #[arg(long)]
        to: SocketAddr,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let identity = DeviceIdentity::load_or_create()?;

    match cli.command {
        Commands::Serve { port, out, share } => {
            let out = out.unwrap_or_else(DeviceIdentity::default_download_dir);
            let folders = SharedFolderRegistry::new();
            for item in share {
                if let Some((id, path)) = item.split_once('=') {
                    folders.register(id.to_string(), PathBuf::from(path)).await;
                    println!("Shared folder '{id}' -> {path}");
                }
            }

            let (tx, mut rx) = mpsc::channel::<CoreEvent>(64);
            let clipboard_guard = ClipboardGuard::new(32);
            let discovery = DiscoveryService::new();
            let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
            let bound = start_p2p_server(
                bind_addr,
                identity.clone(),
                out.clone(),
                folders,
                clipboard_guard,
                discovery.clone(),
                tx,
            )
            .await?;

            let _disc_handle = discovery.start(identity.clone(), bound.port());

            println!(
                "LierSync Serve running as '{}' ({}) on {} | Inbox: {}",
                identity.device_name,
                identity.fingerprint,
                bound,
                out.display()
            );

            while let Some(ev) = rx.recv().await {
                match ev {
                    CoreEvent::IncomingFile {
                        from_peer,
                        file_name,
                        saved_path,
                        bytes,
                        ..
                    } => {
                        println!(
                            "[QuickSend] Received '{file_name}' ({bytes} B) from {from_peer} -> {}",
                            saved_path.display()
                        );
                    }
                    CoreEvent::ClipboardReceived {
                        from_peer, preview, ..
                    } => {
                        println!("[Clipboard] From {from_peer}: {preview}");
                    }
                    CoreEvent::ClipboardImageReceived {
                        from_peer,
                        width,
                        height,
                        png_bytes,
                        ..
                    } => {
                        println!(
                            "[ClipboardImage] From {from_peer}: {width}x{height} ({} bytes)",
                            png_bytes.len()
                        );
                    }
                    CoreEvent::PeerPaired(peer) => {
                        println!(
                            "[Security] Paired with {} ({})",
                            peer.device_name, peer.fingerprint
                        );
                    }
                    CoreEvent::SyncActivity { folder_id, message } => {
                        println!("[Sync:{folder_id}] {message}");
                    }
                    CoreEvent::TransferActivity {
                        peer,
                        direction,
                        rel_path,
                        bytes,
                        completed,
                        ..
                    } => {
                        if completed {
                            println!("[Sync:{peer}] {direction}: {rel_path} ({bytes} B)");
                        }
                    }
                    CoreEvent::Error(err) => {
                        eprintln!("[Error] {err}");
                    }
                    CoreEvent::IncomingTransferRequest { responder, .. } => {
                        if let Ok(mut guard) = responder.lock() {
                            if let Some(tx) = guard.take() {
                                let _ = tx.send(true);
                            }
                        }
                    }
                }
            }
        }
        Commands::Discover { seconds } => {
            let discovery = DiscoveryService::new();
            let _handle = discovery.start(identity, DEFAULT_P2P_PORT);
            println!("Scanning LAN for LierSync peers ({seconds}s)...");
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            let peers = discovery.peers().await;
            if peers.is_empty() {
                println!("No peers discovered.");
            } else {
                for p in peers {
                    println!(
                        "• {} ({}) — {} [{}]",
                        p.device_name, p.os, p.addr, p.device_id
                    );
                }
            }
        }
        Commands::Send { files, to } => {
            println!("Sending {} item(s) to {to}...", files.len());
            let count = send_quick_batch(
                to,
                &identity,
                &files,
                |idx, total_files, sent, total, name| {
                    let pct = if total > 0 { (sent * 100) / total } else { 100 };
                    print!("\r[{idx}/{total_files}] {name} — {sent}/{total} bytes ({pct}%)   ");
                },
            )
            .await?;
            println!("\nDone! Sent {count} file(s).");
        }
        Commands::Compare {
            from,
            folder_id,
            dir,
        } => {
            let preview = compare_folder_with_peer(from, &identity, &folder_id, &dir).await?;
            println!("Compare '{folder_id}' ({from} <-> {}):", dir.display());
            println!("  To download : {}", preview.to_download.len());
            println!("  To upload   : {}", preview.to_upload.len());
            println!("  Conflicts   : {}", preview.conflicts.len());
        }
        Commands::Sync {
            from,
            folder_id,
            dir,
        } => {
            println!("Syncing '{folder_id}' from {from} -> {}...", dir.display());
            let chunks = sync_folder_from_peer(from, &identity, &folder_id, &dir).await?;
            println!("Sync complete. Updated {chunks} chunk(s).");
        }
        Commands::MtpDevices => {
            let devs = list_mtp_devices()?;
            if devs.is_empty() {
                println!("No USB MTP devices connected.");
            } else {
                println!("Connected USB MTP devices:");
                for (idx, d) in devs.iter().enumerate() {
                    println!("  [{idx}] {} (id: {})", d.display_label(), d.device_id);
                }
            }
        }
        Commands::FolderCompare {
            left,
            right,
            hash,
            preset,
        } => {
            let sync_preset = parse_preset(&preset);
            let cmp = run_compare_target(&left, &right, hash, sync_preset).await?;
            let counts = cmp.counts();
            println!(
                "FolderCompare: {} <-> {}\n  Identical: {} | OnlyLeft: {} | OnlyRight: {} | Different: {} | Conflicts: {}",
                cmp.left_root,
                cmp.right_root,
                counts.identical,
                counts.only_left,
                counts.only_right,
                counts.different,
                counts.conflicts
            );
            for item in &cmp.items {
                println!(
                    "  [{:?}] {:?} -> {}",
                    item.status, item.action, item.rel_path
                );
            }
        }
        Commands::FolderSync {
            left,
            right,
            hash,
            preset,
        } => {
            let sync_preset = parse_preset(&preset);
            let cmp = run_compare_target(&left, &right, hash, sync_preset).await?;
            let report = run_sync_target(&left, &right, &cmp.items).await?;
            println!("FolderSync complete: {report:?}");
        }
        Commands::FtpServe {
            dir,
            port,
            user,
            pass,
            read_only,
        } => {
            let root_dir = dir.unwrap_or_else(DeviceIdentity::default_download_dir);
            let handle = start_ftp_server(FtpServerConfig {
                bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port),
                root_dir: root_dir.clone(),
                username: user,
                password: pass,
                read_only,
            })
            .await?;
            println!(
                "LierSync FTP server serving {} on port {}",
                root_dir.display(),
                handle.addr().port()
            );
            for ip in detect_local_ipv4s() {
                println!("  ftp://{}:{}", ip, handle.addr().port());
            }
            println!("Press Ctrl+C to stop.");
            std::future::pending::<()>().await;
            handle.stop();
        }
        Commands::Clipboard { to } => {
            let text = get_clipboard_text()?;
            send_clipboard_text(to, &identity, &text).await?;
            println!("Clipboard sent ({} chars) to {to}.", text.len());
        }
    }

    Ok(())
}

fn parse_preset(s: &str) -> SyncPreset {
    match s.trim().to_ascii_lowercase().as_str() {
        "mirror-right" | "mirror_left_to_right" | "right" => SyncPreset::MirrorLeftToRight,
        "mirror-left" | "mirror_right_to_left" | "left" => SyncPreset::MirrorRightToLeft,
        _ => SyncPreset::TwoWay,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RightTarget {
    Local(PathBuf),
    Ftp(FtpTargetConfig),
    Mtp {
        device_query: String,
        subpath: String,
    },
}

fn parse_right_target(raw: &str) -> Result<RightTarget> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("ftp://") {
        let (auth_host, path_part) = rest
            .split_once('/')
            .map(|(a, p)| (a, format!("/{p}")))
            .unwrap_or((rest, "/".to_string()));
        let (user, pass, host_port) = if let Some((creds, hp)) = auth_host.rsplit_once('@') {
            let (u, p) = creds.split_once(':').unwrap_or((creds, ""));
            (u.to_string(), p.to_string(), hp)
        } else {
            (String::new(), String::new(), auth_host)
        };
        let (host, port) = if let Some((h, p)) = host_port.rsplit_once(':') {
            (
                h.to_string(),
                p.parse::<u16>()
                    .map_err(|_| anyhow::anyhow!("Invalid FTP port '{p}'"))?,
            )
        } else {
            (host_port.to_string(), 21)
        };
        if host.is_empty() {
            anyhow::bail!("FTP host missing in '{raw}'");
        }
        return Ok(RightTarget::Ftp(FtpTargetConfig {
            host,
            port,
            username: user,
            password: pass,
            remote_dir: path_part,
        }));
    }
    if let Some(rest) = trimmed.strip_prefix("mtp://") {
        let (dev, subpath) = rest
            .split_once('/')
            .map(|(d, p)| (d.to_string(), p.to_string()))
            .unwrap_or_else(|| (rest.to_string(), String::new()));
        return Ok(RightTarget::Mtp {
            device_query: dev,
            subpath,
        });
    }
    Ok(RightTarget::Local(PathBuf::from(trimmed)))
}

fn resolve_mtp_device_id(query: &str) -> Result<String> {
    let devs = list_mtp_devices()?;
    if devs.is_empty() {
        anyhow::bail!("No connected USB MTP devices found");
    }
    let q = query.trim();
    if q.is_empty() {
        return Ok(devs[0].device_id.clone());
    }
    if let Ok(idx) = q.parse::<usize>()
        && let Some(dev) = devs.get(idx)
    {
        return Ok(dev.device_id.clone());
    }
    if let Some(dev) = devs.iter().find(|d| {
        d.device_id == q
            || d.friendly_name
                .to_ascii_lowercase()
                .contains(&q.to_ascii_lowercase())
    }) {
        return Ok(dev.device_id.clone());
    }
    anyhow::bail!("MTP device matching '{query}' not found")
}

async fn run_compare_target(
    left: &PathBuf,
    right: &str,
    hash: bool,
    preset: SyncPreset,
) -> Result<ComparisonResult> {
    match parse_right_target(right)? {
        RightTarget::Local(right_path) => {
            compare_folders_local_smart(left, &right_path, hash, preset).map_err(Into::into)
        }
        RightTarget::Ftp(cfg) => compare_folders_ftp(left, &cfg, hash, preset)
            .await
            .map_err(Into::into),
        RightTarget::Mtp {
            device_query,
            subpath,
        } => {
            let dev_id = resolve_mtp_device_id(&device_query)?;
            let left_c = left.clone();
            tokio::task::spawn_blocking(move || {
                compare_folders_mtp(&left_c, &dev_id, &subpath, hash, preset)
            })
            .await??
            .pipe(Ok)
        }
    }
}

trait PipeExt: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}
impl<T> PipeExt for T {}

async fn run_sync_target(
    left: &PathBuf,
    right: &str,
    items: &[lier_sync_core::ComparisonItem],
) -> Result<FolderSyncReport> {
    let ctrl = TransferControl::new();
    let print_prog = |p: lier_sync_core::FolderSyncProgress| {
        if !p.current_path.is_empty() {
            println!(
                "[{}/{}] {}",
                p.done_items + 1,
                p.total_items,
                p.current_path
            );
        }
    };
    match parse_right_target(right)? {
        RightTarget::Local(right_path) => {
            execute_sync_local(left, &right_path, items, &ctrl, print_prog).map_err(Into::into)
        }
        RightTarget::Ftp(cfg) => execute_sync_ftp(left, &cfg, items, &ctrl, print_prog)
            .await
            .map_err(Into::into),
        RightTarget::Mtp {
            device_query,
            subpath,
        } => {
            let dev_id = resolve_mtp_device_id(&device_query)?;
            let left_c = left.clone();
            let items_c = items.to_vec();
            tokio::task::spawn_blocking(move || {
                execute_sync_mtp(&left_c, &dev_id, &subpath, &items_c, &ctrl, print_prog)
            })
            .await?
            .map_err(Into::into)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_target_uri_parser_handles_local_ftp_and_mtp() {
        assert_eq!(
            parse_right_target("D:\\Backup").unwrap(),
            RightTarget::Local(PathBuf::from("D:\\Backup"))
        );
        assert_eq!(
            parse_right_target("ftp://alice:pw@192.168.1.5:2121/Download/Sync").unwrap(),
            RightTarget::Ftp(FtpTargetConfig {
                host: "192.168.1.5".into(),
                port: 2121,
                username: "alice".into(),
                password: "pw".into(),
                remote_dir: "/Download/Sync".into(),
            })
        );
        assert_eq!(
            parse_right_target("mtp://0/Internal shared storage/DCIM").unwrap(),
            RightTarget::Mtp {
                device_query: "0".into(),
                subpath: "Internal shared storage/DCIM".into(),
            }
        );
    }
}
