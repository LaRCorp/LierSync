// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::clipboard::{
    ClipboardGuard, get_clipboard_image_png, get_clipboard_text, set_clipboard_image_png,
    set_clipboard_text,
};
use crate::config::{IncomingTransferPolicy, SyncDirection, TrustedPeer};
use crate::discovery::{DiscoveryService, PeerInfo};
use crate::error::{LierError, Result};
use crate::folder_sync::{
    ComparisonItem, ComparisonResult, FolderFileInfo, FolderSyncProgress, FolderSyncReport,
    SyncAction, SyncPreset, compare_folders, resolve_effective_action, scan_folder,
};
use crate::fs_guard::{
    get_file_mtime, global_echo_guard, part_meta_path, promote_part_file, set_file_mtime,
    temp_part_path, tune_tcp_stream,
};
use crate::identity::DeviceIdentity;
use crate::merkle::{
    CHUNK_SIZE, ConflictResolutionPolicy, SyncPreview, build_merkle_tree, create_conflict_copy,
    diff_trees, hash_bytes, hash_file, preview_sync, read_chunk, write_chunk,
};
use crate::protocol::{Frame, read_frame_with, write_frame_with};
use crate::security::{
    SecurityManager, SecurityPolicy, SessionCipher, StreamRole, derive_shared_secret,
    generate_ephemeral_keypair,
};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, Notify, RwLock, mpsc, oneshot};
use tokio::task::JoinSet;
use uuid::Uuid;

pub const DEFAULT_P2P_PORT: u16 = 47789;
const P2P_STREAM_CHUNK: usize = 256 * 1024;
const P2P_PIPELINE_WINDOW: usize = 8;

#[derive(Clone, Default)]
pub struct TransferControl {
    paused: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl TransferControl {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub async fn check_or_wait(&self) -> Result<()> {
        loop {
            if self.is_cancelled() {
                return Err(LierError::Cancelled);
            }
            if !self.is_paused() {
                return Ok(());
            }
            self.notify.notified().await;
        }
    }
}

#[derive(Debug, Clone)]
pub struct TransferProgress {
    pub file_index: usize,
    pub total_files: usize,
    pub file_sent_bytes: u64,
    pub file_total_bytes: u64,
    pub total_sent_bytes: u64,
    pub total_bytes: u64,
    pub rel_path: String,
}

#[derive(Clone)]
pub struct ServerOptions {
    pub confirm_incoming_files: Arc<AtomicBool>,
    pub incoming_policy: Arc<AtomicU8>,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            confirm_incoming_files: Arc::new(AtomicBool::new(false)),
            incoming_policy: Arc::new(AtomicU8::new(IncomingTransferPolicy::AutoAccept.as_u8())),
        }
    }
}

impl ServerOptions {
    pub fn should_ask_incoming(&self, peer_paired: bool) -> bool {
        let policy = IncomingTransferPolicy::from_u8(self.incoming_policy.load(Ordering::Relaxed));
        if self.confirm_incoming_files.load(Ordering::Relaxed)
            && policy == IncomingTransferPolicy::AutoAccept
        {
            return true;
        }
        match policy {
            IncomingTransferPolicy::AskAlways => true,
            IncomingTransferPolicy::TrustedOnly => !peer_paired,
            IncomingTransferPolicy::AutoAccept => false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum CoreEvent {
    IncomingTransferRequest {
        transfer_id: String,
        from_peer: String,
        peer_trusted: bool,
        medium: String,
        file_name: String,
        rel_path: Option<String>,
        file_size: u64,
        responder: Arc<Mutex<Option<oneshot::Sender<bool>>>>,
    },
    IncomingFile {
        from_peer: String,
        file_name: String,
        rel_path: Option<String>,
        saved_path: PathBuf,
        bytes: u64,
    },
    ClipboardReceived {
        from_peer: String,
        preview: String,
        full_text: String,
    },
    ClipboardImageReceived {
        from_peer: String,
        width: u32,
        height: u32,
        png_bytes: Vec<u8>,
        sha256: String,
    },
    SyncActivity {
        folder_id: String,
        message: String,
    },
    TransferActivity {
        peer: String,
        direction: String,
        rel_path: String,
        bytes: u64,
        total_bytes: u64,
        completed: bool,
    },
    PeerPaired(TrustedPeer),
    Error(String),
}

#[derive(Clone)]
pub struct SharedFolderRegistry {
    folders: Arc<RwLock<HashMap<String, PathBuf>>>,
}

impl SharedFolderRegistry {
    pub fn new() -> Self {
        Self {
            folders: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn register(&self, folder_id: String, path: PathBuf) {
        self.folders.write().await.insert(folder_id, path);
    }

    pub async fn unregister(&self, folder_id: &str) {
        self.folders.write().await.remove(folder_id);
    }

    pub async fn get(&self, folder_id: &str) -> Option<PathBuf> {
        self.folders.read().await.get(folder_id).cloned()
    }
}

impl Default for SharedFolderRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Start the P2P TCP server with default permissive security policy.
pub async fn start_p2p_server(
    bind_addr: SocketAddr,
    identity: DeviceIdentity,
    receive_dir: PathBuf,
    folders: SharedFolderRegistry,
    clipboard_guard: ClipboardGuard,
    discovery: DiscoveryService,
    events: mpsc::Sender<CoreEvent>,
) -> Result<SocketAddr> {
    start_p2p_server_secure(
        bind_addr,
        identity,
        receive_dir,
        folders,
        clipboard_guard,
        discovery,
        SecurityManager::new(SecurityPolicy::default()),
        events,
    )
    .await
}

/// Start the P2P TCP server with explicit `SecurityManager` (X25519+ChaCha20 & trusted whitelist).
#[allow(clippy::too_many_arguments)]
pub async fn start_p2p_server_secure(
    bind_addr: SocketAddr,
    identity: DeviceIdentity,
    receive_dir: PathBuf,
    folders: SharedFolderRegistry,
    clipboard_guard: ClipboardGuard,
    discovery: DiscoveryService,
    security: SecurityManager,
    events: mpsc::Sender<CoreEvent>,
) -> Result<SocketAddr> {
    start_p2p_server_with_options(
        bind_addr,
        identity,
        receive_dir,
        folders,
        clipboard_guard,
        discovery,
        security,
        ServerOptions::default(),
        events,
    )
    .await
}

/// Start the P2P TCP server with `SecurityManager` and `ServerOptions` (such as interactive approval).
#[allow(clippy::too_many_arguments)]
pub async fn start_p2p_server_with_options(
    bind_addr: SocketAddr,
    identity: DeviceIdentity,
    receive_dir: PathBuf,
    folders: SharedFolderRegistry,
    clipboard_guard: ClipboardGuard,
    discovery: DiscoveryService,
    security: SecurityManager,
    options: ServerOptions,
    events: mpsc::Sender<CoreEvent>,
) -> Result<SocketAddr> {
    fs::create_dir_all(&receive_dir)?;
    let listener = TcpListener::bind(bind_addr).await?;
    let local_addr = listener.local_addr()?;
    let listen_port = local_addr.port();

    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, peer_addr)) => {
                    let id = identity.clone();
                    let rx_dir = receive_dir.clone();
                    let reg = folders.clone();
                    let cb = clipboard_guard.clone();
                    let disc = discovery.clone();
                    let sec = security.clone();
                    let opts = options.clone();
                    let ev = events.clone();
                    tokio::spawn(async move {
                        if let Err(e) = handle_connection(
                            stream,
                            peer_addr,
                            listen_port,
                            id,
                            rx_dir,
                            reg,
                            cb,
                            disc,
                            sec,
                            opts,
                            ev.clone(),
                        )
                        .await
                        {
                            let _ = ev.send(CoreEvent::Error(e.to_string())).await;
                        }
                    });
                }
                Err(e) => {
                    tracing::warn!("P2P accept error: {e}");
                }
            }
        }
    });

    Ok(local_addr)
}

struct ActiveIncomingTransfer {
    dest_path: PathBuf,
    part_path: PathBuf,
    rel_path: Option<String>,
    expected_sha: String,
    expected_size: u64,
    received_bytes: u64,
    file_mtime: i64,
    is_resumable: bool,
    last_emit: std::time::Instant,
    file: std::fs::File,
}

#[allow(clippy::too_many_arguments)]
async fn handle_connection(
    mut stream: TcpStream,
    peer_addr: SocketAddr,
    listen_port: u16,
    identity: DeviceIdentity,
    receive_dir: PathBuf,
    folders: SharedFolderRegistry,
    clipboard_guard: ClipboardGuard,
    discovery: DiscoveryService,
    security: SecurityManager,
    options: ServerOptions,
    events: mpsc::Sender<CoreEvent>,
) -> Result<()> {
    tune_tcp_stream(&stream);
    let mut peer_name = "Unknown".to_string();
    let mut peer_trusted = !security.whitelist_only();
    let mut peer_paired = false;
    let mut cipher = SessionCipher::Plain;
    let mut active_transfers: HashMap<String, ActiveIncomingTransfer> = HashMap::new();

    while let Some(frame) = read_frame_with(&mut stream, &mut cipher).await? {
        match frame {
            Frame::KeyExchange { public_key } => {
                if security.encrypt_enabled() {
                    let (sec_key, pub_key) = generate_ephemeral_keypair();
                    write_frame_with(
                        &mut stream,
                        &Frame::KeyExchange {
                            public_key: pub_key,
                        },
                        &mut cipher,
                    )
                    .await?;
                    let shared = derive_shared_secret(sec_key, &public_key);
                    cipher = SessionCipher::from_shared_secret(
                        &shared,
                        &public_key,
                        &pub_key,
                        StreamRole::Server,
                    );
                } else {
                    write_frame_with(
                        &mut stream,
                        &Frame::Ack {
                            message: "plain".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                }
            }
            Frame::Hello {
                device_id,
                device_name,
                os,
                fingerprint,
                p2p_port,
            } => {
                peer_name = device_name.clone();
                peer_paired = security.is_trusted(&device_id, &fingerprint);
                if security.whitelist_only() {
                    peer_trusted = peer_paired;
                } else {
                    peer_trusted = true;
                }
                if let Some(port) = p2p_port {
                    discovery
                        .register_peer(PeerInfo {
                            device_id,
                            device_name,
                            os,
                            addr: SocketAddr::new(peer_addr.ip(), port),
                            last_seen: std::time::Instant::now(),
                        })
                        .await;
                }
                write_frame_with(
                    &mut stream,
                    &Frame::Hello {
                        device_id: identity.device_id.clone(),
                        device_name: identity.device_name.clone(),
                        os: identity.os.clone(),
                        fingerprint: identity.fingerprint.clone(),
                        p2p_port: Some(listen_port),
                    },
                    &mut cipher,
                )
                .await?;
            }
            Frame::PairRequest {
                device_id,
                device_name,
                fingerprint,
                pin,
            } => {
                if security.verify_pin(&pin) {
                    let paired =
                        security.add_or_update_trusted(&device_id, &device_name, &fingerprint);
                    peer_trusted = true;
                    peer_paired = true;
                    peer_name = device_name;
                    let _ = events.send(CoreEvent::PeerPaired(paired)).await;
                    write_frame_with(
                        &mut stream,
                        &Frame::PairResponse {
                            accepted: true,
                            device_id: identity.device_id.clone(),
                            device_name: identity.device_name.clone(),
                            fingerprint: identity.fingerprint.clone(),
                            reason: "Paired".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                } else {
                    write_frame_with(
                        &mut stream,
                        &Frame::PairResponse {
                            accepted: false,
                            device_id: identity.device_id.clone(),
                            device_name: identity.device_name.clone(),
                            fingerprint: identity.fingerprint.clone(),
                            reason: "Invalid PIN".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                }
            }
            Frame::QuickSendOffer {
                transfer_id,
                file_name,
                rel_path,
                file_size,
                sha256,
                file_mtime,
            } => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::QuickSendAccept {
                            transfer_id,
                            accepted: false,
                            resume_offset: 0,
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                if options.should_ask_incoming(peer_paired) {
                    let (tx, rx) = oneshot::channel();
                    let req = CoreEvent::IncomingTransferRequest {
                        transfer_id: transfer_id.clone(),
                        from_peer: peer_name.clone(),
                        peer_trusted: peer_paired,
                        medium: "P2P".to_string(),
                        file_name: file_name.clone(),
                        rel_path: rel_path.clone(),
                        file_size,
                        responder: Arc::new(Mutex::new(Some(tx))),
                    };
                    let allowed = if events.send(req).await.is_ok() {
                        matches!(
                            tokio::time::timeout(std::time::Duration::from_secs(120), rx).await,
                            Ok(Ok(true))
                        )
                    } else {
                        false
                    };
                    if !allowed {
                        write_frame_with(
                            &mut stream,
                            &Frame::QuickSendAccept {
                                transfer_id,
                                accepted: false,
                                resume_offset: 0,
                            },
                            &mut cipher,
                        )
                        .await?;
                        continue;
                    }
                }
                let rel_for_event = rel_path.clone();
                let dest_path = if let Some(rel) = rel_path {
                    let candidate = safe_join(&receive_dir, &rel)?;
                    if let Some(parent) = candidate.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    if candidate.exists() {
                        let parent = candidate.parent().unwrap_or(&receive_dir);
                        let name = candidate
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("received_file");
                        unique_dest_path(parent, name)
                    } else {
                        candidate
                    }
                } else {
                    let safe_name = Path::new(&file_name)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("received_file")
                        .to_string();
                    unique_dest_path(&receive_dir, &safe_name)
                };
                let part_path = temp_part_path(&dest_path);
                global_echo_guard().record_write(&part_path);
                global_echo_guard().record_write(&dest_path);
                let file = File::create(&part_path)?;
                active_transfers.insert(
                    transfer_id.clone(),
                    ActiveIncomingTransfer {
                        dest_path,
                        part_path,
                        rel_path: rel_for_event,
                        expected_sha: sha256,
                        expected_size: file_size,
                        received_bytes: 0,
                        file_mtime,
                        is_resumable: false,
                        last_emit: std::time::Instant::now(),
                        file,
                    },
                );
                write_frame_with(
                    &mut stream,
                    &Frame::QuickSendAccept {
                        transfer_id,
                        accepted: true,
                        resume_offset: 0,
                    },
                    &mut cipher,
                )
                .await?;
            }
            Frame::FileChunk {
                transfer_id,
                offset: _,
                data,
            } => {
                if let Some(tr) = active_transfers.get_mut(&transfer_id) {
                    use std::io::Write;
                    global_echo_guard().record_write(&tr.part_path);
                    tr.file.write_all(&data)?;
                    tr.received_bytes = tr.received_bytes.saturating_add(data.len() as u64);
                    if tr.is_resumable
                        && tr.last_emit.elapsed() >= std::time::Duration::from_millis(220)
                    {
                        tr.last_emit = std::time::Instant::now();
                        let _ = events
                            .send(CoreEvent::TransferActivity {
                                peer: peer_name.clone(),
                                direction: "in".into(),
                                rel_path: tr.rel_path.clone().unwrap_or_default(),
                                bytes: tr.received_bytes.min(tr.expected_size),
                                total_bytes: tr.expected_size,
                                completed: false,
                            })
                            .await;
                    }
                }
            }
            Frame::QuickSendDone { transfer_id } => {
                if let Some(mut tr) = active_transfers.remove(&transfer_id) {
                    use std::io::Write;
                    tr.file.flush()?;
                    drop(tr.file);
                    let actual_sha = hash_file(&tr.part_path)?;
                    if !tr.expected_sha.is_empty() && actual_sha != tr.expected_sha {
                        let _ = fs::remove_file(&tr.part_path);
                        return Err(LierError::IntegrityMismatch(
                            tr.dest_path.display().to_string(),
                        ));
                    }
                    promote_part_file(&tr.part_path, &tr.dest_path, tr.file_mtime)?;
                    let _ = fs::remove_file(part_meta_path(&tr.part_path));
                    write_frame_with(
                        &mut stream,
                        &Frame::Ack {
                            message: "File received".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    if tr.is_resumable {
                        let _ = events
                            .send(CoreEvent::TransferActivity {
                                peer: peer_name.clone(),
                                direction: "in".into(),
                                rel_path: tr.rel_path.clone().unwrap_or_default(),
                                bytes: tr.expected_size,
                                total_bytes: tr.expected_size,
                                completed: true,
                            })
                            .await;
                    } else {
                        let _ = events
                            .send(CoreEvent::IncomingFile {
                                from_peer: peer_name.clone(),
                                file_name: tr
                                    .dest_path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("file")
                                    .to_string(),
                                rel_path: tr.rel_path,
                                saved_path: tr.dest_path,
                                bytes: tr.expected_size,
                            })
                            .await;
                    }
                }
            }
            Frame::SyncTreeRequest { folder_id } => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: "Device not paired / untrusted".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                if let Some(dir) = folders.get(&folder_id).await {
                    let tree = build_merkle_tree(&dir)?;
                    write_frame_with(
                        &mut stream,
                        &Frame::SyncTreeResponse { folder_id, tree },
                        &mut cipher,
                    )
                    .await?;
                } else {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: format!("Unknown shared folder: {folder_id}"),
                        },
                        &mut cipher,
                    )
                    .await?;
                }
            }
            Frame::SyncChunkRequest {
                folder_id,
                rel_path,
                chunk_index,
            } => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: "Device not paired / untrusted".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                if let Some(dir) = folders.get(&folder_id).await {
                    let full_path = safe_join(&dir, &rel_path)?;
                    let data = if full_path.exists() {
                        read_chunk(&full_path, chunk_index)?
                    } else {
                        Vec::new()
                    };
                    let file_size = fs::metadata(&full_path).map(|m| m.len()).unwrap_or(0);
                    let file_mtime = get_file_mtime(&full_path);
                    let total_chunks = ((file_size as usize) + CHUNK_SIZE - 1) / CHUNK_SIZE.max(1);
                    write_frame_with(
                        &mut stream,
                        &Frame::SyncChunkData {
                            folder_id,
                            rel_path,
                            chunk_index,
                            total_chunks: total_chunks.max(1),
                            file_mtime,
                            data,
                        },
                        &mut cipher,
                    )
                    .await?;
                }
            }
            Frame::SyncChunkData {
                folder_id,
                rel_path,
                chunk_index,
                total_chunks,
                file_mtime,
                data,
            } => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: "Device not paired / untrusted".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                if let Some(dir) = folders.get(&folder_id).await {
                    let dest = safe_join(&dir, &rel_path)?;
                    write_chunk(&dest, chunk_index, &data)?;
                    if chunk_index + 1 >= total_chunks && file_mtime > 0 {
                        let _ = set_file_mtime(&dest, file_mtime);
                        global_echo_guard().record_write(&dest);
                    }
                    write_frame_with(
                        &mut stream,
                        &Frame::Ack {
                            message: "Chunk stored".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                } else {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: format!("Unknown shared folder: {folder_id}"),
                        },
                        &mut cipher,
                    )
                    .await?;
                }
            }
            Frame::ClipboardPush {
                sender_name,
                sha256,
                text,
                ..
            } => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: "Device not paired / untrusted".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                if clipboard_guard.accept_remote(&sender_name, &text, &sha256) {
                    let _ = set_clipboard_text(&text);
                    let _ = events
                        .send(CoreEvent::ClipboardReceived {
                            from_peer: sender_name,
                            preview: text.chars().take(60).collect(),
                            full_text: text,
                        })
                        .await;
                }
                write_frame_with(
                    &mut stream,
                    &Frame::Ack {
                        message: "Clipboard synced".into(),
                    },
                    &mut cipher,
                )
                .await?;
            }
            Frame::ClipboardImagePush {
                sender_name,
                sha256,
                width,
                height,
                png_bytes,
                ..
            } => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: "Device not paired / untrusted".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                if clipboard_guard.accept_remote_image(
                    &sender_name,
                    width,
                    height,
                    &png_bytes,
                    &sha256,
                ) {
                    let _ = set_clipboard_image_png(&png_bytes);
                    let _ = events
                        .send(CoreEvent::ClipboardImageReceived {
                            from_peer: sender_name,
                            width,
                            height,
                            png_bytes,
                            sha256,
                        })
                        .await;
                }
                write_frame_with(
                    &mut stream,
                    &Frame::Ack {
                        message: "Clipboard image synced".into(),
                    },
                    &mut cipher,
                )
                .await?;
            }
            Frame::ClipboardPullRequest => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: "Device not paired / untrusted".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                if let Some(text) = get_clipboard_text().ok().filter(|t| !t.is_empty()) {
                    let sha256 = hash_bytes(text.as_bytes());
                    write_frame_with(
                        &mut stream,
                        &Frame::ClipboardPullResponse {
                            sender_name: identity.device_name.clone(),
                            sha256,
                            text,
                        },
                        &mut cipher,
                    )
                    .await?;
                } else if let Ok((width, height, png_bytes)) = get_clipboard_image_png() {
                    let sha256 = hash_bytes(&png_bytes);
                    write_frame_with(
                        &mut stream,
                        &Frame::ClipboardImageResponse {
                            sender_name: identity.device_name.clone(),
                            sha256,
                            width,
                            height,
                            png_bytes,
                        },
                        &mut cipher,
                    )
                    .await?;
                } else if let Some(last) = clipboard_guard.history().into_iter().next() {
                    if last.is_image {
                        if let Some(png_bytes) = last.image_png {
                            write_frame_with(
                                &mut stream,
                                &Frame::ClipboardImageResponse {
                                    sender_name: identity.device_name.clone(),
                                    sha256: last.sha256,
                                    width: 0,
                                    height: 0,
                                    png_bytes,
                                },
                                &mut cipher,
                            )
                            .await?;
                            continue;
                        }
                    }
                    let sha256 = hash_bytes(last.full_text.as_bytes());
                    write_frame_with(
                        &mut stream,
                        &Frame::ClipboardPullResponse {
                            sender_name: identity.device_name.clone(),
                            sha256,
                            text: last.full_text,
                        },
                        &mut cipher,
                    )
                    .await?;
                } else {
                    write_frame_with(
                        &mut stream,
                        &Frame::ClipboardPullResponse {
                            sender_name: identity.device_name.clone(),
                            sha256: hash_bytes(b""),
                            text: String::new(),
                        },
                        &mut cipher,
                    )
                    .await?;
                }
            }
            Frame::FolderSyncRequest {
                folder_path,
                compute_hash,
            } => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: "Device not paired / untrusted".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                let root = resolve_folder_sync_root(&folder_path, &receive_dir, &folders).await;
                let (root_hash, map) = scan_folder(&root, compute_hash)?;
                let files: Vec<FolderFileInfo> = map.into_values().collect();
                let _ = events
                    .send(CoreEvent::SyncActivity {
                        folder_id: folder_path.clone(),
                        message: format!("{peer_name}: scan ({} files)", files.len()),
                    })
                    .await;
                write_frame_with(
                    &mut stream,
                    &Frame::FolderSyncResult { root_hash, files },
                    &mut cipher,
                )
                .await?;
            }
            Frame::FolderSyncPullFile {
                folder_path,
                rel_path,
                resume_offset,
            } => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: "Device not paired / untrusted".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                let root = resolve_folder_sync_root(&folder_path, &receive_dir, &folders).await;
                let full_path = safe_join(&root, &rel_path)?;
                if !full_path.is_file() {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: format!("Remote file not found: {rel_path}"),
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                let file_size = fs::metadata(&full_path).map(|m| m.len()).unwrap_or(0);
                let file_mtime = get_file_mtime(&full_path);
                let sha256 = hash_file(&full_path)?;
                let transfer_id = Uuid::new_v4().to_string();
                let file_name = full_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string();
                write_frame_with(
                    &mut stream,
                    &Frame::QuickSendOffer {
                        transfer_id: transfer_id.clone(),
                        file_name,
                        rel_path: Some(rel_path.clone()),
                        file_size,
                        sha256,
                        file_mtime,
                    },
                    &mut cipher,
                )
                .await?;

                let mut file = File::open(&full_path)?;
                let start_offset = resume_offset.min(file_size);
                if start_offset > 0 {
                    use std::io::Seek;
                    file.seek(std::io::SeekFrom::Start(start_offset))?;
                }
                let _ = events
                    .send(CoreEvent::TransferActivity {
                        peer: peer_name.clone(),
                        direction: "out".into(),
                        rel_path: rel_path.clone(),
                        bytes: start_offset,
                        total_bytes: file_size,
                        completed: false,
                    })
                    .await;
                let mut buf = vec![0u8; P2P_STREAM_CHUNK];
                let mut offset = start_offset;
                let mut last_emit = std::time::Instant::now();
                loop {
                    let n = file.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    write_frame_with(
                        &mut stream,
                        &Frame::FileChunk {
                            transfer_id: transfer_id.clone(),
                            offset,
                            data: buf[..n].to_vec(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    offset += n as u64;
                    if last_emit.elapsed() >= std::time::Duration::from_millis(220) {
                        last_emit = std::time::Instant::now();
                        let _ = events
                            .send(CoreEvent::TransferActivity {
                                peer: peer_name.clone(),
                                direction: "out".into(),
                                rel_path: rel_path.clone(),
                                bytes: offset,
                                total_bytes: file_size,
                                completed: false,
                            })
                            .await;
                    }
                }
                write_frame_with(
                    &mut stream,
                    &Frame::QuickSendDone { transfer_id },
                    &mut cipher,
                )
                .await?;
                let _ = events
                    .send(CoreEvent::TransferActivity {
                        peer: peer_name.clone(),
                        direction: "out".into(),
                        rel_path,
                        bytes: file_size,
                        total_bytes: file_size,
                        completed: true,
                    })
                    .await;
            }
            Frame::FolderSyncPushFile {
                folder_path,
                rel_path,
                file_size,
                sha256,
                file_mtime,
                resume_offset: _,
            } => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::QuickSendAccept {
                            transfer_id: String::new(),
                            accepted: false,
                            resume_offset: 0,
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                let root = resolve_folder_sync_root(&folder_path, &receive_dir, &folders).await;
                let dest_path = safe_join(&root, &rel_path)?;
                if let Some(parent) = dest_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                let part_path = temp_part_path(&dest_path);
                let meta_path = part_meta_path(&part_path);
                global_echo_guard().record_write(&part_path);
                global_echo_guard().record_write(&dest_path);
                let expected_sig = format!("{file_size}:{sha256}");
                let existing_len = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
                let meta_matches = fs::read_to_string(&meta_path)
                    .map(|s| s.trim() == expected_sig)
                    .unwrap_or(false);
                let (file, server_resume) =
                    if meta_matches && existing_len > 0 && existing_len <= file_size {
                        use std::io::Seek;
                        let mut f = fs::OpenOptions::new()
                            .create(true)
                            .read(true)
                            .write(true)
                            .open(&part_path)?;
                        f.seek(std::io::SeekFrom::Start(existing_len))?;
                        (f, existing_len)
                    } else {
                        let _ = fs::write(&meta_path, &expected_sig);
                        (File::create(&part_path)?, 0u64)
                    };
                let transfer_id = Uuid::new_v4().to_string();
                let rel_for_ev = rel_path.clone();
                active_transfers.insert(
                    transfer_id.clone(),
                    ActiveIncomingTransfer {
                        dest_path,
                        part_path,
                        rel_path: Some(rel_path),
                        expected_sha: sha256,
                        expected_size: file_size,
                        received_bytes: server_resume,
                        file_mtime,
                        is_resumable: true,
                        last_emit: std::time::Instant::now(),
                        file,
                    },
                );
                let _ = events
                    .send(CoreEvent::TransferActivity {
                        peer: peer_name.clone(),
                        direction: "in".into(),
                        rel_path: rel_for_ev,
                        bytes: server_resume,
                        total_bytes: file_size,
                        completed: false,
                    })
                    .await;
                write_frame_with(
                    &mut stream,
                    &Frame::QuickSendAccept {
                        transfer_id,
                        accepted: true,
                        resume_offset: server_resume,
                    },
                    &mut cipher,
                )
                .await?;
            }
            Frame::FolderSyncDeleteFile {
                folder_path,
                rel_path,
            } => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: "Device not paired / untrusted".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                let root = resolve_folder_sync_root(&folder_path, &receive_dir, &folders).await;
                let full_path = safe_join(&root, &rel_path)?;
                global_echo_guard().record_write(&full_path);
                if full_path.exists() {
                    fs::remove_file(&full_path)?;
                }
                write_frame_with(
                    &mut stream,
                    &Frame::Ack {
                        message: format!("Deleted {rel_path}"),
                    },
                    &mut cipher,
                )
                .await?;
                let _ = events
                    .send(CoreEvent::TransferActivity {
                        peer: peer_name.clone(),
                        direction: "del".into(),
                        rel_path,
                        bytes: 0,
                        total_bytes: 0,
                        completed: true,
                    })
                    .await;
            }
            Frame::FolderSyncMoveFile {
                folder_path,
                from_rel,
                to_rel,
            } => {
                if security.whitelist_only() && !peer_trusted {
                    write_frame_with(
                        &mut stream,
                        &Frame::Error {
                            message: "Device not paired / untrusted".into(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    continue;
                }
                let root = resolve_folder_sync_root(&folder_path, &receive_dir, &folders).await;
                let src_path = safe_join(&root, &from_rel)?;
                let dst_path = safe_join(&root, &to_rel)?;
                if let Some(parent) = dst_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                global_echo_guard().record_write(&src_path);
                global_echo_guard().record_write(&dst_path);
                if src_path.exists() {
                    if dst_path.exists() {
                        let _ = fs::remove_file(&dst_path);
                    }
                    fs::rename(&src_path, &dst_path)?;
                }
                write_frame_with(
                    &mut stream,
                    &Frame::Ack {
                        message: format!("Moved {from_rel} -> {to_rel}"),
                    },
                    &mut cipher,
                )
                .await?;
                let _ = events
                    .send(CoreEvent::TransferActivity {
                        peer: peer_name.clone(),
                        direction: "move".into(),
                        rel_path: to_rel,
                        bytes: 0,
                        total_bytes: 0,
                        completed: true,
                    })
                    .await;
            }
            _ => {}
        }
    }

    for (_, mut tr) in active_transfers.drain() {
        use std::io::Write;
        let _ = tr.file.flush();
        drop(tr.file);
        if !tr.is_resumable {
            let _ = fs::remove_file(&tr.part_path);
        }
    }

    let _ = stream.shutdown().await;
    Ok(())
}

/// Shared client helper: connects, negotiates X25519+ChaCha20 encryption, and exchanges `Hello`.
async fn connect_secure(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    timeout_secs: Option<u64>,
) -> Result<(TcpStream, SessionCipher, Option<Frame>)> {
    let mut stream = if let Some(secs) = timeout_secs {
        tokio::time::timeout(
            std::time::Duration::from_secs(secs),
            TcpStream::connect(addr),
        )
        .await
        .map_err(|_| LierError::Protocol(format!("Таймаут подключения к {addr}")))??
    } else {
        TcpStream::connect(addr).await?
    };
    tune_tcp_stream(&stream);

    let mut cipher = SessionCipher::Plain;
    let (c_sec, c_pub) = generate_ephemeral_keypair();
    write_frame_with(
        &mut stream,
        &Frame::KeyExchange { public_key: c_pub },
        &mut cipher,
    )
    .await?;

    let kex_reply = if let Some(secs) = timeout_secs {
        tokio::time::timeout(
            std::time::Duration::from_secs(secs),
            read_frame_with(&mut stream, &mut cipher),
        )
        .await
        .map_err(|_| LierError::Protocol("Таймаут ответа от узла".into()))??
    } else {
        read_frame_with(&mut stream, &mut cipher).await?
    };

    if let Some(Frame::KeyExchange { public_key: s_pub }) = kex_reply {
        let shared = derive_shared_secret(c_sec, &s_pub);
        cipher = SessionCipher::from_shared_secret(&shared, &c_pub, &s_pub, StreamRole::Client);
    }

    write_frame_with(
        &mut stream,
        &Frame::Hello {
            device_id: identity.device_id.clone(),
            device_name: identity.device_name.clone(),
            os: identity.os.clone(),
            fingerprint: identity.fingerprint.clone(),
            p2p_port: Some(DEFAULT_P2P_PORT),
        },
        &mut cipher,
    )
    .await?;

    let hello_reply = if let Some(secs) = timeout_secs {
        tokio::time::timeout(
            std::time::Duration::from_secs(secs),
            read_frame_with(&mut stream, &mut cipher),
        )
        .await
        .map_err(|_| LierError::Protocol("Таймаут ответа от узла".into()))??
    } else {
        read_frame_with(&mut stream, &mut cipher).await?
    };

    Ok((stream, cipher, hello_reply))
}

/// Pair with a remote peer using its 6-digit PIN (or QR PIN), returning the peer's trusted identity.
pub async fn pair_with_peer(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    pin: &str,
) -> Result<TrustedPeer> {
    let (mut stream, mut cipher, _) = connect_secure(addr, identity, Some(5)).await?;
    write_frame_with(
        &mut stream,
        &Frame::PairRequest {
            device_id: identity.device_id.clone(),
            device_name: identity.device_name.clone(),
            fingerprint: identity.fingerprint.clone(),
            pin: pin.trim().to_string(),
        },
        &mut cipher,
    )
    .await?;

    match read_frame_with(&mut stream, &mut cipher).await? {
        Some(Frame::PairResponse {
            accepted: true,
            device_id,
            device_name,
            fingerprint,
            ..
        }) => Ok(TrustedPeer {
            device_id,
            device_name,
            fingerprint,
            added_at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        }),
        Some(Frame::PairResponse {
            accepted: false,
            reason,
            ..
        }) => Err(LierError::Protocol(reason)),
        Some(Frame::Error { message }) => Err(LierError::Protocol(message)),
        _ => Err(LierError::Protocol("Unexpected pairing response".into())),
    }
}

#[derive(Debug, Clone)]
pub struct BatchItem {
    pub abs_path: PathBuf,
    pub rel_path: String,
    pub size: u64,
}

/// Expand any mix of files and folders into a flat list of `BatchItem`s for unlimited batch sending.
pub fn expand_paths_for_send(paths: &[PathBuf]) -> Result<Vec<BatchItem>> {
    let mut items = Vec::new();
    for path in paths {
        if path.is_file() {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_string();
            let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            items.push(BatchItem {
                abs_path: path.clone(),
                rel_path: name,
                size,
            });
        } else if path.is_dir() {
            let root_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("folder");
            for entry in walkdir::WalkDir::new(path)
                .follow_links(false)
                .into_iter()
                .filter_map(|e| e.ok())
            {
                if !entry.file_type().is_file() {
                    continue;
                }
                if let Ok(rel) = entry.path().strip_prefix(path) {
                    let rel_str =
                        format!("{}/{}", root_name, rel.to_string_lossy().replace('\\', "/"));
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    items.push(BatchItem {
                        abs_path: entry.path().to_path_buf(),
                        rel_path: rel_str,
                        size,
                    });
                }
            }
        }
    }
    Ok(items)
}

/// Send an unlimited number of files/folders over a single P2P connection (Quick Send batch).
pub async fn send_quick_batch<F>(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    paths: &[PathBuf],
    mut on_progress: F,
) -> Result<usize>
where
    F: FnMut(usize, usize, u64, u64, &str),
{
    let control = TransferControl::new();
    send_quick_batch_controlled(addr, identity, paths, &control, |p| {
        on_progress(
            p.file_index,
            p.total_files,
            p.total_sent_bytes,
            p.total_bytes,
            &p.rel_path,
        );
    })
    .await
}

/// Send files/folders with pause/resume/cancel control and per-file + batch progress telemetry.
pub async fn send_quick_batch_controlled<F>(
    addr: SocketAddr,
    identity: &DeviceIdentity,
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
    let total_bytes: u64 = items.iter().map(|i| i.size).sum();
    let total_files = items.len();

    let (mut stream, mut cipher, _) = connect_secure(addr, identity, None).await?;

    let mut sent_bytes_all = 0u64;
    let mut buf = vec![0u8; CHUNK_SIZE];

    for (idx, item) in items.iter().enumerate() {
        control.check_or_wait().await?;
        let sha256 = hash_file(&item.abs_path)?;
        let transfer_id = Uuid::new_v4().to_string();
        let file_name = item
            .abs_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();

        write_frame_with(
            &mut stream,
            &Frame::QuickSendOffer {
                transfer_id: transfer_id.clone(),
                file_name: file_name.clone(),
                rel_path: Some(item.rel_path.clone()),
                file_size: item.size,
                sha256,
                file_mtime: get_file_mtime(&item.abs_path),
            },
            &mut cipher,
        )
        .await?;

        match read_frame_with(&mut stream, &mut cipher).await? {
            Some(Frame::QuickSendAccept { accepted: true, .. }) => {}
            Some(Frame::QuickSendAccept {
                accepted: false, ..
            }) => {
                return Err(LierError::Protocol(
                    "Peer rejected transfer (declined by recipient or whitelist)".into(),
                ));
            }
            Some(Frame::Error { message }) => return Err(LierError::Protocol(message)),
            _ => return Err(LierError::Protocol("Unexpected response to offer".into())),
        }

        on_progress(TransferProgress {
            file_index: idx + 1,
            total_files,
            file_sent_bytes: 0,
            file_total_bytes: item.size,
            total_sent_bytes: sent_bytes_all,
            total_bytes,
            rel_path: item.rel_path.clone(),
        });

        let mut file = File::open(&item.abs_path)?;
        let mut offset = 0u64;
        loop {
            control.check_or_wait().await?;
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            write_frame_with(
                &mut stream,
                &Frame::FileChunk {
                    transfer_id: transfer_id.clone(),
                    offset,
                    data: buf[..n].to_vec(),
                },
                &mut cipher,
            )
            .await?;
            offset += n as u64;
            sent_bytes_all += n as u64;
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: offset,
                file_total_bytes: item.size,
                total_sent_bytes: sent_bytes_all,
                total_bytes,
                rel_path: item.rel_path.clone(),
            });
        }

        write_frame_with(
            &mut stream,
            &Frame::QuickSendDone { transfer_id },
            &mut cipher,
        )
        .await?;
        let _ = read_frame_with(&mut stream, &mut cipher).await?;
    }

    Ok(total_files)
}

/// Send a single file directly to a peer (Quick Send mode).
pub async fn send_quick_file<F>(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    file_path: &Path,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(u64, u64),
{
    let meta = fs::metadata(file_path)?;
    let file_size = meta.len();
    let file_name = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| LierError::Protocol("Invalid file name".into()))?
        .to_string();
    let sha256 = hash_file(file_path)?;
    let transfer_id = Uuid::new_v4().to_string();

    let (mut stream, mut cipher, _) = connect_secure(addr, identity, None).await?;

    write_frame_with(
        &mut stream,
        &Frame::QuickSendOffer {
            transfer_id: transfer_id.clone(),
            file_name,
            rel_path: None,
            file_size,
            sha256,
            file_mtime: get_file_mtime(file_path),
        },
        &mut cipher,
    )
    .await?;

    match read_frame_with(&mut stream, &mut cipher).await? {
        Some(Frame::QuickSendAccept { accepted: true, .. }) => {}
        Some(Frame::QuickSendAccept {
            accepted: false, ..
        }) => {
            return Err(LierError::Protocol(
                "Peer rejected transfer (check pairing/whitelist)".into(),
            ));
        }
        Some(Frame::Error { message }) => return Err(LierError::Protocol(message)),
        _ => return Err(LierError::Protocol("Unexpected response to offer".into())),
    }

    let mut file = File::open(file_path)?;
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut offset = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        write_frame_with(
            &mut stream,
            &Frame::FileChunk {
                transfer_id: transfer_id.clone(),
                offset,
                data: buf[..n].to_vec(),
            },
            &mut cipher,
        )
        .await?;
        offset += n as u64;
        on_progress(offset, file_size);
    }

    write_frame_with(
        &mut stream,
        &Frame::QuickSendDone { transfer_id },
        &mut cipher,
    )
    .await?;
    let _ = read_frame_with(&mut stream, &mut cipher).await?;
    Ok(())
}

/// Compare local folder against a remote peer's shared folder before syncing.
pub async fn compare_folder_with_peer(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    folder_id: &str,
    local_dir: &Path,
) -> Result<SyncPreview> {
    let (mut stream, mut cipher, _) = connect_secure(addr, identity, Some(5)).await?;

    write_frame_with(
        &mut stream,
        &Frame::SyncTreeRequest {
            folder_id: folder_id.to_string(),
        },
        &mut cipher,
    )
    .await?;

    let remote_tree = match read_frame_with(&mut stream, &mut cipher).await? {
        Some(Frame::SyncTreeResponse { tree, .. }) => tree,
        Some(Frame::Error { message }) => return Err(LierError::Protocol(message)),
        _ => return Err(LierError::Protocol("Expected SyncTreeResponse".into())),
    };

    let local_tree = build_merkle_tree(local_dir)?;
    Ok(preview_sync(&remote_tree, &local_tree))
}

/// Pull changed chunks from a remote peer's shared folder into `local_dir` using Merkle diff.
pub async fn sync_folder_from_peer(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    folder_id: &str,
    local_dir: &Path,
) -> Result<usize> {
    fs::create_dir_all(local_dir)?;
    let (mut stream, mut cipher, _) = connect_secure(addr, identity, Some(8)).await?;

    write_frame_with(
        &mut stream,
        &Frame::SyncTreeRequest {
            folder_id: folder_id.to_string(),
        },
        &mut cipher,
    )
    .await?;

    let remote_tree = match read_frame_with(&mut stream, &mut cipher).await? {
        Some(Frame::SyncTreeResponse { tree, .. }) => tree,
        Some(Frame::Error { message }) => return Err(LierError::Protocol(message)),
        _ => return Err(LierError::Protocol("Expected SyncTreeResponse".into())),
    };

    let local_tree = build_merkle_tree(local_dir)?;
    let diff = diff_trees(&remote_tree, &local_tree);

    for conflict_rel in &diff.conflicts {
        if let Ok(path) = safe_join(local_dir, conflict_rel) {
            let _ = create_conflict_copy(&path);
        }
    }

    let mut fetched = 0usize;
    for batch in diff.chunks_to_fetch.chunks(P2P_PIPELINE_WINDOW) {
        for (rel_path, chunk_index) in batch {
            write_frame_with(
                &mut stream,
                &Frame::SyncChunkRequest {
                    folder_id: folder_id.to_string(),
                    rel_path: rel_path.clone(),
                    chunk_index: *chunk_index,
                },
                &mut cipher,
            )
            .await?;
        }
        for (rel_path, chunk_index) in batch {
            if let Some(Frame::SyncChunkData {
                total_chunks,
                file_mtime,
                data,
                ..
            }) = read_frame_with(&mut stream, &mut cipher).await?
            {
                let dest = safe_join(local_dir, rel_path)?;
                write_chunk(&dest, *chunk_index, &data)?;
                if *chunk_index + 1 >= total_chunks && file_mtime > 0 {
                    let _ = set_file_mtime(&dest, file_mtime);
                    global_echo_guard().record_write(&dest);
                }
                fetched += 1;
            }
        }
    }

    Ok(fetched)
}

/// Push changed chunks from `local_dir` to a remote peer's shared folder.
pub async fn push_folder_to_peer(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    folder_id: &str,
    local_dir: &Path,
) -> Result<usize> {
    if !local_dir.exists() {
        return Ok(0);
    }
    let (mut stream, mut cipher, _) = connect_secure(addr, identity, Some(8)).await?;

    write_frame_with(
        &mut stream,
        &Frame::SyncTreeRequest {
            folder_id: folder_id.to_string(),
        },
        &mut cipher,
    )
    .await?;

    let remote_tree = match read_frame_with(&mut stream, &mut cipher).await? {
        Some(Frame::SyncTreeResponse { tree, .. }) => tree,
        Some(Frame::Error { message }) => return Err(LierError::Protocol(message)),
        _ => return Err(LierError::Protocol("Expected SyncTreeResponse".into())),
    };

    let local_tree = build_merkle_tree(local_dir)?;
    let diff = diff_trees(&local_tree, &remote_tree);
    let mut pushed = 0usize;

    let mut queued: Vec<(&String, usize)> = Vec::new();
    for (rel_path, chunk_index) in &diff.chunks_to_fetch {
        let full_path = safe_join(local_dir, rel_path)?;
        if full_path.exists() {
            queued.push((rel_path, *chunk_index));
        }
    }

    for batch in queued.chunks(P2P_PIPELINE_WINDOW) {
        for &(rel_path, chunk_index) in batch {
            let full_path = safe_join(local_dir, rel_path)?;
            let data = read_chunk(&full_path, chunk_index)?;
            let file_size = fs::metadata(&full_path).map(|m| m.len()).unwrap_or(0);
            let file_mtime = get_file_mtime(&full_path);
            let total_chunks = (((file_size as usize) + CHUNK_SIZE - 1) / CHUNK_SIZE.max(1)).max(1);
            write_frame_with(
                &mut stream,
                &Frame::SyncChunkData {
                    folder_id: folder_id.to_string(),
                    rel_path: rel_path.clone(),
                    chunk_index,
                    total_chunks,
                    file_mtime,
                    data,
                },
                &mut cipher,
            )
            .await?;
        }
        for _ in batch {
            match read_frame_with(&mut stream, &mut cipher).await? {
                Some(Frame::Ack { .. }) => pushed += 1,
                Some(Frame::Error { message }) => return Err(LierError::Protocol(message)),
                _ => {}
            }
        }
    }

    Ok(pushed)
}

/// Synchronize a folder according to its configured `SyncDirection`.
pub async fn sync_folder_by_direction(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    folder_id: &str,
    local_dir: &Path,
    direction: SyncDirection,
) -> Result<usize> {
    sync_folder_with_policy(
        addr,
        identity,
        folder_id,
        local_dir,
        direction,
        ConflictResolutionPolicy::KeepBothCopy,
    )
    .await
}

/// Synchronize a folder with an explicit `ConflictResolutionPolicy`.
pub async fn sync_folder_with_policy(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    folder_id: &str,
    local_dir: &Path,
    direction: SyncDirection,
    policy: ConflictResolutionPolicy,
) -> Result<usize> {
    match direction {
        SyncDirection::ReceiveOnly => {
            sync_folder_from_peer_with_policy(addr, identity, folder_id, local_dir, policy).await
        }
        SyncDirection::SendOnly => push_folder_to_peer(addr, identity, folder_id, local_dir).await,
        SyncDirection::Bidirectional => match policy {
            ConflictResolutionPolicy::KeepLocal => {
                let pushed = push_folder_to_peer(addr, identity, folder_id, local_dir).await?;
                let pulled =
                    sync_folder_from_peer_with_policy(addr, identity, folder_id, local_dir, policy)
                        .await?;
                Ok(pushed + pulled)
            }
            _ => {
                let pulled =
                    sync_folder_from_peer_with_policy(addr, identity, folder_id, local_dir, policy)
                        .await?;
                let pushed = push_folder_to_peer(addr, identity, folder_id, local_dir).await?;
                Ok(pulled + pushed)
            }
        },
    }
}

async fn sync_folder_from_peer_with_policy(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    folder_id: &str,
    local_dir: &Path,
    policy: ConflictResolutionPolicy,
) -> Result<usize> {
    fs::create_dir_all(local_dir)?;
    let (mut stream, mut cipher, _) = connect_secure(addr, identity, Some(8)).await?;

    write_frame_with(
        &mut stream,
        &Frame::SyncTreeRequest {
            folder_id: folder_id.to_string(),
        },
        &mut cipher,
    )
    .await?;

    let remote_tree = match read_frame_with(&mut stream, &mut cipher).await? {
        Some(Frame::SyncTreeResponse { tree, .. }) => tree,
        Some(Frame::Error { message }) => return Err(LierError::Protocol(message)),
        _ => return Err(LierError::Protocol("Expected SyncTreeResponse".into())),
    };

    let local_tree = build_merkle_tree(local_dir)?;
    let diff = diff_trees(&remote_tree, &local_tree);

    let skip_conflicts: HashSet<&str> = match policy {
        ConflictResolutionPolicy::KeepBothCopy => {
            for conflict_rel in &diff.conflicts {
                if let Ok(path) = safe_join(local_dir, conflict_rel) {
                    let _ = create_conflict_copy(&path);
                }
            }
            HashSet::new()
        }
        ConflictResolutionPolicy::KeepRemote => HashSet::new(),
        ConflictResolutionPolicy::KeepLocal => diff.conflicts.iter().map(|s| s.as_str()).collect(),
    };

    let mut fetched = 0usize;
    let to_fetch: Vec<(&String, usize)> = diff
        .chunks_to_fetch
        .iter()
        .filter(|(rel_path, _)| !skip_conflicts.contains(rel_path.as_str()))
        .map(|(r, idx)| (r, *idx))
        .collect();
    for batch in to_fetch.chunks(P2P_PIPELINE_WINDOW) {
        for &(rel_path, chunk_index) in batch {
            write_frame_with(
                &mut stream,
                &Frame::SyncChunkRequest {
                    folder_id: folder_id.to_string(),
                    rel_path: rel_path.clone(),
                    chunk_index,
                },
                &mut cipher,
            )
            .await?;
        }
        for &(rel_path, chunk_index) in batch {
            if let Some(Frame::SyncChunkData {
                total_chunks,
                file_mtime,
                data,
                ..
            }) = read_frame_with(&mut stream, &mut cipher).await?
            {
                let dest = safe_join(local_dir, rel_path)?;
                write_chunk(&dest, chunk_index, &data)?;
                if chunk_index + 1 >= total_chunks && file_mtime > 0 {
                    let _ = set_file_mtime(&dest, file_mtime);
                    global_echo_guard().record_write(&dest);
                }
                fetched += 1;
            }
        }
    }

    Ok(fetched)
}

/// Compare a local directory against any folder on a remote peer (one-time comparison).
pub async fn compare_folders_remote(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    local_dir: &Path,
    remote_dir: &str,
    compute_hash: bool,
    preset: SyncPreset,
) -> Result<ComparisonResult> {
    let (left_hash, left_files) = scan_folder(local_dir, compute_hash)?;
    let (mut stream, mut cipher, _) = connect_secure(addr, identity, Some(8)).await?;

    write_frame_with(
        &mut stream,
        &Frame::FolderSyncRequest {
            folder_path: remote_dir.to_string(),
            compute_hash,
        },
        &mut cipher,
    )
    .await?;

    let (right_hash, right_vec) = match read_frame_with(&mut stream, &mut cipher).await? {
        Some(Frame::FolderSyncResult { root_hash, files }) => (root_hash, files),
        Some(Frame::Error { message }) => return Err(LierError::Protocol(message)),
        _ => return Err(LierError::Protocol("Expected FolderSyncResult".into())),
    };

    let right_files: BTreeMap<String, FolderFileInfo> = right_vec
        .into_iter()
        .map(|f| (f.rel_path.clone(), f))
        .collect();

    Ok(compare_folders(
        &local_dir.display().to_string(),
        &left_hash,
        &left_files,
        remote_dir,
        &right_hash,
        &right_files,
        preset,
    ))
}

/// Execute planned folder sync actions between `local_dir` and a remote peer's `remote_dir`.
pub async fn execute_sync_remote<F>(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    local_dir: &Path,
    remote_dir: &str,
    items: &[ComparisonItem],
    control: &TransferControl,
    on_progress: F,
) -> Result<FolderSyncReport>
where
    F: FnMut(FolderSyncProgress),
{
    execute_sync_remote_tracked(
        addr,
        identity,
        local_dir,
        remote_dir,
        items,
        control,
        on_progress,
        |_| {},
    )
    .await
}

/// Execute planned remote folder sync actions while reporting each completed path for checkpointing.
#[allow(clippy::too_many_arguments)]
pub async fn execute_sync_remote_tracked<F, D>(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    local_dir: &Path,
    remote_dir: &str,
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
    if actionable.is_empty() {
        on_progress(FolderSyncProgress {
            done_items: 0,
            total_items: 0,
            current_path: String::new(),
            bytes_done: 0,
            total_bytes: 0,
        });
        return Ok(report);
    }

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

    // Phase A: metadata operations run on primary connection in order
    if !meta_items.is_empty() {
        let (mut stream, mut cipher, _) = connect_secure(addr, identity, None).await?;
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
            match eff {
                SyncAction::DeleteLeft => {
                    let local_path = safe_join(local_dir, &item.rel_path)?;
                    global_echo_guard().record_write(&local_path);
                    if local_path.exists() {
                        fs::remove_file(&local_path)?;
                        report.deleted_left += 1;
                    }
                    on_item_done(&item.rel_path);
                }
                SyncAction::DeleteRight => {
                    write_frame_with(
                        &mut stream,
                        &Frame::FolderSyncDeleteFile {
                            folder_path: remote_dir.to_string(),
                            rel_path: item.rel_path.clone(),
                        },
                        &mut cipher,
                    )
                    .await?;
                    match read_frame_with(&mut stream, &mut cipher).await? {
                        Some(Frame::Ack { .. }) => report.deleted_right += 1,
                        Some(Frame::Error { message }) => return Err(LierError::Protocol(message)),
                        _ => {
                            return Err(LierError::Protocol(
                                "Unexpected response to delete".into(),
                            ));
                        }
                    }
                    on_item_done(&item.rel_path);
                }
                SyncAction::MoveRight => {
                    let mut moved = false;
                    if let Some(ref legacy_rel) = item.legacy_right_path {
                        write_frame_with(
                            &mut stream,
                            &Frame::FolderSyncMoveFile {
                                folder_path: remote_dir.to_string(),
                                from_rel: legacy_rel.clone(),
                                to_rel: item.rel_path.clone(),
                            },
                            &mut cipher,
                        )
                        .await?;
                        match read_frame_with(&mut stream, &mut cipher).await? {
                            Some(Frame::Ack { .. }) => {
                                report.moved_right += 1;
                                moved = true;
                            }
                            Some(Frame::Error { message }) => {
                                return Err(LierError::Protocol(message));
                            }
                            _ => {
                                return Err(LierError::Protocol(
                                    "Unexpected response to move".into(),
                                ));
                            }
                        }
                    }
                    if !moved {
                        let local_path = safe_join(local_dir, &item.rel_path)?;
                        if local_path.is_file() {
                            push_folder_sync_file(
                                &mut stream,
                                &mut cipher,
                                remote_dir,
                                &item.rel_path,
                                &local_path,
                                control,
                            )
                            .await?;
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
    }

    // Phase B: parallel P2P worker pool (up to 4 concurrent persistent TLS/encrypted streams)
    if !transfer_items.is_empty() {
        let workers = 4usize.min(transfer_items.len());
        let queue = Arc::new(AsyncMutex::new(VecDeque::from(transfer_items)));
        let abort_flag = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = mpsc::unbounded_channel::<Result<(String, u64, u8)>>();
        let mut join_set = JoinSet::new();

        for _ in 0..workers {
            let q = Arc::clone(&queue);
            let abort = Arc::clone(&abort_flag);
            let tx_w = tx.clone();
            let ctrl_w = control.clone();
            let id_w = identity.clone();
            let ldir = local_dir.to_path_buf();
            let rdir = remote_dir.to_string();

            join_set.spawn(async move {
                let (mut stream, mut cipher, _) = match connect_secure(addr, &id_w, None).await {
                    Ok(conn) => conn,
                    Err(e) => {
                        let _ = tx_w.send(Err(e));
                        return;
                    }
                };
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
                    let eff = resolve_effective_action(&item);
                    let step = async {
                        let mut kind = 0u8;
                        let mut transferred = 0u64;
                        match eff {
                            SyncAction::CopyLeftToRight => {
                                let local_path = safe_join(&ldir, &item.rel_path)?;
                                if local_path.is_file() {
                                    push_folder_sync_file(
                                        &mut stream,
                                        &mut cipher,
                                        &rdir,
                                        &item.rel_path,
                                        &local_path,
                                        &ctrl_w,
                                    )
                                    .await?;
                                    transferred = item.left.as_ref().map(|f| f.size).unwrap_or(0);
                                    kind = 1;
                                }
                            }
                            SyncAction::CopyRightToLeft => {
                                let local_path = safe_join(&ldir, &item.rel_path)?;
                                let expected_remote =
                                    item.right.as_ref().map(|f| (f.size, f.mtime));
                                pull_folder_sync_file(
                                    &mut stream,
                                    &mut cipher,
                                    &rdir,
                                    &item.rel_path,
                                    &local_path,
                                    expected_remote,
                                    &ctrl_w,
                                )
                                .await?;
                                transferred = item.right.as_ref().map(|f| f.size).unwrap_or(0);
                                kind = 2;
                            }
                            SyncAction::KeepBoth => {
                                let local_path = safe_join(&ldir, &item.rel_path)?;
                                if local_path.exists()
                                    && let Some(conflict_path) = create_conflict_copy(&local_path)?
                                {
                                    global_echo_guard().record_write(&conflict_path);
                                    let conflict_rel = conflict_path
                                        .strip_prefix(&ldir)
                                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                                        .unwrap_or_else(|_| item.rel_path.clone());
                                    push_folder_sync_file(
                                        &mut stream,
                                        &mut cipher,
                                        &rdir,
                                        &conflict_rel,
                                        &conflict_path,
                                        &ctrl_w,
                                    )
                                    .await?;
                                }
                                let expected_remote =
                                    item.right.as_ref().map(|f| (f.size, f.mtime));
                                pull_folder_sync_file(
                                    &mut stream,
                                    &mut cipher,
                                    &rdir,
                                    &item.rel_path,
                                    &local_path,
                                    expected_remote,
                                    &ctrl_w,
                                )
                                .await?;
                                transferred = item.left.as_ref().map(|f| f.size).unwrap_or(0)
                                    + item.right.as_ref().map(|f| f.size).unwrap_or(0);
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
                let _ = stream.shutdown().await;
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

async fn resolve_folder_sync_root(
    requested: &str,
    receive_dir: &Path,
    folders: &SharedFolderRegistry,
) -> PathBuf {
    let trimmed = requested.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("inbox")
        || trimmed.eq_ignore_ascii_case("downloads")
    {
        return receive_dir.to_path_buf();
    }
    if let Some(mapped) = folders.get(trimmed).await {
        return mapped;
    }
    PathBuf::from(trimmed)
}

async fn push_folder_sync_file(
    stream: &mut TcpStream,
    cipher: &mut SessionCipher,
    remote_dir: &str,
    rel_path: &str,
    local_path: &Path,
    control: &TransferControl,
) -> Result<()> {
    control.check_or_wait().await?;
    let file_size = fs::metadata(local_path)?.len();
    let file_mtime = get_file_mtime(local_path);
    let sha256 = hash_file(local_path)?;
    write_frame_with(
        stream,
        &Frame::FolderSyncPushFile {
            folder_path: remote_dir.to_string(),
            rel_path: rel_path.to_string(),
            file_size,
            sha256,
            file_mtime,
            resume_offset: 0,
        },
        cipher,
    )
    .await?;

    let (transfer_id, resume_offset) = match read_frame_with(stream, cipher).await? {
        Some(Frame::QuickSendAccept {
            transfer_id,
            accepted: true,
            resume_offset,
        }) => (transfer_id, resume_offset.min(file_size)),
        Some(Frame::QuickSendAccept {
            accepted: false, ..
        }) => {
            return Err(LierError::Protocol(
                "Peer rejected folder sync file push".into(),
            ));
        }
        Some(Frame::Error { message }) => return Err(LierError::Protocol(message)),
        _ => {
            return Err(LierError::Protocol(
                "Unexpected response to push offer".into(),
            ));
        }
    };

    let mut file = File::open(local_path)?;
    if resume_offset > 0 {
        use std::io::Seek;
        file.seek(std::io::SeekFrom::Start(resume_offset))?;
    }
    let mut buf = vec![0u8; P2P_STREAM_CHUNK];
    let mut offset = resume_offset;
    loop {
        control.check_or_wait().await?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        write_frame_with(
            stream,
            &Frame::FileChunk {
                transfer_id: transfer_id.clone(),
                offset,
                data: buf[..n].to_vec(),
            },
            cipher,
        )
        .await?;
        offset += n as u64;
    }

    write_frame_with(stream, &Frame::QuickSendDone { transfer_id }, cipher).await?;
    match read_frame_with(stream, cipher).await? {
        Some(Frame::Ack { .. }) => Ok(()),
        Some(Frame::Error { message }) => Err(LierError::Protocol(message)),
        _ => Err(LierError::Protocol("Expected Ack after file push".into())),
    }
}

async fn pull_folder_sync_file(
    stream: &mut TcpStream,
    cipher: &mut SessionCipher,
    remote_dir: &str,
    rel_path: &str,
    local_dest: &Path,
    expected_remote: Option<(u64, i64)>,
    control: &TransferControl,
) -> Result<()> {
    control.check_or_wait().await?;
    if let Some(parent) = local_dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = temp_part_path(local_dest);
    let meta_path = part_meta_path(&tmp_path);
    global_echo_guard().record_write(&tmp_path);
    global_echo_guard().record_write(local_dest);

    let existing_len = fs::metadata(&tmp_path).map(|m| m.len()).unwrap_or(0);
    let can_resume = existing_len > 0
        && expected_remote.is_some_and(|(sz, mt)| {
            existing_len <= sz
                && fs::read_to_string(&meta_path)
                    .map(|s| s.trim() == format!("{sz}:{mt}"))
                    .unwrap_or(false)
        });
    let resume_offset = if can_resume { existing_len } else { 0 };

    write_frame_with(
        stream,
        &Frame::FolderSyncPullFile {
            folder_path: remote_dir.to_string(),
            rel_path: rel_path.to_string(),
            resume_offset,
        },
        cipher,
    )
    .await?;

    let (transfer_id, expected_sha, remote_size, file_mtime) =
        match read_frame_with(stream, cipher).await? {
            Some(Frame::QuickSendOffer {
                transfer_id,
                sha256,
                file_size,
                file_mtime,
                ..
            }) => (transfer_id, sha256, file_size, file_mtime),
            Some(Frame::Error { message }) => return Err(LierError::Protocol(message)),
            _ => return Err(LierError::Protocol("Expected file offer on pull".into())),
        };

    let _ = fs::write(&meta_path, format!("{remote_size}:{file_mtime}"));
    {
        use std::io::{BufWriter, Seek, Write};
        let raw_file = if resume_offset > 0 {
            let mut f = fs::OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .open(&tmp_path)?;
            f.seek(std::io::SeekFrom::Start(resume_offset))?;
            f
        } else {
            File::create(&tmp_path)?
        };
        let mut out = BufWriter::with_capacity(P2P_STREAM_CHUNK, raw_file);
        let mut first_chunk = true;
        loop {
            control.check_or_wait().await?;
            match read_frame_with(stream, cipher).await? {
                Some(Frame::FileChunk {
                    transfer_id: tid,
                    offset,
                    data,
                }) if tid == transfer_id => {
                    if first_chunk && offset == 0 && resume_offset > 0 {
                        // Remote restarted from 0 (older peer without resume support)
                        out.flush()?;
                        out.get_mut().set_len(0)?;
                        out.get_mut().seek(std::io::SeekFrom::Start(0))?;
                    }
                    first_chunk = false;
                    global_echo_guard().record_write(&tmp_path);
                    out.write_all(&data)?;
                }
                Some(Frame::QuickSendDone { transfer_id: tid }) if tid == transfer_id => {
                    out.flush()?;
                    break;
                }
                Some(Frame::Error { message }) => {
                    let _ = out.flush();
                    drop(out);
                    let _ = fs::remove_file(&tmp_path);
                    let _ = fs::remove_file(&meta_path);
                    return Err(LierError::Protocol(message));
                }
                _ => {
                    let _ = out.flush();
                    // Keep tmp_path + meta_path on unexpected EOF/network disconnect so it can resume!
                    return Err(LierError::Protocol("Unexpected frame during pull".into()));
                }
            }
        }
    }

    let actual_sha = hash_file(&tmp_path)?;
    if !expected_sha.is_empty() && actual_sha != expected_sha {
        let _ = fs::remove_file(&tmp_path);
        let _ = fs::remove_file(&meta_path);
        return Err(LierError::IntegrityMismatch(rel_path.to_string()));
    }
    let _ = fs::remove_file(&meta_path);
    promote_part_file(&tmp_path, local_dest, file_mtime)?;
    Ok(())
}

/// Measure round-trip connectivity and retrieve remote peer name/OS via `Hello` handshake.
pub async fn ping_peer(
    addr: SocketAddr,
    identity: &DeviceIdentity,
) -> Result<(String, String, u128)> {
    let started = std::time::Instant::now();
    let (_, _, hello) = connect_secure(addr, identity, Some(4)).await?;
    match hello {
        Some(Frame::Hello {
            device_name, os, ..
        }) => {
            let ms = started.elapsed().as_millis();
            Ok((device_name, os, ms))
        }
        _ => Err(LierError::Protocol("Неожиданный ответ от узла".into())),
    }
}

#[derive(Debug, Clone)]
pub enum RemoteClipboardPayload {
    Text {
        sender_name: String,
        sha256: String,
        text: String,
    },
    Image {
        sender_name: String,
        sha256: String,
        width: u32,
        height: u32,
        png_bytes: Vec<u8>,
    },
}

/// Pull either text or PNG image from a remote peer's clipboard.
pub async fn fetch_clipboard_payload_from_peer(
    addr: SocketAddr,
    identity: &DeviceIdentity,
) -> Result<RemoteClipboardPayload> {
    let (mut stream, mut cipher, _) = connect_secure(addr, identity, Some(6)).await?;
    write_frame_with(&mut stream, &Frame::ClipboardPullRequest, &mut cipher).await?;
    match read_frame_with(&mut stream, &mut cipher).await? {
        Some(Frame::ClipboardPullResponse {
            sender_name,
            sha256,
            text,
        }) => Ok(RemoteClipboardPayload::Text {
            sender_name,
            sha256,
            text,
        }),
        Some(Frame::ClipboardImageResponse {
            sender_name,
            sha256,
            width,
            height,
            png_bytes,
        }) => Ok(RemoteClipboardPayload::Image {
            sender_name,
            sha256,
            width,
            height,
            png_bytes,
        }),
        Some(Frame::Error { message }) => Err(LierError::Protocol(message)),
        _ => Err(LierError::Protocol(
            "Неожиданный ответ на запрос буфера".into(),
        )),
    }
}

/// Pull the current clipboard text from a remote peer on demand.
pub async fn fetch_clipboard_from_peer(
    addr: SocketAddr,
    identity: &DeviceIdentity,
) -> Result<(String, String, String)> {
    match fetch_clipboard_payload_from_peer(addr, identity).await? {
        RemoteClipboardPayload::Text {
            sender_name,
            sha256,
            text,
        } => Ok((sender_name, sha256, text)),
        RemoteClipboardPayload::Image { .. } => Ok((String::new(), String::new(), String::new())),
    }
}

/// Push clipboard PNG image to a peer.
pub async fn send_clipboard_image_png(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    width: u32,
    height: u32,
    png_bytes: Vec<u8>,
) -> Result<()> {
    let (mut stream, mut cipher, _) = connect_secure(addr, identity, Some(8)).await?;
    let sha256 = hash_bytes(&png_bytes);
    write_frame_with(
        &mut stream,
        &Frame::ClipboardImagePush {
            sender_id: identity.device_id.clone(),
            sender_name: identity.device_name.clone(),
            sha256,
            width,
            height,
            png_bytes,
        },
        &mut cipher,
    )
    .await?;
    match read_frame_with(&mut stream, &mut cipher).await? {
        Some(Frame::Error { message }) => Err(LierError::Protocol(message)),
        _ => Ok(()),
    }
}

/// Push clipboard text to a peer.
pub async fn send_clipboard_text(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    text: &str,
) -> Result<()> {
    let (mut stream, mut cipher, _) = connect_secure(addr, identity, Some(5)).await?;
    let sha256 = hash_bytes(text.as_bytes());
    write_frame_with(
        &mut stream,
        &Frame::ClipboardPush {
            sender_id: identity.device_id.clone(),
            sender_name: identity.device_name.clone(),
            sha256,
            text: text.to_string(),
        },
        &mut cipher,
    )
    .await?;
    match read_frame_with(&mut stream, &mut cipher).await? {
        Some(Frame::Error { message }) => Err(LierError::Protocol(message)),
        _ => Ok(()),
    }
}

fn unique_dest_path(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = Path::new(name).extension().and_then(|e| e.to_str());
    for i in 1..1000 {
        let numbered = match ext {
            Some(e) => format!("{stem}_{i}.{e}"),
            None => format!("{stem}_{i}"),
        };
        let p = dir.join(numbered);
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{}_{}", Uuid::new_v4(), name))
}

fn safe_join(root: &Path, rel: &str) -> Result<PathBuf> {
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
    use std::net::{IpAddr, Ipv4Addr};

    fn test_identity(name: &str) -> DeviceIdentity {
        DeviceIdentity {
            device_id: Uuid::new_v4().to_string(),
            device_name: name.to_string(),
            os: "test".to_string(),
            fingerprint: "0123456789abcdef".to_string(),
        }
    }

    #[tokio::test]
    async fn quick_batch_controlled_transfers_and_supports_cancel() {
        let base = std::env::temp_dir().join(format!("liersync_tx_{}", Uuid::new_v4()));
        let rx_dir = base.join("rx");
        let src_dir = base.join("src");
        fs::create_dir_all(&rx_dir).unwrap();
        fs::create_dir_all(&src_dir).unwrap();

        let payload = vec![0xABu8; CHUNK_SIZE * 3 + 500];
        let src_file = src_dir.join("big.bin");
        fs::write(&src_file, &payload).unwrap();

        let (ev_tx, mut ev_rx) = mpsc::channel(16);
        let addr = start_p2p_server_with_options(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            test_identity("Server"),
            rx_dir.clone(),
            SharedFolderRegistry::new(),
            ClipboardGuard::new(10),
            DiscoveryService::new(),
            SecurityManager::new(SecurityPolicy::default()),
            ServerOptions::default(),
            ev_tx,
        )
        .await
        .unwrap();

        // 1. Successful controlled transfer
        let ctrl_ok = TransferControl::new();
        let mut progress_count = 0usize;
        let sent = send_quick_batch_controlled(
            addr,
            &test_identity("Client"),
            &[src_file.clone()],
            &ctrl_ok,
            |_| {
                progress_count += 1;
            },
        )
        .await
        .unwrap();
        assert_eq!(sent, 1);
        assert!(progress_count >= 4);
        let ev = tokio::time::timeout(std::time::Duration::from_secs(3), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(ev, CoreEvent::IncomingFile { bytes, .. } if bytes == payload.len() as u64)
        );
        assert_eq!(fs::read(rx_dir.join("big.bin")).unwrap(), payload);

        // 2. Cancelled mid-transfer
        let ctrl_cancel = TransferControl::new();
        let ctrl_trigger = ctrl_cancel.clone();
        let res = send_quick_batch_controlled(
            addr,
            &test_identity("Client"),
            &[src_file],
            &ctrl_cancel,
            move |p| {
                if p.file_sent_bytes > 0 {
                    ctrl_trigger.cancel();
                }
            },
        )
        .await;
        assert!(matches!(res, Err(LierError::Cancelled)));

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn confirm_incoming_files_accepts_and_rejects_offers() {
        let base = std::env::temp_dir().join(format!("liersync_confirm_{}", Uuid::new_v4()));
        let rx_dir = base.join("rx");
        let src_dir = base.join("src");
        fs::create_dir_all(&rx_dir).unwrap();
        fs::create_dir_all(&src_dir).unwrap();

        let src_file = src_dir.join("hello.txt");
        fs::write(&src_file, b"confirm me").unwrap();

        let (ev_tx, mut ev_rx) = mpsc::channel(16);
        let opts = ServerOptions {
            confirm_incoming_files: Arc::new(AtomicBool::new(true)),
            ..Default::default()
        };
        let addr = start_p2p_server_with_options(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            test_identity("Server"),
            rx_dir.clone(),
            SharedFolderRegistry::new(),
            ClipboardGuard::new(10),
            DiscoveryService::new(),
            SecurityManager::new(SecurityPolicy::default()),
            opts,
            ev_tx,
        )
        .await
        .unwrap();

        // Responder task: rejects first offer, accepts second offer
        let responder_task = tokio::spawn(async move {
            let mut count = 0;
            while let Some(ev) = ev_rx.recv().await {
                if let CoreEvent::IncomingTransferRequest { responder, .. } = ev {
                    count += 1;
                    let accept = count >= 2;
                    if let Ok(mut guard) = responder.lock() {
                        if let Some(tx) = guard.take() {
                            let _ = tx.send(accept);
                        }
                    }
                    if accept {
                        break;
                    }
                }
            }
        });

        let client = test_identity("Client");
        let rejected =
            send_quick_batch(addr, &client, &[src_file.clone()], |_, _, _, _, _| {}).await;
        assert!(rejected.is_err());
        assert!(!rx_dir.join("hello.txt").exists());

        let accepted = send_quick_batch(addr, &client, &[src_file], |_, _, _, _, _| {}).await;
        assert_eq!(accepted.unwrap(), 1);
        assert_eq!(fs::read(rx_dir.join("hello.txt")).unwrap(), b"confirm me");
        let _ = responder_task.await;

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn incoming_policy_trusted_only_prompts_unknown_and_auto_accepts_trusted() {
        let base = std::env::temp_dir().join(format!("liersync_trusted_{}", Uuid::new_v4()));
        let rx_dir = base.join("rx");
        let src_dir = base.join("src");
        fs::create_dir_all(&rx_dir).unwrap();
        fs::create_dir_all(&src_dir).unwrap();
        let src_file = src_dir.join("secret.txt");
        fs::write(&src_file, b"trusted payload").unwrap();

        let trusted_client = test_identity("TrustedPhone");
        let mut unknown_client = test_identity("StrangerLaptop");
        unknown_client.fingerprint = "fedcba9876543210".into();
        let sec = SecurityManager::new(SecurityPolicy {
            encrypt_transport: true,
            whitelist_only: false,
            pairing_pin: "123456".into(),
            trusted_peers: vec![TrustedPeer {
                device_id: trusted_client.device_id.clone(),
                device_name: trusted_client.device_name.clone(),
                fingerprint: trusted_client.fingerprint.clone(),
                added_at: "2026-12-08".into(),
            }],
        });

        let (ev_tx, mut ev_rx) = mpsc::channel(16);
        let opts = ServerOptions {
            confirm_incoming_files: Arc::new(AtomicBool::new(true)),
            incoming_policy: Arc::new(AtomicU8::new(IncomingTransferPolicy::TrustedOnly.as_u8())),
        };
        let addr = start_p2p_server_with_options(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            test_identity("Server"),
            rx_dir.clone(),
            SharedFolderRegistry::new(),
            ClipboardGuard::new(10),
            DiscoveryService::new(),
            sec,
            opts,
            ev_tx,
        )
        .await
        .unwrap();

        let prompt_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let prompt_count_bg = Arc::clone(&prompt_count);
        let responder_task = tokio::spawn(async move {
            while let Some(ev) = ev_rx.recv().await {
                if let CoreEvent::IncomingTransferRequest {
                    peer_trusted,
                    responder,
                    ..
                } = ev
                {
                    assert!(!peer_trusted);
                    prompt_count_bg.fetch_add(1, Ordering::Relaxed);
                    if let Ok(mut guard) = responder.lock()
                        && let Some(tx) = guard.take()
                    {
                        let _ = tx.send(false); // reject unknown sender
                    }
                    break;
                }
            }
        });

        // 1. Trusted peer is accepted without prompting
        let ok_trusted = send_quick_batch(
            addr,
            &trusted_client,
            &[src_file.clone()],
            |_, _, _, _, _| {},
        )
        .await
        .unwrap();
        assert_eq!(ok_trusted, 1);
        assert_eq!(prompt_count.load(Ordering::Relaxed), 0);

        // 2. Unknown peer triggers IncomingTransferRequest and gets rejected
        let res_unknown =
            send_quick_batch(addr, &unknown_client, &[src_file], |_, _, _, _, _| {}).await;
        assert!(res_unknown.is_err());
        let _ = responder_task.await;
        assert_eq!(prompt_count.load(Ordering::Relaxed), 1);

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn sync_folder_with_policy_handles_keep_local_and_keep_remote() {
        let base = std::env::temp_dir().join(format!("liersync_pol_{}", Uuid::new_v4()));
        let remote_dir = base.join("remote");
        let local_dir = base.join("local");
        fs::create_dir_all(&remote_dir).unwrap();
        fs::create_dir_all(&local_dir).unwrap();

        // Write remote first (older mtime), then local (newer mtime) to simulate conflict candidate
        fs::write(remote_dir.join("doc.txt"), b"remote-version").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        fs::write(local_dir.join("doc.txt"), b"local-newer").unwrap();

        let reg = SharedFolderRegistry::new();
        reg.register("docs".into(), remote_dir.clone()).await;

        let (ev_tx, _ev_rx) = mpsc::channel(16);
        let addr = start_p2p_server_with_options(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            test_identity("Server"),
            base.join("rx"),
            reg,
            ClipboardGuard::new(10),
            DiscoveryService::new(),
            SecurityManager::new(SecurityPolicy::default()),
            ServerOptions::default(),
            ev_tx,
        )
        .await
        .unwrap();

        let client = test_identity("Client");
        // KeepLocal should preserve local content and not create .sync-conflict copy
        sync_folder_with_policy(
            addr,
            &client,
            "docs",
            &local_dir,
            SyncDirection::ReceiveOnly,
            ConflictResolutionPolicy::KeepLocal,
        )
        .await
        .unwrap();
        assert_eq!(fs::read(local_dir.join("doc.txt")).unwrap(), b"local-newer");

        // KeepRemote should overwrite local with remote content without creating .sync-conflict copy
        sync_folder_with_policy(
            addr,
            &client,
            "docs",
            &local_dir,
            SyncDirection::ReceiveOnly,
            ConflictResolutionPolicy::KeepRemote,
        )
        .await
        .unwrap();
        assert_eq!(
            fs::read(local_dir.join("doc.txt")).unwrap(),
            b"remote-version"
        );
        let conflict_files: Vec<_> = fs::read_dir(&local_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".sync-conflict-"))
            .collect();
        assert!(conflict_files.is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn remote_folder_sync_compares_pulls_pushes_and_deletes() {
        let base = std::env::temp_dir().join(format!("liersync_fsync_{}", Uuid::new_v4()));
        let remote_dir = base.join("remote");
        let local_dir = base.join("local");
        fs::create_dir_all(remote_dir.join("sub")).unwrap();
        fs::create_dir_all(local_dir.join("sub")).unwrap();

        fs::write(local_dir.join("same.txt"), b"identical-content").unwrap();
        fs::write(remote_dir.join("same.txt"), b"identical-content").unwrap();
        fs::write(local_dir.join("only_local.txt"), b"push-me-to-remote").unwrap();
        fs::write(remote_dir.join("sub/only_remote.txt"), b"pull-me-to-local").unwrap();
        fs::write(remote_dir.join("stale_remote.txt"), b"delete-me").unwrap();

        let reg = SharedFolderRegistry::new();
        reg.register("workspace".into(), remote_dir.clone()).await;

        let (ev_tx, mut ev_rx) = mpsc::channel(16);
        let addr = start_p2p_server_with_options(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            test_identity("Server"),
            base.join("rx"),
            reg,
            ClipboardGuard::new(10),
            DiscoveryService::new(),
            SecurityManager::new(SecurityPolicy::default()),
            ServerOptions::default(),
            ev_tx,
        )
        .await
        .unwrap();

        let client = test_identity("Client");
        let mut cmp = compare_folders_remote(
            addr,
            &client,
            &local_dir,
            "workspace",
            true,
            SyncPreset::TwoWay,
        )
        .await
        .unwrap();

        let counts = cmp.counts();
        assert_eq!(counts.identical, 1);
        assert_eq!(counts.only_left, 1);
        assert_eq!(counts.only_right, 2);

        // Customize actions: push only_local.txt, pull sub/only_remote.txt, delete stale_remote.txt
        for item in &mut cmp.items {
            if item.rel_path == "stale_remote.txt" {
                item.action = SyncAction::DeleteRight;
            }
        }

        let report = execute_sync_remote(
            addr,
            &client,
            &local_dir,
            "workspace",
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
            fs::read(remote_dir.join("only_local.txt")).unwrap(),
            b"push-me-to-remote"
        );
        assert_eq!(
            fs::read(local_dir.join("sub/only_remote.txt")).unwrap(),
            b"pull-me-to-local"
        );
        assert!(!remote_dir.join("stale_remote.txt").exists());

        // Repeat compare must be 100% identical (no mtime drift / no echo re-sync)
        let cmp2 = compare_folders_remote(
            addr,
            &client,
            &local_dir,
            "workspace",
            true,
            SyncPreset::TwoWay,
        )
        .await
        .unwrap();
        assert_eq!(cmp2.counts().actionable, 0);

        let mut saw_transfer_activity = false;
        while let Ok(ev) = ev_rx.try_recv() {
            if matches!(
                ev,
                CoreEvent::TransferActivity {
                    completed: true,
                    ..
                }
            ) {
                saw_transfer_activity = true;
            }
        }
        assert!(saw_transfer_activity);

        let _ = fs::remove_dir_all(&base);
    }
}
