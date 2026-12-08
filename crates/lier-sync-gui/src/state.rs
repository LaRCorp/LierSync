// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::format::HistoryFilter;
use crate::tray::TrayState;
use iced::widget::image as iced_image;
use iced::{theme, window};
use lier_sync_core::{
    AppLanguage, AppTheme, BluetoothPeerInfo, ChannelDescriptor, ChannelPolicy, ClipboardGuard,
    ComparisonItem, ComparisonResult, ConflictResolutionPolicy, CoreEvent, DeviceIdentity,
    DiffStatus, EcosystemAppStatus, FolderChangeEvent, FolderSyncProgress, FolderSyncReport,
    FtpServerEvent, FtpServerHandle, FtpTargetConfig, IncomingTransferPolicy, LegacyFilePolicy,
    MtpDeviceInfo, PeerInfo, SecurityManager, SharedFolderRegistry, SyncAction, SyncCheckpoint,
    SyncDirection, SyncEndpoint, SyncPreset, SyncPreview, TransferControl, TransferProgress,
    TransferRecord, default_action_for,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    QuickSend,
    FolderSync,
    SyncFolders,
    Clipboard,
    Channels,
    Settings,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderSyncTargetMode {
    Local,
    Remote,
    Ftp,
    Mtp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickSendTargetMode {
    Peer,
    Bluetooth,
    Ftp,
    Mtp,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncFolderTargetMode {
    Peer,
    Local,
    Ftp,
    Mtp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetContext {
    QuickSend,
    NewSyncFolder,
}

#[derive(Debug, Clone)]
pub struct EndpointDraft {
    pub peer_idx: Option<usize>,
    pub peer_addr: String,
    pub peer_remote_folder: String,
    pub local_path: String,
    pub ftp_host: String,
    pub ftp_port: String,
    pub ftp_user: String,
    pub ftp_pass: String,
    pub ftp_path: String,
    pub mtp_selected_idx: Option<usize>,
    pub mtp_path: String,
}

impl EndpointDraft {
    pub fn with_default_addr(default_addr: String) -> Self {
        Self {
            peer_idx: None,
            peer_addr: default_addr,
            peer_remote_folder: String::new(),
            local_path: String::new(),
            ftp_host: "192.168.43.1".to_string(),
            ftp_port: "2121".to_string(),
            ftp_user: String::new(),
            ftp_pass: String::new(),
            ftp_path: "/".to_string(),
            mtp_selected_idx: Some(0),
            mtp_path: "Internal shared storage/Download/LierSync".to_string(),
        }
    }

    pub fn resolve_peer_addr(&self, peers: &[PeerInfo]) -> Option<SocketAddr> {
        if let Some(idx) = self.peer_idx
            && let Some(peer) = peers.get(idx)
        {
            return Some(peer.addr);
        }
        self.peer_addr.trim().parse::<SocketAddr>().ok()
    }

    pub fn build_ftp_config(&self) -> std::result::Result<FtpTargetConfig, ()> {
        let host = self.ftp_host.trim().to_string();
        if host.is_empty() {
            return Err(());
        }
        let port = self.ftp_port.trim().parse::<u16>().map_err(|_| ())?;
        Ok(FtpTargetConfig {
            host,
            port,
            username: self.ftp_user.trim().to_string(),
            password: self.ftp_pass.clone(),
            remote_dir: if self.ftp_path.trim().is_empty() {
                "/".to_string()
            } else {
                self.ftp_path.trim().to_string()
            },
        })
    }

    pub fn to_sync_endpoint(
        &self,
        mode: SyncFolderTargetMode,
        peers: &[PeerInfo],
        mtp_devices: &[MtpDeviceInfo],
    ) -> std::result::Result<SyncEndpoint, &'static str> {
        match mode {
            SyncFolderTargetMode::Peer => {
                let Some(addr) = self.resolve_peer_addr(peers) else {
                    return Err("invalid_peer");
                };
                let rf = self.peer_remote_folder.trim().to_string();
                Ok(SyncEndpoint::Peer {
                    addr: addr.to_string(),
                    remote_folder: if rf.is_empty() { None } else { Some(rf) },
                })
            }
            SyncFolderTargetMode::Local => {
                let p = self.local_path.trim().to_string();
                if p.is_empty() {
                    return Err("empty_local");
                }
                Ok(SyncEndpoint::Local { path: p })
            }
            SyncFolderTargetMode::Ftp => {
                let Ok(cfg) = self.build_ftp_config() else {
                    return Err("invalid_ftp");
                };
                Ok(SyncEndpoint::from_ftp_config(&cfg))
            }
            SyncFolderTargetMode::Mtp => {
                let Some(dev) = self.mtp_selected_idx.and_then(|i| mtp_devices.get(i)) else {
                    return Err("no_mtp");
                };
                Ok(SyncEndpoint::Mtp {
                    device_id: dev.device_id.clone(),
                    device_label: dev.display_label(),
                    subpath: self.mtp_path.trim().to_string(),
                })
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderSyncFilter {
    All,
    Actionable,
    PushRight,
    PullLeft,
    Moved,
    OnlyLeft,
    OnlyRight,
    Different,
    NewerLeft,
    NewerRight,
    Conflicts,
    Deletes,
    Skipped,
    Identical,
}

impl FolderSyncFilter {
    pub fn label(self, lang: AppLanguage) -> &'static str {
        match (self, lang) {
            (Self::All, AppLanguage::Ru) => "Все файлы",
            (Self::All, _) => "All files",
            (Self::Actionable, AppLanguage::Ru) => "К выполнению",
            (Self::Actionable, _) => "Actionable",
            (Self::PushRight, AppLanguage::Ru) => "→ Передать вправо",
            (Self::PushRight, _) => "→ Send right",
            (Self::PullLeft, AppLanguage::Ru) => "← Скачать влево",
            (Self::PullLeft, _) => "← Pull left",
            (Self::Moved, AppLanguage::Ru) => "=> Перемещённые",
            (Self::Moved, _) => "=> Moved",
            (Self::OnlyLeft, AppLanguage::Ru) => "Только слева",
            (Self::OnlyLeft, _) => "Only Left",
            (Self::OnlyRight, AppLanguage::Ru) => "Только справа",
            (Self::OnlyRight, _) => "Only Right",
            (Self::Different, AppLanguage::Ru) => "Разные (все)",
            (Self::Different, _) => "Different (all)",
            (Self::NewerLeft, AppLanguage::Ru) => "Новее слева",
            (Self::NewerLeft, _) => "Newer Left",
            (Self::NewerRight, AppLanguage::Ru) => "Новее справа",
            (Self::NewerRight, _) => "Newer Right",
            (Self::Conflicts, AppLanguage::Ru) => "Конфликты",
            (Self::Conflicts, _) => "Conflicts",
            (Self::Deletes, AppLanguage::Ru) => "К удалению",
            (Self::Deletes, _) => "Pending deletes",
            (Self::Skipped, AppLanguage::Ru) => "Отключённые (пропуск)",
            (Self::Skipped, _) => "Unchecked / Skipped",
            (Self::Identical, AppLanguage::Ru) => "Одинаковые",
            (Self::Identical, _) => "Identical",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderSyncCategory {
    OnlyLeft,
    OnlyRight,
    NewerLeft,
    NewerRight,
    Moved,
    Conflicts,
    Deletes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderSyncBatchOp {
    CopyLeftToRight,
    CopyRightToLeft,
    MoveRight,
    KeepBoth,
    DeleteRight,
    DeleteLeft,
    Skip,
    RestorePreset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderSyncConflictChoice {
    KeepLeft,
    KeepRight,
    KeepBoth,
    Skip,
}

#[derive(Debug, Clone)]
pub struct SharedFolderItem {
    pub id: String,
    pub path: PathBuf,
    pub status: String,
    pub remote_addr: String,
    pub target: SyncEndpoint,
    pub auto_sync: Arc<AtomicBool>,
    pub direction: SyncDirection,
    pub legacy_policy: LegacyFilePolicy,
    pub legacy_flag: Arc<std::sync::atomic::AtomicU8>,
    pub last_preview: Option<SyncPreview>,
    pub legacy_preview_count: usize,
    pub conflict_policy: ConflictResolutionPolicy,
    pub conflict_flag: Arc<std::sync::atomic::AtomicU8>,
    pub sync_lock: Arc<tokio::sync::Mutex<()>>,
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
    pub peer_trusted: bool,
    pub medium: String,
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
    FolderPreview(String, SyncPreview, usize),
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
    FolderSyncCompared(std::result::Result<ComparisonResult, String>),
    FolderSyncProgress(FolderSyncProgress),
    FolderSyncFinished(std::result::Result<FolderSyncReport, String>),
    MtpDevices(std::result::Result<Vec<MtpDeviceInfo>, String>),
    FtpServerStarted(std::result::Result<(FtpServerHandle, String), String>),
    FtpServerActivity(FtpServerEvent),
}

#[derive(Debug, Clone)]
pub enum Message {
    CoreEventReceived(CoreEvent),
    UiUpdateReceived(UiUpdate),
    SystemThemeChanged(theme::Mode),
    KeyPressed(iced::keyboard::Key, iced::keyboard::Modifiers),
    ModifiersChanged(iced::keyboard::Modifiers),

    WindowCloseRequested(window::Id),
    ShowOrFocusWindow,
    HideToTray,
    ExitApp,
    SelectTab(ActiveTab),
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
    QuickSendPull,
    QuickSendModeChanged(QuickSendTargetMode),
    TogglePauseTransfer,
    CancelTransfer,
    RespondIncomingTransfer(String, bool),
    RespondIncomingTransferAll(String, bool),
    ConfirmOutgoingSend(bool),

    // Shared Endpoint Draft Inputs (QuickSend / NewSyncFolder)
    DraftPeerSelected(TargetContext, usize),
    DraftPeerAddrChanged(TargetContext, String),
    DraftPeerRemoteChanged(TargetContext, String),
    DraftLocalChanged(TargetContext, String),
    DraftPickLocal(TargetContext),
    DraftLocalPicked(TargetContext, Option<PathBuf>),
    DraftFtpHostChanged(TargetContext, String),
    DraftFtpPortChanged(TargetContext, String),
    DraftFtpUserChanged(TargetContext, String),
    DraftFtpPassChanged(TargetContext, String),
    DraftFtpPathChanged(TargetContext, String),
    DraftMtpSelect(TargetContext, usize),
    DraftMtpPathChanged(TargetContext, String),

    // Folder Sync
    NewFolderIdChanged(String),
    NewFolderDirectionSelected(SyncDirection),
    NewFolderModeChanged(SyncFolderTargetMode),
    NewFolderLegacyPolicySelected(LegacyFilePolicy),
    NewFolderConflictPolicySelected(ConflictResolutionPolicy),
    PickSyncFolder,
    SyncFolderPicked(Option<PathBuf>),
    ToggleFolderAuto(usize, bool),
    ChangeFolderDirection(usize, SyncDirection),
    ChangeFolderConflictPolicy(usize, ConflictResolutionPolicy),
    ChangeFolderLegacyPolicy(usize, LegacyFilePolicy),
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
    SelectIncomingPolicy(IncomingTransferPolicy),
    ToggleConfirmOutgoing(bool),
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

    // One-time Folder Sync
    FolderSyncLeftChanged(String),
    PickFolderSyncLeft,
    FolderSyncLeftPicked(Option<PathBuf>),
    FolderSyncTargetModeChanged(FolderSyncTargetMode),
    FolderSyncRightLocalChanged(String),
    PickFolderSyncRightLocal,
    FolderSyncRightLocalPicked(Option<PathBuf>),
    FolderSyncRemotePathChanged(String),
    FolderSyncFtpHostChanged(String),
    FolderSyncFtpPortChanged(String),
    FolderSyncFtpUserChanged(String),
    FolderSyncFtpPassChanged(String),
    FolderSyncFtpPathChanged(String),
    FolderSyncMtpRefresh,
    FolderSyncMtpSelectDevice(usize),
    FolderSyncMtpPathChanged(String),
    FolderSyncToggleHash(bool),
    FolderSyncCompare,
    FolderSyncTogglePause,
    FolderSyncResumeSaved,
    FolderSyncDiscardSaved,
    FolderSyncCancel,
    FolderSyncApplyPreset(SyncPreset),
    FolderSyncCycleItemAction(String),
    FolderSyncSearchChanged(String),
    FolderSyncFilterChanged(FolderSyncFilter),
    FolderSyncDirFilterChanged(String),
    FolderSyncExtFilterChanged(String),
    FolderSyncClearFilters,
    FolderSyncToggleItemEnabled(String, bool),
    FolderSyncToggleCategory(FolderSyncCategory, bool),
    FolderSyncToggleFilteredEnabled(bool),
    FolderSyncToggleRowSelect(String),
    FolderSyncSelectAllFiltered(bool),
    FolderSyncBatchAction(FolderSyncBatchOp),
    FolderSyncShowMoreRows,
    FolderSyncShowAllRows,
    FolderSyncOpenConflictsModal,
    FolderSyncCloseConflictsModal,
    FolderSyncResolveConflict(String, FolderSyncConflictChoice),
    FolderSyncResolveAllConflicts(FolderSyncConflictChoice),
    FolderSyncRequestExecute,
    FolderSyncConfirmDeleteModal(bool),

    // Built-in FTP Server
    FtpServerPortChanged(String),
    FtpServerRootChanged(String),
    PickFtpServerRoot,
    FtpServerRootPicked(Option<PathBuf>),
    FtpServerUserChanged(String),
    FtpServerPassChanged(String),
    FtpServerToggleReadOnly(bool),
    FtpServerToggleStart,
    CopyFtpServerUrl,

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
    pub incoming_policy: IncomingTransferPolicy,
    pub incoming_policy_atomic: Arc<AtomicU8>,
    pub confirm_outgoing_send: bool,
    pub outgoing_confirm_modal: bool,
    pub pending_incoming: Vec<PendingIncomingOffer>,
    pub batch_peer_decisions: HashMap<String, (bool, Instant)>,

    pub qs_target_mode: QuickSendTargetMode,
    pub qs_draft: EndpointDraft,

    pub minimize_to_tray_on_close: bool,
    pub notify_on_receive: bool,
    pub autostart: bool,
    pub sendto_installed: bool,

    pub shared_folders: Vec<SharedFolderItem>,
    pub new_folder_id: String,
    pub new_folder_remote: String,
    pub new_folder_direction: SyncDirection,
    pub new_folder_target_mode: SyncFolderTargetMode,
    pub new_folder_draft: EndpointDraft,
    pub new_folder_legacy_policy: LegacyFilePolicy,
    pub new_folder_conflict_policy: ConflictResolutionPolicy,
    pub folder_registry: SharedFolderRegistry,

    // One-time Folder Sync
    pub folder_sync_left: String,
    pub folder_sync_target_mode: FolderSyncTargetMode,
    pub folder_sync_right_local: String,
    pub folder_sync_remote_path: String,
    pub folder_sync_ftp_host: String,
    pub folder_sync_ftp_port: String,
    pub folder_sync_ftp_user: String,
    pub folder_sync_ftp_pass: String,
    pub folder_sync_ftp_path: String,
    pub folder_sync_mtp_devices: Vec<MtpDeviceInfo>,
    pub folder_sync_mtp_selected_idx: Option<usize>,
    pub folder_sync_mtp_path: String,
    pub folder_sync_compute_hash: bool,
    pub folder_sync_preset: SyncPreset,
    pub folder_sync_search: String,
    pub folder_sync_filter: FolderSyncFilter,
    pub folder_sync_dir_filter: String,
    pub folder_sync_ext_filter: String,
    pub folder_sync_visible_limit: usize,
    pub folder_sync_selected: HashSet<String>,
    pub folder_sync_last_clicked: Option<String>,
    pub folder_sync_saved_actions: HashMap<String, SyncAction>,
    pub current_modifiers: iced::keyboard::Modifiers,
    pub folder_sync_result: Option<ComparisonResult>,
    pub folder_sync_comparing: bool,
    pub folder_sync_running: bool,
    pub folder_sync_paused: bool,
    pub folder_sync_progress: Option<FolderSyncProgress>,
    pub folder_sync_started_at: Option<Instant>,
    pub folder_sync_status: String,
    pub folder_sync_control: Option<TransferControl>,
    pub folder_sync_saved_checkpoint: Option<SyncCheckpoint>,
    pub folder_sync_conflicts_modal: bool,
    pub folder_sync_confirm_delete_modal: bool,
    pub remote_activity_banner: Option<String>,

    // Built-in FTP Server
    pub ftp_server_port: String,
    pub ftp_server_root: String,
    pub ftp_server_user: String,
    pub ftp_server_pass: String,
    pub ftp_server_read_only: bool,
    pub ftp_server_handle: Option<FtpServerHandle>,
    pub ftp_server_url: String,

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

/// Cycle the per-file action when clicking the center arrow/action cell.
pub fn cycle_sync_action(status: DiffStatus, current: SyncAction) -> SyncAction {
    match status {
        DiffStatus::OnlyLeft => match current {
            SyncAction::CopyLeftToRight => SyncAction::DeleteLeft,
            SyncAction::DeleteLeft => SyncAction::Skip,
            _ => SyncAction::CopyLeftToRight,
        },
        DiffStatus::OnlyRight => match current {
            SyncAction::CopyRightToLeft => SyncAction::DeleteRight,
            SyncAction::DeleteRight => SyncAction::Skip,
            _ => SyncAction::CopyRightToLeft,
        },
        DiffStatus::Different | DiffStatus::Conflict => match current {
            SyncAction::CopyLeftToRight => SyncAction::CopyRightToLeft,
            SyncAction::CopyRightToLeft => SyncAction::KeepBoth,
            SyncAction::KeepBoth => SyncAction::Skip,
            _ => SyncAction::CopyLeftToRight,
        },
        DiffStatus::Identical => match current {
            SyncAction::Skip => SyncAction::CopyLeftToRight,
            _ => SyncAction::Skip,
        },
        DiffStatus::Moved => match current {
            SyncAction::MoveRight => SyncAction::CopyLeftToRight,
            SyncAction::CopyLeftToRight => SyncAction::Skip,
            _ => SyncAction::MoveRight,
        },
    }
}

/// Map a conflict modal choice onto a concrete `SyncAction`.
pub fn resolve_conflict_action(choice: FolderSyncConflictChoice) -> SyncAction {
    match choice {
        FolderSyncConflictChoice::KeepLeft => SyncAction::CopyLeftToRight,
        FolderSyncConflictChoice::KeepRight => SyncAction::CopyRightToLeft,
        FolderSyncConflictChoice::KeepBoth => SyncAction::KeepBoth,
        FolderSyncConflictChoice::Skip => SyncAction::Skip,
    }
}

/// Determine whether an item belongs to a quick-toggle category checkbox.
pub fn item_matches_category(item: &ComparisonItem, cat: FolderSyncCategory) -> bool {
    match cat {
        FolderSyncCategory::OnlyLeft => item.status == DiffStatus::OnlyLeft,
        FolderSyncCategory::OnlyRight => item.status == DiffStatus::OnlyRight,
        FolderSyncCategory::NewerLeft => {
            item.status == DiffStatus::Different
                && item
                    .left
                    .as_ref()
                    .zip(item.right.as_ref())
                    .is_some_and(|(l, r)| l.mtime >= r.mtime)
        }
        FolderSyncCategory::NewerRight => {
            item.status == DiffStatus::Different
                && item
                    .left
                    .as_ref()
                    .zip(item.right.as_ref())
                    .is_some_and(|(l, r)| r.mtime > l.mtime)
        }
        FolderSyncCategory::Moved => item.status == DiffStatus::Moved,
        FolderSyncCategory::Conflicts => item.status == DiffStatus::Conflict,
        FolderSyncCategory::Deletes => matches!(
            item.action,
            SyncAction::DeleteLeft | SyncAction::DeleteRight
        ),
    }
}

/// Extract distinct top-level folder buckets (`"(root)"`, `"Rock/"`, ...) and file extensions (`".mp3"`, ...).
pub fn extract_folder_and_ext_options(items: &[ComparisonItem]) -> (Vec<String>, Vec<String>) {
    let mut dirs = BTreeSet::new();
    let mut exts = BTreeSet::new();
    for item in items {
        if let Some((top, _)) = item.rel_path.split_once('/') {
            if !top.is_empty() {
                dirs.insert(format!("{top}/"));
            }
        } else {
            dirs.insert("(root)".to_string());
        }
        let fname = item.rel_path.rsplit('/').next().unwrap_or(&item.rel_path);
        if let Some((_, ext)) = fname.rsplit_once('.')
            && !ext.is_empty()
            && ext.len() <= 10
        {
            exts.insert(format!(".{}", ext.to_ascii_lowercase()));
        }
    }
    (dirs.into_iter().collect(), exts.into_iter().collect())
}

/// Toggle `enabled` (`true` = active action, `false` = `Skip`) on a single item while preserving its
/// prior action in `saved_actions` so re-checking restores it cleanly without affecting other filters.
pub fn set_item_enabled(
    item: &mut ComparisonItem,
    enabled: bool,
    saved_actions: &mut HashMap<String, SyncAction>,
    preset: SyncPreset,
) {
    if enabled {
        let restored = saved_actions
            .remove(&item.rel_path)
            .filter(|a| *a != SyncAction::Skip)
            .unwrap_or_else(|| {
                let def = default_action_for(
                    item.status,
                    item.left.as_ref(),
                    item.right.as_ref(),
                    preset,
                );
                if def != SyncAction::Skip {
                    def
                } else {
                    match item.status {
                        DiffStatus::Conflict => SyncAction::KeepBoth,
                        DiffStatus::Moved => SyncAction::MoveRight,
                        DiffStatus::OnlyLeft => SyncAction::CopyLeftToRight,
                        DiffStatus::OnlyRight => SyncAction::CopyRightToLeft,
                        DiffStatus::Different | DiffStatus::Identical => {
                            SyncAction::CopyLeftToRight
                        }
                    }
                }
            });
        item.action = restored;
    } else if item.action != SyncAction::Skip {
        saved_actions.insert(item.rel_path.clone(), item.action);
        item.action = SyncAction::Skip;
    }
}

/// Check if a file path matches search tokens (space-separated; `!word` or `-word` excludes).
fn matches_search_query(rel_path: &str, legacy_path: Option<&str>, search: &str) -> bool {
    let trimmed = search.trim();
    if trimmed.is_empty() {
        return true;
    }
    let low = rel_path.to_lowercase();
    let leg_low = legacy_path.map(|s| s.to_lowercase());
    for raw_tok in trimmed.split_whitespace() {
        let (neg, pat) = if let Some(rest) = raw_tok.strip_prefix('!') {
            (true, rest)
        } else if let Some(rest) = raw_tok.strip_prefix('-') {
            (true, rest)
        } else {
            (false, raw_tok)
        };
        if pat.is_empty() {
            continue;
        }
        let pat_low = pat.to_lowercase();
        let hit = low.contains(&pat_low) || leg_low.as_ref().is_some_and(|l| l.contains(&pat_low));
        if neg && hit {
            return false;
        }
        if !neg && !hit {
            return false;
        }
    }
    true
}

/// Filter comparison items by status/action filter, top-level subfolder, extension, and smart search.
pub fn filtered_folder_sync_items<'a>(
    items: &'a [ComparisonItem],
    filter: FolderSyncFilter,
    dir_filter: &str,
    ext_filter: &str,
    search: &str,
) -> Vec<&'a ComparisonItem> {
    items
        .iter()
        .filter(|item| {
            let matches_filter = match filter {
                FolderSyncFilter::All => true,
                FolderSyncFilter::Actionable => item.action != SyncAction::Skip,
                FolderSyncFilter::PushRight => matches!(
                    item.action,
                    SyncAction::CopyLeftToRight | SyncAction::MoveRight
                ),
                FolderSyncFilter::PullLeft => item.action == SyncAction::CopyRightToLeft,
                FolderSyncFilter::Moved => item.status == DiffStatus::Moved,
                FolderSyncFilter::OnlyLeft => item.status == DiffStatus::OnlyLeft,
                FolderSyncFilter::OnlyRight => item.status == DiffStatus::OnlyRight,
                FolderSyncFilter::Different => item.status == DiffStatus::Different,
                FolderSyncFilter::NewerLeft => {
                    item_matches_category(item, FolderSyncCategory::NewerLeft)
                }
                FolderSyncFilter::NewerRight => {
                    item_matches_category(item, FolderSyncCategory::NewerRight)
                }
                FolderSyncFilter::Conflicts => item.status == DiffStatus::Conflict,
                FolderSyncFilter::Deletes => {
                    matches!(
                        item.action,
                        SyncAction::DeleteLeft | SyncAction::DeleteRight
                    )
                }
                FolderSyncFilter::Skipped => {
                    item.action == SyncAction::Skip && item.status != DiffStatus::Identical
                }
                FolderSyncFilter::Identical => item.status == DiffStatus::Identical,
            };
            if !matches_filter {
                return false;
            }
            if !dir_filter.is_empty() {
                if dir_filter == "(root)" {
                    if item.rel_path.contains('/') {
                        return false;
                    }
                } else if !item.rel_path.starts_with(dir_filter) {
                    return false;
                }
            }
            if !ext_filter.is_empty() {
                let fname = item.rel_path.rsplit('/').next().unwrap_or(&item.rel_path);
                let has_ext = fname
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| format!(".{}", ext.to_ascii_lowercase()) == ext_filter);
                if !has_ext {
                    return false;
                }
            }
            matches_search_query(&item.rel_path, item.legacy_right_path.as_deref(), search)
        })
        .collect()
}

/// Apply a safe batch action to a single item (respecting side existence when deleting).
pub fn apply_batch_op_to_item(
    item: &mut ComparisonItem,
    op: FolderSyncBatchOp,
    saved_actions: &mut HashMap<String, SyncAction>,
    preset: SyncPreset,
) {
    match op {
        FolderSyncBatchOp::CopyLeftToRight => {
            if item.left.is_some() {
                item.action = SyncAction::CopyLeftToRight;
                saved_actions.remove(&item.rel_path);
            }
        }
        FolderSyncBatchOp::CopyRightToLeft => {
            if item.right.is_some() {
                item.action = SyncAction::CopyRightToLeft;
                saved_actions.remove(&item.rel_path);
            }
        }
        FolderSyncBatchOp::MoveRight => {
            if item.legacy_right_path.is_some() {
                item.action = SyncAction::MoveRight;
                saved_actions.remove(&item.rel_path);
            } else if item.left.is_some() {
                item.action = SyncAction::CopyLeftToRight;
                saved_actions.remove(&item.rel_path);
            }
        }
        FolderSyncBatchOp::KeepBoth => {
            if item.left.is_some() && item.right.is_some() {
                item.action = SyncAction::KeepBoth;
                saved_actions.remove(&item.rel_path);
            }
        }
        FolderSyncBatchOp::DeleteRight => {
            if item.right.is_some() {
                item.action = SyncAction::DeleteRight;
                saved_actions.remove(&item.rel_path);
            }
        }
        FolderSyncBatchOp::DeleteLeft => {
            if item.left.is_some() {
                item.action = SyncAction::DeleteLeft;
                saved_actions.remove(&item.rel_path);
            }
        }
        FolderSyncBatchOp::Skip => {
            set_item_enabled(item, false, saved_actions, preset);
        }
        FolderSyncBatchOp::RestorePreset => {
            item.action =
                default_action_for(item.status, item.left.as_ref(), item.right.as_ref(), preset);
            saved_actions.remove(&item.rel_path);
        }
    }
}
