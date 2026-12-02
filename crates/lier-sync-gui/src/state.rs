// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::format::HistoryFilter;
use crate::tray::TrayState;
use iced::widget::image as iced_image;
use iced::{theme, window};
use lier_sync_core::{
    AppLanguage, AppTheme, BluetoothPeerInfo, ChannelDescriptor, ChannelPolicy, ClipboardGuard,
    ConflictResolutionPolicy, CoreEvent, DeviceIdentity, EcosystemAppStatus, FolderChangeEvent,
    PeerInfo, SecurityManager, SharedFolderRegistry, SyncDirection, SyncPreview, TransferControl,
    TransferProgress, TransferRecord,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    QuickSend,
    SyncFolders,
    Clipboard,
    Channels,
    Settings,
    About,
}

#[derive(Debug, Clone)]
pub struct SharedFolderItem {
    pub id: String,
    pub path: PathBuf,
    pub status: String,
    pub remote_addr: String,
    pub auto_sync: Arc<AtomicBool>,
    pub direction: SyncDirection,
    pub last_preview: Option<SyncPreview>,
    pub conflict_policy: ConflictResolutionPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct ToastItem {
    pub id: u64,
    pub message: String,
    pub kind: ToastKind,
}

#[derive(Debug, Clone)]
pub struct PendingIncomingOffer {
    pub transfer_id: String,
    pub from_peer: String,
    pub file_name: String,
    pub rel_path: Option<String>,
    pub file_size: u64,
    pub responder: Arc<Mutex<Option<oneshot::Sender<bool>>>>,
}

#[derive(Debug, Clone, Default)]
pub struct LocalClipboardPreview {
    pub text_preview: Option<String>,
    pub image_handle: Option<iced_image::Handle>,
    pub image_dims: Option<(u32, u32)>,
}

#[derive(Clone)]
pub struct ReceiverHandle<T>(pub u64, pub Arc<tokio::sync::Mutex<mpsc::Receiver<T>>>);

impl<T> std::hash::Hash for ReceiverHandle<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

#[derive(Debug, Clone)]
pub enum UiUpdate {
    Peers(Vec<PeerInfo>),
    QuickSendProgress(TransferProgress),
    QuickSendFinished {
        message: String,
        ok: bool,
        cancelled: bool,
    },
    SentFilesRecorded(Vec<TransferRecord>),
    Log(String),
    FolderStatus(String, String),
    FolderChanged(FolderChangeEvent),
    FolderPreview(String, SyncPreview),
    PingResult {
        addr: SocketAddr,
        latency_ms: Option<u128>,
        message: String,
    },
    PairFinished {
        message: String,
        ok: bool,
    },
    EcosystemApps(Vec<EcosystemAppStatus>),
    ExternalFilesQueued {
        paths: Vec<PathBuf>,
        focus: bool,
    },
    ToastExpire(u64),
    TrayOpenWindow,
    TrayPushClipboard,
    TrayPullClipboard,
    TrayOpenDownloads,
    TrayExit,
}

#[derive(Debug, Clone)]
pub enum Message {
    CoreEventReceived(CoreEvent),
    UiUpdateReceived(UiUpdate),
    SystemThemeChanged(theme::Mode),
    KeyPressed(iced::keyboard::Key, iced::keyboard::Modifiers),

    WindowCloseRequested(window::Id),
    ShowOrFocusWindow,
    HideToTray,
    ExitApp,
    SelectTab(ActiveTab),
    SelectPeer(usize),
    ManualAddrChanged(String),
    CopyMyAddress,
    PingTarget,
    OpenDownloadsFolder,
    OpenPath(PathBuf),
    RevealPath(PathBuf),

    // Quick Send & History
    PickFiles,
    PickFolderForSend,
    FilesPicked(Vec<PathBuf>),
    FilesHovered,
    FilesHoveredLeft,
    FileDropped(PathBuf),
    RemoveQueuedItem(usize),
    ClearQueue,
    ClearTransferHistory,
    HistorySearchChanged(String),
    HistoryFilterChanged(HistoryFilter),
    RetryTransfer(PathBuf),
    SendBatch,
    TogglePauseTransfer,
    CancelTransfer,
    RespondIncomingTransfer(String, bool),

    // Folder Sync
    NewFolderIdChanged(String),
    NewFolderRemoteChanged(String),
    NewFolderDirectionSelected(SyncDirection),
    PickSyncFolder,
    SyncFolderPicked(Option<PathBuf>),
    ToggleFolderAuto(usize, bool),
    ChangeFolderDirection(usize, SyncDirection),
    ChangeFolderConflictPolicy(usize, ConflictResolutionPolicy),
    OpenOrCreateIgnoreFile(usize),
    RemoveFolder(usize),
    CompareFolder(usize),
    SyncFolder(usize),

    // Clipboard
    ToggleAutoClipboard(bool),
    SendClipboardNow,
    PullClipboardNow,
    RefreshClipboardPreview,
    CopyHistoryClipboard(usize),

    // Channels & Settings
    SelectChannelPolicy(ChannelPolicy),
    RelayEndpointChanged(String),
    SelectLanguage(AppLanguage),
    SelectTheme(AppTheme),
    ToggleMinimizeToTray(bool),
    ToggleConfirmIncoming(bool),
    ToggleNotifyOnReceive(bool),
    ToggleAutostart(bool),
    AutostartResult(bool, std::result::Result<(), String>),
    ToggleLogsDrawer,
    ClearLogs,
    DismissToast(u64),

    // Security & Pairing
    ToggleEncryptTransport(bool),
    ToggleWhitelistOnly(bool),
    RotatePairingPin,
    PairPinInputChanged(String),
    PairTargetPeer,
    RemoveTrustedPeer(String),

    // Bluetooth & System Share
    RefreshBtDevices,
    SelectBtDevice(String),
    SendClipboardBluetooth,
    SendQueueBluetooth,
    InstallSendToShortcut,
    SendToInstallResult(std::result::Result<PathBuf, String>),
    RemoveSendToShortcut,
    SendToRemoveResult(std::result::Result<(), String>),
    RefreshEcosystem,
}

pub struct LierSyncApp {
    pub rt: Arc<tokio::runtime::Runtime>,
    pub main_window: Option<window::Id>,
    pub tray: Option<TrayState>,
    pub logo_handle: iced_image::Handle,
    pub qr_handle: iced_image::Handle,
    pub language: AppLanguage,
    pub theme_pref: AppTheme,
    pub system_is_dark: bool,
    pub identity: DeviceIdentity,
    pub security: SecurityManager,
    pub pair_pin_input: String,
    pub pair_status: String,
    pub bt_devices: Vec<BluetoothPeerInfo>,
    pub selected_bt_mac: String,
    pub p2p_port: u16,
    pub bridge_port: u16,
    pub ecosystem_apps: Vec<EcosystemAppStatus>,
    pub local_addr_label: String,
    pub receive_dir: PathBuf,
    pub tab: ActiveTab,

    pub peers: Vec<PeerInfo>,
    pub peer_latencies: HashMap<SocketAddr, u128>,
    pub selected_peer_idx: Option<usize>,
    pub manual_addr: String,
    pub ping_status: String,

    pub send_queue: Vec<PathBuf>,
    pub drag_hovering: bool,
    pub transfer_history: Vec<TransferRecord>,
    pub history_search: String,
    pub history_filter: HistoryFilter,
    pub send_progress: f32,
    pub file_progress: f32,
    pub send_status: String,
    pub transfer_active: bool,
    pub transfer_started_at: Option<Instant>,
    pub transfer_speed_bps: f64,
    pub transfer_eta_secs: Option<u64>,
    pub active_transfer_control: Option<TransferControl>,

    pub confirm_incoming_files: bool,
    pub confirm_incoming_flag: Arc<AtomicBool>,
    pub pending_incoming: Vec<PendingIncomingOffer>,

    pub minimize_to_tray_on_close: bool,
    pub notify_on_receive: bool,
    pub autostart: bool,
    pub sendto_installed: bool,

    pub shared_folders: Vec<SharedFolderItem>,
    pub new_folder_id: String,
    pub new_folder_remote: String,
    pub new_folder_direction: SyncDirection,
    pub folder_registry: SharedFolderRegistry,

    pub auto_clipboard: bool,
    pub auto_clipboard_flag: Arc<AtomicBool>,
    pub clipboard_targets: Arc<Mutex<Vec<SocketAddr>>>,
    pub clipboard_guard: ClipboardGuard,
    pub clipboard_preview: LocalClipboardPreview,

    pub channel_policy: ChannelPolicy,
    pub relay_endpoint: String,
    pub channels: Vec<ChannelDescriptor>,

    pub logs: Vec<String>,
    pub logs_open: bool,
    pub toasts: Vec<ToastItem>,
    pub next_toast_id: u64,

    pub ui_rx_handle: ReceiverHandle<UiUpdate>,
    pub ui_tx: mpsc::Sender<UiUpdate>,
    pub core_rx_handle: ReceiverHandle<CoreEvent>,
}
