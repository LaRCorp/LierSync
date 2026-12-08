// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

pub mod bluetooth;
pub mod channel;
pub mod clipboard;
pub mod config;
pub mod discovery;
pub mod ecosystem;
pub mod endpoint_sync;
pub mod error;
pub mod folder_sync;
pub mod fs_guard;
pub mod ftp_server;
pub mod ftp_sync;
pub mod identity;
pub mod ignore;
pub mod merkle;
pub mod mtp_sync;
pub mod protocol;
pub mod resume;
pub mod security;
pub mod transport;
pub mod watcher;

pub use bluetooth::{
    BluetoothPeerInfo, LIERSYNC_BT_UUID_STR, has_bluetooth_radio, list_paired_bluetooth_devices,
    send_bluetooth_clipboard_image, send_bluetooth_clipboard_text, send_bluetooth_quick_batch,
    send_bluetooth_quick_batch_controlled, start_bluetooth_server,
    start_bluetooth_server_with_options,
};
pub use channel::{
    ChannelDescriptor, ChannelPolicy, TransportMedium, probe_channels, probe_channels_for_lang,
    select_active_medium,
};

pub use clipboard::{
    ClipboardDirection, ClipboardEntry, ClipboardGuard, get_clipboard_image_png,
    get_clipboard_text, set_clipboard_image_png, set_clipboard_text,
};
pub use config::{
    AppConfig, AppLanguage, AppTheme, IncomingTransferPolicy, LegacyFilePolicy, SharedFolderConfig,
    SyncDirection, SyncEndpoint, TransferDirection, TransferRecord, TrustedPeer,
};
pub use discovery::{DISCOVERY_PORT, DiscoveryService, PeerInfo, detect_local_ipv4s};
pub use ecosystem::{
    EcosystemAppStatus, EcosystemBridgeContext, EcosystemBridgeEvent, LIERKOUR_EXT_PORT,
    LIERKOUR_SYNC_PORT, LIERSYNC_BRIDGE_PORT, LIERTAGS_EXT_PORT, probe_ecosystem_apps,
    start_ecosystem_bridge, try_forward_paths_to_running_instance,
};
pub use endpoint_sync::{
    EndpointComparePreview, EndpointSyncReport, apply_shared_folder_policies,
    compare_shared_folder_endpoint, pull_quick_local_controlled, send_quick_local_controlled,
    sync_shared_folder_endpoint,
};
pub use error::{LierError, Result};
pub use folder_sync::{
    ComparisonCounts, ComparisonItem, ComparisonResult, DiffStatus, FolderFileInfo,
    FolderSyncProgress, FolderSyncReport, SyncAction, SyncPreset, apply_preset, compare_folders,
    compare_folders_local_smart, default_action_for, detect_moved_and_legacy_files,
    execute_sync_local, execute_sync_local_tracked, find_size_matched_candidate_paths,
    resolve_effective_action, scan_folder,
};
pub use fs_guard::{
    SyncEchoGuard, copy_file_with_mtime, get_file_mtime, global_echo_guard,
    is_internal_sync_artifact, promote_part_file, set_file_mtime, temp_part_path,
};
pub use ftp_server::{
    FtpServerConfig, FtpServerEvent, FtpServerHandle, start_ftp_server,
    start_ftp_server_with_events,
};
pub use ftp_sync::{
    FtpDirEntry, FtpTargetConfig, archive_ftp_files, compare_folders_ftp, execute_sync_ftp,
    execute_sync_ftp_tracked, pull_quick_ftp_controlled, send_quick_ftp_controlled,
};
pub use identity::DeviceIdentity;
pub use ignore::{IGNORE_FILE_NAME, IgnoreRules, glob_match};
pub use merkle::{
    CHUNK_SIZE, ConflictResolutionPolicy, MerkleTree, SyncPreview, build_merkle_tree, diff_trees,
    hash_bytes, hash_file, preview_sync,
};
pub use mtp_sync::{
    MtpDeviceInfo, archive_mtp_files, compare_folders_mtp, execute_sync_mtp, list_mtp_devices,
    normalize_mtp_segments, pull_quick_mtp_controlled, send_quick_mtp_controlled,
};
pub use resume::{
    RESUME_CHECKPOINT_FILE, SyncCheckpoint, SyncResumeTarget, execute_sync_resumable,
    is_recoverable_network_error,
};
pub use security::{
    PairingPayload, SecurityManager, SecurityPolicy, SessionCipher, StreamRole, build_pairing_uri,
    generate_pairing_pin, generate_qr_png, parse_pairing_uri,
};
pub use transport::{
    BatchItem, CoreEvent, DEFAULT_P2P_PORT, RemoteClipboardPayload, ServerOptions,
    SharedFolderRegistry, TransferControl, TransferProgress, compare_folder_with_peer,
    compare_folders_remote, execute_sync_remote, execute_sync_remote_tracked,
    expand_paths_for_send, fetch_clipboard_from_peer, fetch_clipboard_payload_from_peer,
    pair_with_peer, ping_peer, push_folder_to_peer, send_clipboard_image_png, send_clipboard_text,
    send_quick_batch, send_quick_batch_controlled, send_quick_file, start_p2p_server,
    start_p2p_server_secure, start_p2p_server_with_options, sync_folder_by_direction,
    sync_folder_from_peer, sync_folder_with_policy,
};
pub use watcher::{FolderChangeEvent, diff_snapshots, spawn_folder_watcher};
