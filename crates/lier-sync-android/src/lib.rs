// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jboolean, jint, jstring};
use lier_sync_core::{
    ClipboardGuard, ComparisonItem, ConflictResolutionPolicy, CoreEvent, DEFAULT_P2P_PORT,
    DeviceIdentity, DiscoveryService, FtpServerConfig, FtpServerEvent, FtpServerHandle,
    FtpTargetConfig, IncomingTransferPolicy, LegacyFilePolicy, RemoteClipboardPayload,
    SecurityManager, SecurityPolicy, ServerOptions, SharedFolderRegistry, SyncCheckpoint,
    SyncDirection, SyncEndpoint, SyncPreset, SyncResumeTarget, TransferControl, TrustedPeer,
    build_pairing_uri, compare_folder_with_peer, compare_folders_ftp, compare_folders_local_smart,
    compare_folders_remote, compare_shared_folder_endpoint, detect_local_ipv4s,
    execute_sync_resumable, fetch_clipboard_payload_from_peer, generate_qr_png, global_echo_guard,
    pair_with_peer, parse_pairing_uri, ping_peer, pull_quick_ftp_controlled,
    pull_quick_local_controlled, send_clipboard_image_png, send_clipboard_text, send_quick_batch,
    send_quick_ftp_controlled, send_quick_local_controlled, start_ftp_server_with_events,
    start_p2p_server_with_options, sync_folder_by_direction, sync_shared_folder_endpoint,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, Default, Serialize)]
struct LiveSyncProgressDto {
    running: bool,
    paused: bool,
    waiting_network: bool,
    done_items: usize,
    total_items: usize,
    bytes_done: u64,
    total_bytes: u64,
    speed_bps: u64,
    current_path: String,
}

struct AndroidNodeState {
    rt: Runtime,
    app_files_dir: PathBuf,
    identity: DeviceIdentity,
    p2p_port: u16,
    receive_dir: PathBuf,
    discovery: DiscoveryService,
    folders: SharedFolderRegistry,
    clipboard_guard: ClipboardGuard,
    security: SecurityManager,
    events: Arc<Mutex<Vec<MobileEventDto>>>,
    ftp_server: Mutex<Option<FtpServerHandle>>,
    sync_control: Mutex<Option<TransferControl>>,
    sync_progress: Arc<Mutex<LiveSyncProgressDto>>,
    confirm_incoming_files: Arc<AtomicBool>,
    incoming_policy: Arc<AtomicU8>,
    pending_incoming: Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind")]
enum MobileEventDto {
    IncomingTransferRequest {
        transfer_id: String,
        from_peer: String,
        peer_trusted: bool,
        medium: String,
        file_name: String,
        rel_path: Option<String>,
        file_size: u64,
    },
    IncomingFile {
        from_peer: String,
        file_name: String,
        rel_path: Option<String>,
        saved_path: String,
        bytes: u64,
    },
    ClipboardReceived {
        from_peer: String,
        text_preview: String,
        full_text: String,
    },
    ClipboardImageReceived {
        from_peer: String,
        width: u32,
        height: u32,
        png_path: String,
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
    PeerPaired {
        device_id: String,
        device_name: String,
        fingerprint: String,
        added_at: String,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize)]
struct NodeInfoDto {
    device_id: String,
    device_name: String,
    fingerprint: String,
    os: String,
    p2p_port: u16,
    receive_dir: String,
    local_ips: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct PeerDto {
    device_id: String,
    device_name: String,
    os: String,
    addr: String,
}

#[derive(Debug, Clone, Serialize)]
struct ChannelDto {
    medium: String,
    available: bool,
    endpoint_hint: String,
    bandwidth_note: String,
}

static NODE: OnceLock<Arc<AndroidNodeState>> = OnceLock::new();
static INIT_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn jstr(env: &mut JNIEnv<'_>, s: &JString<'_>) -> String {
    env.get_string(s)
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn ret_jstr(env: &mut JNIEnv<'_>, val: &str) -> jstring {
    env.new_string(val)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_initNode(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    app_files_dir: JString<'_>,
    receive_dir: JString<'_>,
    device_name: JString<'_>,
) -> jstring {
    let files_dir = PathBuf::from(jstr(&mut env, &app_files_dir));
    let rx_dir = PathBuf::from(jstr(&mut env, &receive_dir));
    let dev_name = jstr(&mut env, &device_name);

    let _init_guard = INIT_LOCK.get_or_init(|| Mutex::new(())).lock().unwrap();
    if let Some(existing) = NODE.get() {
        let info = NodeInfoDto {
            device_id: existing.identity.device_id.clone(),
            device_name: existing.identity.device_name.clone(),
            fingerprint: existing.identity.fingerprint.clone(),
            os: existing.identity.os.clone(),
            p2p_port: existing.p2p_port,
            receive_dir: existing.receive_dir.display().to_string(),
            local_ips: detect_local_ipv4s()
                .into_iter()
                .map(|ip| ip.to_string())
                .collect(),
        };
        return ret_jstr(&mut env, &serde_json::to_string(&info).unwrap_or_default());
    }

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => return ret_jstr(&mut env, &format!("{{\"error\":\"{e}\"}}")),
    };

    let identity_path = files_dir.join("identity.json");
    let identity = match DeviceIdentity::load_or_create_in(&identity_path, Some(dev_name)) {
        Ok(id) => id,
        Err(e) => return ret_jstr(&mut env, &format!("{{\"error\":\"{e}\"}}")),
    };

    let folders = SharedFolderRegistry::new();
    let clipboard_guard = ClipboardGuard::new(60);
    let discovery = DiscoveryService::new();
    let security = SecurityManager::new(SecurityPolicy::default());
    let confirm_incoming_files = Arc::new(AtomicBool::new(true));
    let incoming_policy = Arc::new(AtomicU8::new(IncomingTransferPolicy::AskAlways.as_u8()));
    let server_options = ServerOptions {
        confirm_incoming_files: Arc::clone(&confirm_incoming_files),
        incoming_policy: Arc::clone(&incoming_policy),
    };
    let pending_incoming: Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let (core_tx, mut core_rx) = mpsc::channel::<CoreEvent>(128);

    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), DEFAULT_P2P_PORT);
    let bound_port = rt.block_on(async {
        match start_p2p_server_with_options(
            bind_addr,
            identity.clone(),
            rx_dir.clone(),
            folders.clone(),
            clipboard_guard.clone(),
            discovery.clone(),
            security.clone(),
            server_options.clone(),
            core_tx.clone(),
        )
        .await
        {
            Ok(a) => a.port(),
            Err(_) => {
                let fallback = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
                start_p2p_server_with_options(
                    fallback,
                    identity.clone(),
                    rx_dir.clone(),
                    folders.clone(),
                    clipboard_guard.clone(),
                    discovery.clone(),
                    security.clone(),
                    server_options,
                    core_tx,
                )
                .await
                .map(|a| a.port())
                .unwrap_or(DEFAULT_P2P_PORT)
            }
        }
    });

    {
        let _enter = rt.enter();
        let _ = discovery.start(identity.clone(), bound_port);
    }

    let events = Arc::new(Mutex::new(Vec::new()));
    let events_sink = Arc::clone(&events);
    let pending_sink = Arc::clone(&pending_incoming);
    let rx_dir_ev = rx_dir.clone();
    rt.spawn(async move {
        while let Some(ev) = core_rx.recv().await {
            let dto = match ev {
                CoreEvent::IncomingFile {
                    from_peer,
                    file_name,
                    rel_path,
                    saved_path,
                    bytes,
                } => MobileEventDto::IncomingFile {
                    from_peer,
                    file_name,
                    rel_path,
                    saved_path: saved_path.display().to_string(),
                    bytes,
                },
                CoreEvent::ClipboardReceived {
                    from_peer,
                    preview,
                    full_text,
                } => MobileEventDto::ClipboardReceived {
                    from_peer,
                    text_preview: preview,
                    full_text,
                },
                CoreEvent::ClipboardImageReceived {
                    from_peer,
                    width,
                    height,
                    png_bytes,
                    ..
                } => {
                    let fname = format!(
                        "clip_{}.png",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_nanos())
                            .unwrap_or(0)
                    );
                    let path = rx_dir_ev.join(fname);
                    let _ = std::fs::write(&path, &png_bytes);
                    MobileEventDto::ClipboardImageReceived {
                        from_peer,
                        width,
                        height,
                        png_path: path.display().to_string(),
                    }
                }
                CoreEvent::SyncActivity { folder_id, message } => {
                    MobileEventDto::SyncActivity { folder_id, message }
                }
                CoreEvent::TransferActivity {
                    peer,
                    direction,
                    rel_path,
                    bytes,
                    total_bytes,
                    completed,
                } => MobileEventDto::TransferActivity {
                    peer,
                    direction,
                    rel_path,
                    bytes,
                    total_bytes,
                    completed,
                },
                CoreEvent::PeerPaired(peer) => MobileEventDto::PeerPaired {
                    device_id: peer.device_id,
                    device_name: peer.device_name,
                    fingerprint: peer.fingerprint,
                    added_at: peer.added_at,
                },
                CoreEvent::Error(message) => MobileEventDto::Error { message },
                CoreEvent::IncomingTransferRequest {
                    transfer_id,
                    from_peer,
                    peer_trusted,
                    medium,
                    file_name,
                    rel_path,
                    file_size,
                    responder,
                } => {
                    if let Ok(mut guard) = responder.lock()
                        && let Some(tx) = guard.take()
                        && let Ok(mut map) = pending_sink.lock()
                    {
                        map.insert(transfer_id.clone(), tx);
                    }
                    MobileEventDto::IncomingTransferRequest {
                        transfer_id,
                        from_peer,
                        peer_trusted,
                        medium,
                        file_name,
                        rel_path,
                        file_size,
                    }
                }
            };
            if let Ok(mut list) = events_sink.lock() {
                list.push(dto);
            }
        }
    });

    let info = NodeInfoDto {
        device_id: identity.device_id.clone(),
        device_name: identity.device_name.clone(),
        fingerprint: identity.fingerprint.clone(),
        os: identity.os.clone(),
        p2p_port: bound_port,
        receive_dir: rx_dir.display().to_string(),
        local_ips: detect_local_ipv4s()
            .into_iter()
            .map(|ip| ip.to_string())
            .collect(),
    };

    let _ = NODE.set(Arc::new(AndroidNodeState {
        rt,
        app_files_dir: files_dir,
        identity,
        p2p_port: bound_port,
        receive_dir: rx_dir,
        discovery,
        folders,
        clipboard_guard,
        security,
        events,
        ftp_server: Mutex::new(None),
        sync_control: Mutex::new(None),
        sync_progress: Arc::new(Mutex::new(LiveSyncProgressDto::default())),
        confirm_incoming_files,
        incoming_policy,
        pending_incoming,
    }));

    ret_jstr(&mut env, &serde_json::to_string(&info).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_setExtraLanIpsJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    ips_json: JString<'_>,
) {
    let raw = jstr(&mut env, &ips_json);
    let parsed: Vec<std::net::Ipv4Addr> = serde_json::from_str::<Vec<String>>(&raw)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|s| s.parse().ok())
        .collect();
    if let Some(state) = NODE.get() {
        state.rt.block_on(state.discovery.set_extra_ips(parsed));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_getPeersJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jstring {
    let Some(state) = NODE.get() else {
        return ret_jstr(&mut env, "[]");
    };
    let peers = state.rt.block_on(state.discovery.peers());
    let dtos: Vec<PeerDto> = peers
        .into_iter()
        .map(|p| PeerDto {
            device_id: p.device_id,
            device_name: p.device_name,
            os: p.os,
            addr: p.addr.to_string(),
        })
        .collect();
    ret_jstr(
        &mut env,
        &serde_json::to_string(&dtos).unwrap_or_else(|_| "[]".into()),
    )
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_pollEventsJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jstring {
    let Some(state) = NODE.get() else {
        return ret_jstr(&mut env, "[]");
    };
    let drained: Vec<MobileEventDto> = state
        .events
        .lock()
        .map(|mut list| std::mem::take(&mut *list))
        .unwrap_or_default();
    ret_jstr(
        &mut env,
        &serde_json::to_string(&drained).unwrap_or_else(|_| "[]".into()),
    )
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_sendBatchJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    target_addr: JString<'_>,
    paths_json: JString<'_>,
) -> jstring {
    let addr_str = jstr(&mut env, &target_addr);
    let paths_raw = jstr(&mut env, &paths_json);

    let Ok(addr) = addr_str.trim().parse::<SocketAddr>() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Invalid target address\"}",
        );
    };
    let paths: Vec<PathBuf> = serde_json::from_str::<Vec<String>>(&paths_raw)
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect();

    let Some(state) = NODE.get() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Node not initialized\"}",
        );
    };
    let id = state.identity.clone();
    let res = state
        .rt
        .block_on(send_quick_batch(addr, &id, &paths, |_, _, _, _, _| {}));

    match res {
        Ok(count) => ret_jstr(&mut env, &format!("{{\"ok\":true,\"sent_files\":{count}}}")),
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_registerSharedFolder(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    folder_id: JString<'_>,
    dir_path: JString<'_>,
) {
    let fid = jstr(&mut env, &folder_id);
    let dir = PathBuf::from(jstr(&mut env, &dir_path));
    if let Some(state) = NODE.get() {
        state.rt.block_on(state.folders.register(fid, dir));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_compareFolderJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    target_addr: JString<'_>,
    folder_id: JString<'_>,
    dir_path: JString<'_>,
) -> jstring {
    let addr_str = jstr(&mut env, &target_addr);
    let fid = jstr(&mut env, &folder_id);
    let dir = PathBuf::from(jstr(&mut env, &dir_path));

    let Ok(addr) = addr_str.trim().parse::<SocketAddr>() else {
        return ret_jstr(&mut env, "{\"error\":\"Invalid address\"}");
    };
    let Some(state) = NODE.get() else {
        return ret_jstr(&mut env, "{\"error\":\"Node not initialized\"}");
    };
    let id = state.identity.clone();
    match state
        .rt
        .block_on(compare_folder_with_peer(addr, &id, &fid, &dir))
    {
        Ok(preview) => ret_jstr(
            &mut env,
            &serde_json::to_string(&preview).unwrap_or_default(),
        ),
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_syncFolderJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    target_addr: JString<'_>,
    folder_id: JString<'_>,
    dir_path: JString<'_>,
    direction_code: JString<'_>,
) -> jstring {
    let addr_str = jstr(&mut env, &target_addr);
    let fid = jstr(&mut env, &folder_id);
    let dir = PathBuf::from(jstr(&mut env, &dir_path));
    let dir_mode = SyncDirection::from_code(&jstr(&mut env, &direction_code));

    let Ok(addr) = addr_str.trim().parse::<SocketAddr>() else {
        return ret_jstr(&mut env, "{\"ok\":false,\"error\":\"Invalid address\"}");
    };
    let Some(state) = NODE.get() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Node not initialized\"}",
        );
    };
    let id = state.identity.clone();
    match state
        .rt
        .block_on(sync_folder_by_direction(addr, &id, &fid, &dir, dir_mode))
    {
        Ok(chunks) => ret_jstr(&mut env, &format!("{{\"ok\":true,\"chunks\":{chunks}}}")),
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_pushClipboardJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    target_addr: JString<'_>,
    text: JString<'_>,
    force: jni::sys::jboolean,
) -> jstring {
    let addr_str = jstr(&mut env, &target_addr);
    let clip_text = jstr(&mut env, &text);
    let Ok(addr) = addr_str.trim().parse::<SocketAddr>() else {
        return ret_jstr(&mut env, "{\"ok\":false,\"error\":\"Invalid address\"}");
    };
    let Some(state) = NODE.get() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Node not initialized\"}",
        );
    };
    let hash = match state.clipboard_guard.should_emit_local(&clip_text) {
        Some(h) => h,
        None if force != 0 => lier_sync_core::hash_bytes(clip_text.as_bytes()),
        None => return ret_jstr(&mut env, "{\"ok\":true,\"skipped\":\"anti_echo\"}"),
    };
    state
        .clipboard_guard
        .record_sent(&addr.to_string(), &clip_text, &hash);
    let id = state.identity.clone();
    match state
        .rt
        .block_on(send_clipboard_text(addr, &id, &clip_text))
    {
        Ok(()) => ret_jstr(&mut env, "{\"ok\":true}"),
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_pushClipboardImageBytes(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    target_addr: JString<'_>,
    width: jint,
    height: jint,
    png_bytes: JByteArray<'_>,
    force: jni::sys::jboolean,
) -> jstring {
    let addr_str = jstr(&mut env, &target_addr);
    let Ok(addr) = addr_str.trim().parse::<SocketAddr>() else {
        return ret_jstr(&mut env, "{\"ok\":false,\"error\":\"Invalid address\"}");
    };
    let Ok(bytes) = env.convert_byte_array(&png_bytes) else {
        return ret_jstr(&mut env, "{\"ok\":false,\"error\":\"Invalid image bytes\"}");
    };
    let Some(state) = NODE.get() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Node not initialized\"}",
        );
    };
    let w = width.max(0) as u32;
    let h = height.max(0) as u32;
    let hash = match state.clipboard_guard.should_emit_local_image(&bytes) {
        Some(h) => h,
        None if force != 0 => lier_sync_core::hash_bytes(&bytes),
        None => return ret_jstr(&mut env, "{\"ok\":true,\"skipped\":\"anti_echo\"}"),
    };
    state
        .clipboard_guard
        .record_sent_image(&addr.to_string(), w, h, &bytes, &hash);
    let id = state.identity.clone();
    match state
        .rt
        .block_on(send_clipboard_image_png(addr, &id, w, h, bytes))
    {
        Ok(()) => ret_jstr(&mut env, "{\"ok\":true}"),
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_pullClipboardJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    target_addr: JString<'_>,
) -> jstring {
    let addr_str = jstr(&mut env, &target_addr);
    let Ok(addr) = addr_str.trim().parse::<SocketAddr>() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Invalid peer address\"}",
        );
    };
    let Some(state) = NODE.get() else {
        return ret_jstr(&mut env, "{\"ok\":false,\"error\":\"Node not running\"}");
    };
    let id = state.identity.clone();
    match state
        .rt
        .block_on(fetch_clipboard_payload_from_peer(addr, &id))
    {
        Ok(RemoteClipboardPayload::Text {
            sender_name,
            sha256,
            text,
        }) => {
            if text.is_empty() {
                return ret_jstr(
                    &mut env,
                    "{\"ok\":false,\"error\":\"Remote clipboard is empty\"}",
                );
            }
            let _ = state
                .clipboard_guard
                .accept_remote(&sender_name, &text, &sha256);
            ret_jstr(
                &mut env,
                &serde_json::json!({
                    "ok": true,
                    "kind": "text",
                    "sender_name": sender_name,
                    "text": text
                })
                .to_string(),
            )
        }
        Ok(RemoteClipboardPayload::Image {
            sender_name,
            sha256,
            width,
            height,
            png_bytes,
        }) => {
            let _ = state.clipboard_guard.accept_remote_image(
                &sender_name,
                width,
                height,
                &png_bytes,
                &sha256,
            );
            let fname = format!(
                "clip_pull_{}.png",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let path = state.receive_dir.join(fname);
            if let Err(e) = std::fs::write(&path, &png_bytes) {
                return ret_jstr(
                    &mut env,
                    &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
                );
            }
            ret_jstr(
                &mut env,
                &serde_json::json!({
                    "ok": true,
                    "kind": "image",
                    "sender_name": sender_name,
                    "width": width,
                    "height": height,
                    "png_path": path.display().to_string()
                })
                .to_string(),
            )
        }
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_pingPeerJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    target_addr: JString<'_>,
) -> jstring {
    let addr_str = jstr(&mut env, &target_addr);
    let Ok(addr) = addr_str.trim().parse::<SocketAddr>() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Некорректный адрес (нужен ip:port)\"}",
        );
    };
    let Some(state) = NODE.get() else {
        return ret_jstr(&mut env, "{\"ok\":false,\"error\":\"Узел не запущен\"}");
    };
    let id = state.identity.clone();
    match state.rt.block_on(ping_peer(addr, &id)) {
        Ok((name, os, ms)) => ret_jstr(
            &mut env,
            &serde_json::json!({
                "ok": true,
                "device_name": name,
                "os": os,
                "latency_ms": ms
            })
            .to_string(),
        ),
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_getChannelsJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    relay_endpoint: JString<'_>,
    lang: JString<'_>,
) -> jstring {
    let relay = jstr(&mut env, &relay_endpoint);
    let lang_code = jstr(&mut env, &lang);
    let app_lang = lier_sync_core::AppLanguage::from_code(&lang_code);
    let port = NODE.get().map(|s| s.p2p_port).unwrap_or(DEFAULT_P2P_PORT);
    let list: Vec<ChannelDto> =
        lier_sync_core::probe_channels_for_lang(port, Some(&relay), app_lang)
            .into_iter()
            .map(|c| ChannelDto {
                medium: c.medium.to_string(),
                available: c.available,
                endpoint_hint: c.endpoint_hint,
                bandwidth_note: c.bandwidth_note.to_string(),
            })
            .collect();
    ret_jstr(
        &mut env,
        &serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()),
    )
}

#[derive(Deserialize)]
struct SecurityConfigInput {
    encrypt_transport: Option<bool>,
    whitelist_only: Option<bool>,
    pairing_pin: Option<String>,
    trusted_peers: Option<Vec<TrustedPeer>>,
    incoming_policy: Option<String>,
}

fn parse_incoming_policy_str(raw: &str) -> IncomingTransferPolicy {
    match raw.trim() {
        "trusted_only" => IncomingTransferPolicy::TrustedOnly,
        "auto_accept" => IncomingTransferPolicy::AutoAccept,
        _ => IncomingTransferPolicy::AskAlways,
    }
}

fn parse_conflict_policy_str(raw: &str) -> ConflictResolutionPolicy {
    match raw.trim() {
        "keep_local" => ConflictResolutionPolicy::KeepLocal,
        "keep_remote" => ConflictResolutionPolicy::KeepRemote,
        _ => ConflictResolutionPolicy::KeepBothCopy,
    }
}

fn parse_legacy_policy_str(raw: &str) -> LegacyFilePolicy {
    match raw.trim() {
        "archive" => LegacyFilePolicy::Archive,
        "delete" => LegacyFilePolicy::Delete,
        _ => LegacyFilePolicy::Keep,
    }
}

fn build_android_endpoint(
    mode: &str,
    target: &str,
    ftp_raw: &str,
) -> std::result::Result<SyncEndpoint, String> {
    match mode.trim() {
        "local" => {
            let p = target.trim().to_string();
            if p.is_empty() {
                Err("Target local folder is empty".into())
            } else {
                Ok(SyncEndpoint::Local { path: p })
            }
        }
        "ftp" => {
            let cfg: FtpTargetConfig =
                serde_json::from_str(ftp_raw).map_err(|e| format!("FTP config: {e}"))?;
            Ok(SyncEndpoint::from_ftp_config(&cfg))
        }
        _ => {
            let addr = target.trim().to_string();
            if addr.parse::<SocketAddr>().is_err() {
                Err(format!("Invalid peer address: '{addr}'"))
            } else {
                Ok(SyncEndpoint::Peer {
                    addr,
                    remote_folder: None,
                })
            }
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_setSecurityConfigJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    config_json: JString<'_>,
) -> jstring {
    let raw = jstr(&mut env, &config_json);
    let Some(state) = NODE.get() else {
        return ret_jstr(&mut env, "{\"ok\":false}");
    };
    if let Ok(cfg) = serde_json::from_str::<SecurityConfigInput>(&raw) {
        if let Some(enc) = cfg.encrypt_transport {
            state.security.set_encrypt_transport(enc);
        }
        if let Some(wl) = cfg.whitelist_only {
            state.security.set_whitelist_only(wl);
        }
        if let Some(pin) = cfg.pairing_pin.filter(|s| !s.trim().is_empty()) {
            state.security.set_pin(&pin);
        }
        if let Some(list) = cfg.trusted_peers {
            state.security.set_trusted_peers(list);
        }
        if let Some(pol_str) = cfg.incoming_policy {
            let pol = parse_incoming_policy_str(&pol_str);
            state.incoming_policy.store(pol.as_u8(), Ordering::Relaxed);
            state
                .confirm_incoming_files
                .store(pol != IncomingTransferPolicy::AutoAccept, Ordering::Relaxed);
        }
    }
    let snap = state.security.snapshot();
    ret_jstr(
        &mut env,
        &serde_json::json!({
            "ok": true,
            "encrypt_transport": snap.encrypt_transport,
            "whitelist_only": snap.whitelist_only,
            "pairing_pin": snap.pairing_pin,
            "trusted_peers": snap.trusted_peers,
        })
        .to_string(),
    )
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_pairWithPeerJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    target_addr: JString<'_>,
    pin: JString<'_>,
) -> jstring {
    let addr_str = jstr(&mut env, &target_addr);
    let pin_str = jstr(&mut env, &pin);
    let Ok(addr) = addr_str.trim().parse::<SocketAddr>() else {
        return ret_jstr(&mut env, "{\"ok\":false,\"error\":\"Invalid ip:port\"}");
    };
    let Some(state) = NODE.get() else {
        return ret_jstr(&mut env, "{\"ok\":false,\"error\":\"Node not running\"}");
    };
    let id = state.identity.clone();
    match state.rt.block_on(pair_with_peer(addr, &id, &pin_str)) {
        Ok(peer) => {
            state.security.add_or_update_trusted(
                &peer.device_id,
                &peer.device_name,
                &peer.fingerprint,
            );
            ret_jstr(
                &mut env,
                &serde_json::json!({
                    "ok": true,
                    "device_id": peer.device_id,
                    "device_name": peer.device_name,
                    "fingerprint": peer.fingerprint,
                    "added_at": peer.added_at,
                })
                .to_string(),
            )
        }
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_generatePairingQrPng(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    addr_str: JString<'_>,
    pin_str: JString<'_>,
    size_px: jint,
) -> jni::sys::jbyteArray {
    let addr = jstr(&mut env, &addr_str);
    let pin = jstr(&mut env, &pin_str);
    let (id_str, name_str, fp_str) = NODE
        .get()
        .map(|s| {
            (
                s.identity.device_id.clone(),
                s.identity.device_name.clone(),
                s.identity.fingerprint.clone(),
            )
        })
        .unwrap_or_default();
    let uri = build_pairing_uri(&addr, &id_str, &name_str, &fp_str, &pin);
    let png = generate_qr_png(&uri, size_px.max(128) as u32).unwrap_or_default();
    env.byte_array_from_slice(&png)
        .map(|a| a.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_parsePairingUriJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    raw_uri: JString<'_>,
) -> jstring {
    let raw = jstr(&mut env, &raw_uri);
    match parse_pairing_uri(&raw) {
        Some(p) => ret_jstr(
            &mut env,
            &serde_json::json!({
                "ok": true,
                "addr": p.addr,
                "device_id": p.device_id,
                "device_name": p.device_name,
                "fingerprint": p.fingerprint,
                "pin": p.pin
            })
            .to_string(),
        ),
        None => ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Invalid LierSync QR code\"}",
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_setPowerSaveMode(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    enabled: jni::sys::jboolean,
) {
    if let Some(state) = NODE.get() {
        state.discovery.set_power_save(enabled != 0);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_triggerDiscovery(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    if let Some(state) = NODE.get() {
        state.discovery.trigger_now();
    }
}

fn parse_mobile_preset(raw: &str) -> SyncPreset {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mirror_right" | "mirror-right" => SyncPreset::MirrorLeftToRight,
        "mirror_left" | "mirror-left" => SyncPreset::MirrorRightToLeft,
        _ => SyncPreset::TwoWay,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_startFtpServerJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    root_dir: JString<'_>,
    port: jint,
    username: JString<'_>,
    password: JString<'_>,
    read_only: jboolean,
) -> jstring {
    let Some(state) = NODE.get() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Node not initialized\"}",
        );
    };
    let root_raw = jstr(&mut env, &root_dir);
    let dir = if root_raw.trim().is_empty() {
        state.receive_dir.clone()
    } else {
        PathBuf::from(root_raw.trim())
    };
    let port_u16 = port.clamp(1024, 65535) as u16;
    let user = jstr(&mut env, &username);
    let pass = jstr(&mut env, &password);
    let ro = read_only != 0;

    if let Ok(mut guard) = state.ftp_server.lock()
        && let Some(prev) = guard.take()
    {
        prev.stop();
    }

    let cfg = FtpServerConfig {
        bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port_u16),
        root_dir: dir.clone(),
        username: user,
        password: pass,
        read_only: ro,
    };

    let (ftp_tx, mut ftp_rx) = mpsc::channel::<FtpServerEvent>(128);
    let events_sink = Arc::clone(&state.events);
    state.rt.spawn(async move {
        while let Some(ev) = ftp_rx.recv().await {
            let dto = match ev {
                FtpServerEvent::ClientConnected { peer } => MobileEventDto::SyncActivity {
                    folder_id: "FTP".into(),
                    message: format!("FTP connected: {peer}"),
                },
                FtpServerEvent::TransferProgress {
                    peer,
                    op,
                    rel_path,
                    bytes,
                    total_bytes,
                } => MobileEventDto::TransferActivity {
                    peer: format!("FTP:{peer}"),
                    direction: op,
                    rel_path,
                    bytes,
                    total_bytes,
                    completed: false,
                },
                FtpServerEvent::TransferCompleted {
                    peer,
                    op,
                    rel_path,
                    bytes,
                } => MobileEventDto::TransferActivity {
                    peer: format!("FTP:{peer}"),
                    direction: op,
                    rel_path,
                    bytes,
                    total_bytes: bytes,
                    completed: true,
                },
                FtpServerEvent::ClientDisconnected { peer } => MobileEventDto::SyncActivity {
                    folder_id: "FTP".into(),
                    message: format!("FTP disconnected: {peer}"),
                },
            };
            if let Ok(mut list) = events_sink.lock() {
                if list.len() > 160 {
                    list.drain(..40);
                }
                list.push(dto);
            }
        }
    });

    match state
        .rt
        .block_on(start_ftp_server_with_events(cfg, Some(ftp_tx)))
    {
        Ok(handle) => {
            let actual_port = handle.addr().port();
            let urls: Vec<String> = detect_local_ipv4s()
                .into_iter()
                .map(|ip| format!("ftp://{ip}:{actual_port}"))
                .collect();
            if let Ok(mut guard) = state.ftp_server.lock() {
                *guard = Some(handle);
            }
            ret_jstr(
                &mut env,
                &serde_json::json!({
                    "ok": true,
                    "port": actual_port,
                    "root_dir": dir.display().to_string(),
                    "urls": urls,
                })
                .to_string(),
            )
        }
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_stopFtpServer(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    if let Some(state) = NODE.get()
        && let Ok(mut guard) = state.ftp_server.lock()
        && let Some(h) = guard.take()
    {
        h.stop();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_getFtpServerStatusJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jstring {
    let Some(state) = NODE.get() else {
        return ret_jstr(&mut env, "{\"running\":false}");
    };
    let guard = state.ftp_server.lock().ok();
    if let Some(Some(h)) = guard.as_deref()
        && h.is_running()
    {
        let p = h.addr().port();
        let urls: Vec<String> = detect_local_ipv4s()
            .into_iter()
            .map(|ip| format!("ftp://{ip}:{p}"))
            .collect();
        return ret_jstr(
            &mut env,
            &serde_json::json!({
                "running": true,
                "port": p,
                "root_dir": h.root_dir().display().to_string(),
                "urls": urls,
            })
            .to_string(),
        );
    }
    ret_jstr(&mut env, "{\"running\":false}")
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_compareFoldersOnceJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    mode: JString<'_>,
    left_dir: JString<'_>,
    right_target: JString<'_>,
    ftp_config_json: JString<'_>,
    compute_hash: jboolean,
    preset: JString<'_>,
) -> jstring {
    let Some(state) = NODE.get() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Node not initialized\"}",
        );
    };
    let mode_str = jstr(&mut env, &mode);
    let left_path = PathBuf::from(jstr(&mut env, &left_dir).trim());
    let right_raw = jstr(&mut env, &right_target);
    let ftp_raw = jstr(&mut env, &ftp_config_json);
    let do_hash = compute_hash != 0;
    let preset_val = parse_mobile_preset(&jstr(&mut env, &preset));

    if !left_path.is_dir() {
        return ret_jstr(
            &mut env,
            &serde_json::json!({
                "ok": false,
                "error": format!("Left folder not found: {}", left_path.display())
            })
            .to_string(),
        );
    }
    if let Err(e) = std::fs::read_dir(&left_path) {
        return ret_jstr(
            &mut env,
            &serde_json::json!({
                "ok": false,
                "error": format!(
                    "No read access to '{}': {e}. Grant All-Files access or re-pick via Files.",
                    left_path.display()
                )
            })
            .to_string(),
        );
    }

    let res = match mode_str.trim() {
        "local" => {
            let right_path = PathBuf::from(right_raw.trim());
            compare_folders_local_smart(&left_path, &right_path, do_hash, preset_val)
        }
        "ftp" => {
            let cfg: FtpTargetConfig = match serde_json::from_str(&ftp_raw) {
                Ok(c) => c,
                Err(e) => {
                    return ret_jstr(
                        &mut env,
                        &serde_json::json!({ "ok": false, "error": format!("FTP config: {e}") })
                            .to_string(),
                    );
                }
            };
            state
                .rt
                .block_on(compare_folders_ftp(&left_path, &cfg, do_hash, preset_val))
        }
        _ => {
            // "peer": right_target JSON {"addr":"ip:port","remote_dir":"..."}
            #[derive(Deserialize)]
            struct PeerReq {
                addr: String,
                remote_dir: String,
            }
            let req: PeerReq = match serde_json::from_str(&right_raw) {
                Ok(r) => r,
                Err(e) => {
                    return ret_jstr(
                        &mut env,
                        &serde_json::json!({ "ok": false, "error": format!("Peer config: {e}") })
                            .to_string(),
                    );
                }
            };
            let Ok(addr) = req.addr.trim().parse::<SocketAddr>() else {
                return ret_jstr(
                    &mut env,
                    "{\"ok\":false,\"error\":\"Invalid peer address\"}",
                );
            };
            let id = state.identity.clone();
            state.rt.block_on(compare_folders_remote(
                addr,
                &id,
                &left_path,
                req.remote_dir.trim(),
                do_hash,
                preset_val,
            ))
        }
    };

    match res {
        Ok(cmp) => {
            let counts = cmp.counts();
            ret_jstr(
                &mut env,
                &serde_json::json!({
                    "ok": true,
                    "left_root": cmp.left_root,
                    "right_root": cmp.right_root,
                    "items": cmp.items,
                    "counts": {
                        "identical": counts.identical,
                        "only_left": counts.only_left,
                        "only_right": counts.only_right,
                        "different": counts.different,
                        "conflicts": counts.conflicts,
                        "moved": counts.moved,
                        "pending_deletes": counts.pending_deletes,
                        "actionable": counts.actionable
                    }
                })
                .to_string(),
            )
        }
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

fn run_android_resumable_sync(
    state: &Arc<AndroidNodeState>,
    target: SyncResumeTarget,
    left_path: PathBuf,
    right_target_str: String,
    ftp_raw: String,
    items: Vec<ComparisonItem>,
    initial_completed: std::collections::BTreeSet<String>,
) -> std::result::Result<lier_sync_core::FolderSyncReport, lier_sync_core::LierError> {
    let ctrl = TransferControl::new();
    if let Ok(mut guard) = state.sync_control.lock() {
        *guard = Some(ctrl.clone());
    }
    let started = std::time::Instant::now();
    let total_items = items
        .iter()
        .filter(|i| lier_sync_core::resolve_effective_action(i) != lier_sync_core::SyncAction::Skip)
        .count();
    if let Ok(mut p) = state.sync_progress.lock() {
        *p = LiveSyncProgressDto {
            running: true,
            total_items,
            ..Default::default()
        };
    }
    let prog_sink = Arc::clone(&state.sync_progress);
    let ctrl_prog = ctrl.clone();
    let cp_path = SyncCheckpoint::default_path(&state.app_files_dir);

    let res = state.rt.block_on(execute_sync_resumable(
        &target,
        &left_path,
        &right_target_str,
        &ftp_raw,
        items,
        Some(&cp_path),
        initial_completed,
        &ctrl,
        move |prog| {
            let elapsed = started.elapsed().as_secs_f64();
            let speed_bps = if elapsed > 0.25 && prog.bytes_done > 0 {
                (prog.bytes_done as f64 / elapsed) as u64
            } else {
                0
            };
            let waiting = prog.current_path.starts_with("WAITING_NET:");
            let paused = ctrl_prog.is_paused();
            if let Ok(mut p) = prog_sink.lock() {
                p.running = true;
                p.paused = paused;
                p.waiting_network = waiting;
                p.done_items = prog.done_items;
                p.total_items = prog.total_items;
                p.bytes_done = prog.bytes_done;
                p.total_bytes = prog.total_bytes;
                p.speed_bps = speed_bps;
                p.current_path = prog.current_path;
            }
        },
    ));

    if let Ok(mut p) = state.sync_progress.lock() {
        p.running = false;
        p.paused = false;
        p.waiting_network = false;
    }
    if let Ok(mut guard) = state.sync_control.lock() {
        *guard = None;
    }
    res
}

fn format_sync_report_json(
    res: std::result::Result<lier_sync_core::FolderSyncReport, lier_sync_core::LierError>,
) -> String {
    match res {
        Ok(rep) => serde_json::json!({
            "ok": true,
            "copied_left_to_right": rep.copied_left_to_right,
            "copied_right_to_left": rep.copied_right_to_left,
            "deleted_left": rep.deleted_left,
            "deleted_right": rep.deleted_right,
            "moved_right": rep.moved_right,
            "conflicts_kept_both": rep.conflicts_kept_both,
            "skipped": rep.skipped
        })
        .to_string(),
        Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_executeFolderSyncOnceJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    mode: JString<'_>,
    left_dir: JString<'_>,
    right_target: JString<'_>,
    ftp_config_json: JString<'_>,
    items_json: JString<'_>,
) -> jstring {
    let Some(state) = NODE.get() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Node not initialized\"}",
        );
    };
    let mode_str = jstr(&mut env, &mode);
    let left_path = PathBuf::from(jstr(&mut env, &left_dir).trim());
    let right_raw = jstr(&mut env, &right_target);
    let ftp_raw = jstr(&mut env, &ftp_config_json);
    let items_raw = jstr(&mut env, &items_json);

    let items: Vec<ComparisonItem> = match serde_json::from_str(&items_raw) {
        Ok(v) => v,
        Err(e) => {
            return ret_jstr(
                &mut env,
                &serde_json::json!({ "ok": false, "error": format!("Items JSON: {e}") })
                    .to_string(),
            );
        }
    };

    let (target, store_right, store_ftp) = match mode_str.trim() {
        "local" => (
            SyncResumeTarget::Local {
                right_dir: PathBuf::from(right_raw.trim()),
            },
            right_raw.trim().to_string(),
            String::new(),
        ),
        "ftp" => {
            let cfg: FtpTargetConfig = match serde_json::from_str(&ftp_raw) {
                Ok(c) => c,
                Err(e) => {
                    return ret_jstr(
                        &mut env,
                        &serde_json::json!({ "ok": false, "error": format!("FTP config: {e}") })
                            .to_string(),
                    );
                }
            };
            let rt_dir = cfg.remote_dir.clone();
            (SyncResumeTarget::Ftp { cfg }, rt_dir, ftp_raw)
        }
        _ => {
            #[derive(Deserialize)]
            struct PeerReq {
                addr: String,
                remote_dir: String,
            }
            let req: PeerReq = match serde_json::from_str(&right_raw) {
                Ok(r) => r,
                Err(e) => {
                    return ret_jstr(
                        &mut env,
                        &serde_json::json!({ "ok": false, "error": format!("Peer config: {e}") })
                            .to_string(),
                    );
                }
            };
            let Ok(addr) = req.addr.trim().parse::<SocketAddr>() else {
                return ret_jstr(
                    &mut env,
                    "{\"ok\":false,\"error\":\"Invalid peer address\"}",
                );
            };
            (
                SyncResumeTarget::Remote {
                    addr,
                    identity: state.identity.clone(),
                    remote_dir: req.remote_dir.trim().to_string(),
                },
                right_raw,
                String::new(),
            )
        }
    };

    let res = run_android_resumable_sync(
        state,
        target,
        left_path,
        store_right,
        store_ftp,
        items,
        std::collections::BTreeSet::new(),
    );
    ret_jstr(&mut env, &format_sync_report_json(res))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_getFolderSyncProgressJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jstring {
    let Some(state) = NODE.get() else {
        return ret_jstr(&mut env, "{\"running\":false}");
    };
    let mut dto = state
        .sync_progress
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    if let Ok(guard) = state.sync_control.lock()
        && let Some(ctrl) = guard.as_ref()
    {
        dto.paused = ctrl.is_paused();
    }
    ret_jstr(&mut env, &serde_json::to_string(&dto).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_pauseFolderSync(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    if let Some(state) = NODE.get() {
        if let Ok(guard) = state.sync_control.lock()
            && let Some(ctrl) = guard.as_ref()
        {
            ctrl.pause();
        }
        if let Ok(mut p) = state.sync_progress.lock() {
            p.paused = true;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_resumeFolderSync(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    if let Some(state) = NODE.get() {
        if let Ok(guard) = state.sync_control.lock()
            && let Some(ctrl) = guard.as_ref()
        {
            ctrl.resume();
        }
        if let Ok(mut p) = state.sync_progress.lock() {
            p.paused = false;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_cancelFolderSync(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    if let Some(state) = NODE.get()
        && let Ok(guard) = state.sync_control.lock()
        && let Some(ctrl) = guard.as_ref()
    {
        ctrl.cancel();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_getSavedSyncCheckpointJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jstring {
    let Some(state) = NODE.get() else {
        return ret_jstr(&mut env, "{\"has_saved\":false}");
    };
    let cp_path = SyncCheckpoint::default_path(&state.app_files_dir);
    if let Some(cp) = SyncCheckpoint::load(&cp_path) {
        let rem = cp.remaining_count();
        if rem > 0 {
            return ret_jstr(
                &mut env,
                &serde_json::json!({
                    "has_saved": true,
                    "remaining": rem,
                    "mode": cp.mode,
                    "left_dir": cp.left_dir,
                })
                .to_string(),
            );
        }
    }
    ret_jstr(&mut env, "{\"has_saved\":false}")
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_resumeSavedFolderSyncJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jstring {
    let Some(state) = NODE.get() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Node not initialized\"}",
        );
    };
    let cp_path = SyncCheckpoint::default_path(&state.app_files_dir);
    let Some(cp) = SyncCheckpoint::load(&cp_path) else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"No saved sync session\"}",
        );
    };
    let target = match cp.mode.as_str() {
        "local" => SyncResumeTarget::Local {
            right_dir: PathBuf::from(&cp.right_target),
        },
        "ftp" => match serde_json::from_str::<FtpTargetConfig>(&cp.ftp_config_json) {
            Ok(cfg) => SyncResumeTarget::Ftp { cfg },
            Err(e) => {
                return ret_jstr(
                    &mut env,
                    &serde_json::json!({ "ok": false, "error": format!("FTP config: {e}") })
                        .to_string(),
                );
            }
        },
        _ => {
            #[derive(Deserialize)]
            struct PeerReq {
                addr: String,
                remote_dir: String,
            }
            let Ok(req) = serde_json::from_str::<PeerReq>(&cp.right_target) else {
                return ret_jstr(
                    &mut env,
                    "{\"ok\":false,\"error\":\"Invalid saved peer config\"}",
                );
            };
            let Ok(addr) = req.addr.trim().parse::<SocketAddr>() else {
                return ret_jstr(
                    &mut env,
                    "{\"ok\":false,\"error\":\"Invalid peer address\"}",
                );
            };
            SyncResumeTarget::Remote {
                addr,
                identity: state.identity.clone(),
                remote_dir: req.remote_dir.trim().to_string(),
            }
        }
    };

    let res = run_android_resumable_sync(
        state,
        target,
        PathBuf::from(&cp.left_dir),
        cp.right_target,
        cp.ftp_config_json,
        cp.items,
        cp.completed_rel_paths,
    );
    ret_jstr(&mut env, &format_sync_report_json(res))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_discardSavedSyncCheckpoint(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    if let Some(state) = NODE.get() {
        SyncCheckpoint::clear(&SyncCheckpoint::default_path(&state.app_files_dir));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_isPathSuppressed(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) -> jboolean {
    let p = jstr(&mut env, &path);
    if p.is_empty() {
        return 0;
    }
    if global_echo_guard().is_suppressed(std::path::Path::new(&p)) {
        1
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_respondIncomingTransfer(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    transfer_id: JString<'_>,
    accepted: jboolean,
) {
    let tid = jstr(&mut env, &transfer_id);
    if let Some(state) = NODE.get()
        && let Ok(mut map) = state.pending_incoming.lock()
        && let Some(tx) = map.remove(&tid)
    {
        let _ = tx.send(accepted != 0);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_sendQuickModeJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    mode: JString<'_>,
    target: JString<'_>,
    ftp_config_json: JString<'_>,
    paths_json: JString<'_>,
) -> jstring {
    let mode_str = jstr(&mut env, &mode);
    let target_str = jstr(&mut env, &target);
    let ftp_raw = jstr(&mut env, &ftp_config_json);
    let paths_raw = jstr(&mut env, &paths_json);
    let paths: Vec<PathBuf> = serde_json::from_str::<Vec<String>>(&paths_raw)
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect();

    let Some(state) = NODE.get() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Node not initialized\"}",
        );
    };

    let ctrl = TransferControl::new();
    let res = match mode_str.trim() {
        "local" => {
            let dir = PathBuf::from(target_str.trim());
            state
                .rt
                .block_on(send_quick_local_controlled(dir, paths, &ctrl, |_| {}))
        }
        "ftp" => {
            let cfg: FtpTargetConfig = match serde_json::from_str(&ftp_raw) {
                Ok(c) => c,
                Err(e) => {
                    return ret_jstr(
                        &mut env,
                        &serde_json::json!({ "ok": false, "error": format!("FTP config: {e}") })
                            .to_string(),
                    );
                }
            };
            state
                .rt
                .block_on(send_quick_ftp_controlled(&cfg, &paths, &ctrl, |_| {}))
        }
        _ => {
            let Ok(addr) = target_str.trim().parse::<SocketAddr>() else {
                return ret_jstr(
                    &mut env,
                    "{\"ok\":false,\"error\":\"Invalid target address\"}",
                );
            };
            let id = state.identity.clone();
            state
                .rt
                .block_on(send_quick_batch(addr, &id, &paths, |_, _, _, _, _| {}))
        }
    };

    match res {
        Ok(count) => ret_jstr(&mut env, &format!("{{\"ok\":true,\"sent_files\":{count}}}")),
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_pullQuickModeJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    mode: JString<'_>,
    target: JString<'_>,
    ftp_config_json: JString<'_>,
    receive_dir: JString<'_>,
) -> jstring {
    let mode_str = jstr(&mut env, &mode);
    let target_str = jstr(&mut env, &target);
    let ftp_raw = jstr(&mut env, &ftp_config_json);
    let rx_raw = jstr(&mut env, &receive_dir);

    let Some(state) = NODE.get() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Node not initialized\"}",
        );
    };
    let rx_dir = if rx_raw.trim().is_empty() {
        state.receive_dir.clone()
    } else {
        PathBuf::from(rx_raw.trim())
    };
    let ctrl = TransferControl::new();

    let res = match mode_str.trim() {
        "local" => {
            let src = PathBuf::from(target_str.trim());
            state
                .rt
                .block_on(pull_quick_local_controlled(src, rx_dir, &ctrl, |_| {}))
        }
        "ftp" => {
            let cfg: FtpTargetConfig = match serde_json::from_str(&ftp_raw) {
                Ok(c) => c,
                Err(e) => {
                    return ret_jstr(
                        &mut env,
                        &serde_json::json!({ "ok": false, "error": format!("FTP config: {e}") })
                            .to_string(),
                    );
                }
            };
            state
                .rt
                .block_on(pull_quick_ftp_controlled(&cfg, &rx_dir, &ctrl, |_| {}))
        }
        _ => Err(lier_sync_core::LierError::Protocol(
            "Pull mode is supported for FTP or Local folder".into(),
        )),
    };

    match res {
        Ok(files) => {
            let list: Vec<_> = files
                .into_iter()
                .map(|(rel_path, saved_path, bytes)| {
                    serde_json::json!({
                        "rel_path": rel_path,
                        "saved_path": saved_path.display().to_string(),
                        "bytes": bytes,
                    })
                })
                .collect();
            ret_jstr(
                &mut env,
                &serde_json::json!({ "ok": true, "files": list }).to_string(),
            )
        }
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_compareSharedFolderEndpointJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    mode: JString<'_>,
    folder_id: JString<'_>,
    dir_path: JString<'_>,
    target: JString<'_>,
    ftp_config_json: JString<'_>,
    direction_code: JString<'_>,
    conflict_policy: JString<'_>,
    legacy_policy: JString<'_>,
) -> jstring {
    let mode_str = jstr(&mut env, &mode);
    let fid = jstr(&mut env, &folder_id);
    let dir = PathBuf::from(jstr(&mut env, &dir_path));
    let target_str = jstr(&mut env, &target);
    let ftp_raw = jstr(&mut env, &ftp_config_json);
    let dir_mode = SyncDirection::from_code(&jstr(&mut env, &direction_code));
    let conf_pol = parse_conflict_policy_str(&jstr(&mut env, &conflict_policy));
    let leg_pol = parse_legacy_policy_str(&jstr(&mut env, &legacy_policy));

    let Some(state) = NODE.get() else {
        return ret_jstr(&mut env, "{\"error\":\"Node not initialized\"}");
    };
    let endpoint = match build_android_endpoint(&mode_str, &target_str, &ftp_raw) {
        Ok(ep) => ep,
        Err(e) => {
            return ret_jstr(&mut env, &serde_json::json!({ "error": e }).to_string());
        }
    };
    let id = state.identity.clone();
    match state.rt.block_on(compare_shared_folder_endpoint(
        &dir, &fid, &endpoint, &id, dir_mode, conf_pol, leg_pol,
    )) {
        Ok(res) => ret_jstr(
            &mut env,
            &serde_json::json!({
                "to_download": res.preview.to_download,
                "to_upload": res.preview.to_upload,
                "conflicts": res.preview.conflicts,
                "legacy_count": res.legacy_count,
            })
            .to_string(),
        ),
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "error": e.to_string() }).to_string(),
        ),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_larevole_liersync_nativebridge_LierSyncNative_syncSharedFolderEndpointJson(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    mode: JString<'_>,
    folder_id: JString<'_>,
    dir_path: JString<'_>,
    target: JString<'_>,
    ftp_config_json: JString<'_>,
    direction_code: JString<'_>,
    conflict_policy: JString<'_>,
    legacy_policy: JString<'_>,
) -> jstring {
    let mode_str = jstr(&mut env, &mode);
    let fid = jstr(&mut env, &folder_id);
    let dir = PathBuf::from(jstr(&mut env, &dir_path));
    let target_str = jstr(&mut env, &target);
    let ftp_raw = jstr(&mut env, &ftp_config_json);
    let dir_mode = SyncDirection::from_code(&jstr(&mut env, &direction_code));
    let conf_pol = parse_conflict_policy_str(&jstr(&mut env, &conflict_policy));
    let leg_pol = parse_legacy_policy_str(&jstr(&mut env, &legacy_policy));

    let Some(state) = NODE.get() else {
        return ret_jstr(
            &mut env,
            "{\"ok\":false,\"error\":\"Node not initialized\"}",
        );
    };
    let endpoint = match build_android_endpoint(&mode_str, &target_str, &ftp_raw) {
        Ok(ep) => ep,
        Err(e) => {
            return ret_jstr(
                &mut env,
                &serde_json::json!({ "ok": false, "error": e }).to_string(),
            );
        }
    };
    let id = state.identity.clone();
    let ctrl = TransferControl::new();
    match state.rt.block_on(sync_shared_folder_endpoint(
        &dir, &fid, &endpoint, &id, dir_mode, conf_pol, leg_pol, &ctrl,
    )) {
        Ok(rep) => ret_jstr(
            &mut env,
            &serde_json::json!({
                "ok": true,
                "chunks": rep.items_transferred + rep.archived_legacy + rep.deleted_legacy,
                "items_transferred": rep.items_transferred,
                "archived_legacy": rep.archived_legacy,
                "deleted_legacy": rep.deleted_legacy,
            })
            .to_string(),
        ),
        Err(e) => ret_jstr(
            &mut env,
            &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_policy_parsers_map_all_variants_safely() {
        assert_eq!(
            parse_incoming_policy_str("trusted_only"),
            IncomingTransferPolicy::TrustedOnly
        );
        assert_eq!(
            parse_incoming_policy_str("auto_accept"),
            IncomingTransferPolicy::AutoAccept
        );
        assert_eq!(
            parse_incoming_policy_str("unknown"),
            IncomingTransferPolicy::AskAlways
        );

        assert_eq!(
            parse_conflict_policy_str("keep_local"),
            ConflictResolutionPolicy::KeepLocal
        );
        assert_eq!(
            parse_conflict_policy_str("keep_remote"),
            ConflictResolutionPolicy::KeepRemote
        );
        assert_eq!(
            parse_conflict_policy_str("keep_both"),
            ConflictResolutionPolicy::KeepBothCopy
        );

        assert_eq!(
            parse_legacy_policy_str("archive"),
            LegacyFilePolicy::Archive
        );
        assert_eq!(parse_legacy_policy_str("delete"), LegacyFilePolicy::Delete);
        assert_eq!(parse_legacy_policy_str("keep"), LegacyFilePolicy::Keep);
    }

    #[test]
    fn build_android_endpoint_handles_peer_local_ftp_and_errors() {
        assert_eq!(
            build_android_endpoint("peer", "192.168.43.1:47789", "{}").unwrap(),
            SyncEndpoint::Peer {
                addr: "192.168.43.1:47789".into(),
                remote_folder: None,
            }
        );
        assert!(build_android_endpoint("peer", "not-an-addr", "{}").is_err());

        assert_eq!(
            build_android_endpoint("local", "/storage/emulated/0/Music", "{}").unwrap(),
            SyncEndpoint::Local {
                path: "/storage/emulated/0/Music".into(),
            }
        );
        assert!(build_android_endpoint("local", "   ", "{}").is_err());

        let ftp_ep = build_android_endpoint(
            "ftp",
            "",
            r#"{"host":"192.168.43.1","port":2121,"username":"u","password":"p","remote_dir":"/Sync"}"#,
        )
        .unwrap();
        assert_eq!(ftp_ep.summary_label(), "ftp://192.168.43.1:2121/Sync");
        assert!(build_android_endpoint("ftp", "", "{bad json").is_err());
    }
}
