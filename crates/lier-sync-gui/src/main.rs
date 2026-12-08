// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod format;
mod i18n;
mod state;
mod system;
mod theme;
mod tray;
mod views;

use assets::{
    ICON_CHANNELS, ICON_CLIPBOARD, ICON_COPY, ICON_FOLDER, ICON_INFO, ICON_SEND, ICON_SETTINGS,
    ICON_SYNC, LOGO_PNG, icon,
};
use chrono::Local;
use format::{HistoryFilter, format_bytes};
use i18n::{folder_status_label, tr};
use iced::futures::{SinkExt, Stream};
use iced::keyboard::{Key, key};
use iced::widget::{Space, button, column, container, image as iced_image, row, stack, text};
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Size, Subscription, Task, Theme, event,
    stream, window,
};
use lier_sync_core::{
    AppConfig, ClipboardGuard, ConflictResolutionPolicy, CoreEvent, DEFAULT_P2P_PORT,
    DeviceIdentity, DiscoveryService, EcosystemBridgeContext, EcosystemBridgeEvent, FtpServerEvent,
    IGNORE_FILE_NAME, IgnoreRules, IncomingTransferPolicy, LIERSYNC_BRIDGE_PORT, LegacyFilePolicy,
    RemoteClipboardPayload, SecurityManager, SecurityPolicy, ServerOptions, SharedFolderConfig,
    SharedFolderRegistry, SyncCheckpoint, SyncDirection, SyncEndpoint, SyncPreset,
    SyncResumeTarget, TransferControl, TransferDirection, TransferRecord, apply_preset,
    build_pairing_uri, compare_folders_ftp, compare_folders_local_smart, compare_folders_mtp,
    compare_folders_remote, compare_shared_folder_endpoint, detect_local_ipv4s,
    execute_sync_resumable, fetch_clipboard_payload_from_peer, generate_qr_png,
    get_clipboard_image_png, get_clipboard_text, list_mtp_devices, list_paired_bluetooth_devices,
    pair_with_peer, ping_peer, probe_channels_for_lang, probe_ecosystem_apps,
    pull_quick_ftp_controlled, pull_quick_local_controlled, pull_quick_mtp_controlled,
    select_active_medium, send_bluetooth_clipboard_image, send_bluetooth_clipboard_text,
    send_bluetooth_quick_batch_controlled, send_clipboard_image_png, send_clipboard_text,
    send_quick_batch_controlled, send_quick_ftp_controlled, send_quick_local_controlled,
    send_quick_mtp_controlled, set_clipboard_image_png, set_clipboard_text, spawn_folder_watcher,
    start_bluetooth_server_with_options, start_ecosystem_bridge, start_ftp_server_with_events,
    start_p2p_server_with_options, sync_shared_folder_endpoint,
    try_forward_paths_to_running_instance,
};
use state::{
    ActiveTab, EndpointDraft, FolderSyncFilter, FolderSyncTargetMode, LierSyncApp,
    LocalClipboardPreview, Message, PendingIncomingOffer, QuickSendTargetMode, ReceiverHandle,
    SharedFolderItem, SyncFolderTargetMode, TargetContext, ToastItem, ToastKind, UiUpdate,
    apply_batch_op_to_item, cycle_sync_action, filtered_folder_sync_items, item_matches_category,
    resolve_conflict_action, set_item_enabled,
};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use system::{
    install_windows_sendto, is_windows_sendto_installed, open_in_os, reveal_in_os,
    send_os_notification, set_autostart, uninstall_windows_sendto,
};
use theme::{build_iced_theme, resolve_palette, secondary_btn_style, surface_card_style};
use tokio::sync::mpsc;
use tray::{create_tray_icon, spawn_tray_event_bridge};
use views::tab_button;

impl LierSyncApp {
    fn new() -> (Self, Task<Message>) {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("Failed to create Tokio runtime"),
        );

        let identity = DeviceIdentity::load_or_create().expect("Failed to load device identity");
        let receive_dir = DeviceIdentity::default_download_dir();
        let folder_registry = SharedFolderRegistry::new();
        let clipboard_guard = ClipboardGuard::new(50);

        let saved_cfg = AppConfig::load_from(&AppConfig::default_path());
        let lang = saved_cfg.language;
        let need_pin_save = saved_cfg.pairing_pin.trim().is_empty();
        let security = SecurityManager::new(SecurityPolicy {
            encrypt_transport: saved_cfg.encrypt_transport,
            whitelist_only: saved_cfg.whitelist_only,
            pairing_pin: saved_cfg.pairing_pin.clone(),
            trusted_peers: saved_cfg.trusted_peers.clone(),
        });

        let (core_tx, core_rx) = mpsc::channel::<CoreEvent>(128);
        let (ui_tx, ui_rx) = mpsc::channel::<UiUpdate>(128);

        let incoming_policy = saved_cfg.incoming_policy;
        let confirm_incoming_bool = incoming_policy != IncomingTransferPolicy::AutoAccept;
        let confirm_incoming_flag = Arc::new(AtomicBool::new(confirm_incoming_bool));
        let incoming_policy_atomic = Arc::new(AtomicU8::new(incoming_policy.as_u8()));
        let server_options = ServerOptions {
            confirm_incoming_files: Arc::clone(&confirm_incoming_flag),
            incoming_policy: Arc::clone(&incoming_policy_atomic),
        };

        let discovery = DiscoveryService::new();
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), DEFAULT_P2P_PORT);
        let bound_port = rt.block_on(async {
            match start_p2p_server_with_options(
                bind_addr,
                identity.clone(),
                receive_dir.clone(),
                folder_registry.clone(),
                clipboard_guard.clone(),
                discovery.clone(),
                security.clone(),
                server_options.clone(),
                core_tx.clone(),
            )
            .await
            {
                Ok(addr) => addr.port(),
                Err(_) => {
                    let fallback = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
                    start_p2p_server_with_options(
                        fallback,
                        identity.clone(),
                        receive_dir.clone(),
                        folder_registry.clone(),
                        clipboard_guard.clone(),
                        discovery.clone(),
                        security.clone(),
                        server_options.clone(),
                        core_tx.clone(),
                    )
                    .await
                    .map(|a| a.port())
                    .unwrap_or(DEFAULT_P2P_PORT)
                }
            }
        });

        let local_ips = detect_local_ipv4s();
        let local_addr_label = local_ips
            .first()
            .map(|ip| format!("{ip}:{bound_port}"))
            .unwrap_or_else(|| format!("127.0.0.1:{bound_port}"));

        {
            let _guard = rt.enter();
            let _ = discovery.start(identity.clone(), bound_port);
        }
        let _ = start_bluetooth_server_with_options(
            identity.clone(),
            receive_dir.clone(),
            clipboard_guard.clone(),
            security.clone(),
            server_options,
            core_tx.clone(),
        );
        let bt_devices = list_paired_bluetooth_devices();
        let selected_bt_mac = bt_devices
            .first()
            .map(|d| d.mac.clone())
            .unwrap_or_default();

        let ui_tx_peers = ui_tx.clone();
        let disc_poll = discovery.clone();
        rt.spawn(async move {
            loop {
                let list = disc_poll.peers().await;
                let _ = ui_tx_peers.send(UiUpdate::Peers(list)).await;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });

        let auto_clipboard_flag = Arc::new(AtomicBool::new(saved_cfg.auto_clipboard));
        let clipboard_targets: Arc<Mutex<Vec<SocketAddr>>> = Arc::new(Mutex::new(Vec::new()));
        let (bridge_tx, mut bridge_rx) = mpsc::channel::<EcosystemBridgeEvent>(32);
        let bridge_port = rt.block_on(async {
            let ctx = EcosystemBridgeContext {
                identity: identity.clone(),
                p2p_port: bound_port,
                targets: Arc::clone(&clipboard_targets),
                discovery: discovery.clone(),
                clipboard_guard: clipboard_guard.clone(),
                events: bridge_tx,
            };
            start_ecosystem_bridge(LIERSYNC_BRIDGE_PORT, ctx)
                .await
                .map(|a| a.port())
                .unwrap_or(0)
        });
        {
            let ui_tx_bridge = ui_tx.clone();
            rt.spawn(async move {
                while let Some(ev) = bridge_rx.recv().await {
                    match ev {
                        EcosystemBridgeEvent::Log(msg) => {
                            let _ = ui_tx_bridge.send(UiUpdate::Log(msg)).await;
                        }
                        EcosystemBridgeEvent::IncomingBridgeFiles {
                            source,
                            target,
                            count,
                            bytes,
                        } => {
                            let _ = ui_tx_bridge
                                .send(UiUpdate::Log(format!(
                                    "[{source}] -> {target}: {count} files ({bytes} B)"
                                )))
                                .await;
                        }
                        EcosystemBridgeEvent::QueueFiles { paths, focus } => {
                            let _ = ui_tx_bridge
                                .send(UiUpdate::ExternalFilesQueued { paths, focus })
                                .await;
                        }
                    }
                }
            });
            let ui_tx_eco = ui_tx.clone();
            rt.spawn(async move {
                let apps = probe_ecosystem_apps(bridge_port).await;
                let _ = ui_tx_eco.send(UiUpdate::EcosystemApps(apps)).await;
            });
        }
        {
            let flag = Arc::clone(&auto_clipboard_flag);
            let targets = Arc::clone(&clipboard_targets);
            let guard = clipboard_guard.clone();
            let id = identity.clone();
            let ui_tx_cb = ui_tx.clone();
            rt.spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    if !flag.load(Ordering::Relaxed) {
                        continue;
                    }
                    let addrs = targets.lock().map(|g| g.clone()).unwrap_or_default();
                    if addrs.is_empty() {
                        continue;
                    }
                    if let Ok(text) = get_clipboard_text() {
                        if let Some(hash) = guard.should_emit_local(&text) {
                            for addr in addrs {
                                guard.record_sent(&addr.to_string(), &text, &hash);
                                if let Err(e) = send_clipboard_text(addr, &id, &text).await {
                                    let _ = ui_tx_cb
                                        .send(UiUpdate::Log(format!(
                                            "Ошибка автобуфера ({addr}): {e}"
                                        )))
                                        .await;
                                }
                            }
                        }
                    } else if let Ok((w, h, png)) = get_clipboard_image_png() {
                        if let Some(hash) = guard.should_emit_local_image(&png) {
                            for addr in addrs {
                                guard.record_sent_image(&addr.to_string(), w, h, &png, &hash);
                                if let Err(e) =
                                    send_clipboard_image_png(addr, &id, w, h, png.clone()).await
                                {
                                    let _ = ui_tx_cb
                                        .send(UiUpdate::Log(format!(
                                            "Ошибка автобуфера ({addr}): {e}"
                                        )))
                                        .await;
                                }
                            }
                        }
                    }
                }
            });
        }

        let channels = probe_channels_for_lang(
            bound_port,
            Some(saved_cfg.relay_endpoint.as_str()).filter(|s| !s.is_empty()),
            lang,
        );
        let default_manual = if !saved_cfg.manual_addr.trim().is_empty() {
            saved_cfg.manual_addr.clone()
        } else {
            local_ips
                .first()
                .map(|ip| {
                    let o = ip.octets();
                    format!("{}.{}.{}.1:{DEFAULT_P2P_PORT}", o[0], o[1], o[2])
                })
                .unwrap_or_else(|| format!("127.0.0.1:{DEFAULT_P2P_PORT}"))
        };

        let tray = create_tray_icon(lang);
        if let Some(ref t) = tray {
            spawn_tray_event_bridge(t, ui_tx.clone());
        }

        let start_minimized = std::env::args().any(|a| a == "--minimized") && tray.is_some();
        let (main_window, open_task) = if start_minimized {
            (None, Task::none())
        } else {
            let (win_id, task) = window::open(main_window_settings());
            (Some(win_id), task.discard())
        };

        let logo_handle = iced_image::Handle::from_bytes(LOGO_PNG);
        let initial_uri = build_pairing_uri(
            &local_addr_label,
            &identity.device_id,
            &identity.device_name,
            &identity.fingerprint,
            &security.pairing_pin(),
        );
        let qr_png = generate_qr_png(&initial_uri, 200).unwrap_or_default();
        let qr_handle = iced_image::Handle::from_bytes(qr_png);

        let cli_send_queue: Vec<PathBuf> = std::env::args()
            .skip(1)
            .filter(|a| a != "--send" && a != "--minimized")
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .collect();

        let default_ftp_root = receive_dir.display().to_string();
        let saved_cp = SyncCheckpoint::load(&Self::folder_sync_checkpoint_path())
            .filter(|c| c.remaining_count() > 0);
        let mut app = Self {
            rt,
            main_window,
            tray,
            logo_handle,
            qr_handle,
            language: lang,
            theme_pref: saved_cfg.theme,
            system_is_dark: true,
            identity,
            security,
            pair_pin_input: String::new(),
            pair_status: String::new(),
            bt_devices,
            selected_bt_mac,
            p2p_port: bound_port,
            bridge_port,
            ecosystem_apps: Vec::new(),
            local_addr_label: local_addr_label.clone(),
            receive_dir,
            tab: ActiveTab::QuickSend,
            peers: Vec::new(),
            peer_latencies: HashMap::new(),
            selected_peer_idx: None,
            manual_addr: default_manual.clone(),
            ping_status: tr(lang, "Не проверялось", "Not checked").to_string(),
            send_queue: cli_send_queue,
            drag_hovering: false,
            transfer_history: saved_cfg.transfer_history,
            history_search: String::new(),
            history_filter: HistoryFilter::All,
            send_progress: 0.0,
            file_progress: 0.0,
            send_status: tr(
                lang,
                "Перетащите файлы или выберите их кнопками",
                "Drag & drop files here or pick them below",
            )
            .to_string(),
            transfer_active: false,
            transfer_started_at: None,
            transfer_speed_bps: 0.0,
            transfer_eta_secs: None,
            active_transfer_control: None,
            confirm_incoming_files: confirm_incoming_bool,
            confirm_incoming_flag,
            incoming_policy,
            incoming_policy_atomic,
            confirm_outgoing_send: saved_cfg.confirm_outgoing_send,
            outgoing_confirm_modal: false,
            pending_incoming: Vec::new(),
            batch_peer_decisions: HashMap::new(),
            qs_target_mode: QuickSendTargetMode::Peer,
            qs_draft: EndpointDraft::with_default_addr(default_manual.clone()),
            minimize_to_tray_on_close: saved_cfg.minimize_to_tray_on_close,
            notify_on_receive: saved_cfg.notify_on_receive,
            autostart: saved_cfg.autostart,
            sendto_installed: is_windows_sendto_installed(),
            shared_folders: Vec::new(),
            new_folder_id: "default".to_string(),
            new_folder_remote: default_manual.clone(),
            new_folder_direction: SyncDirection::Bidirectional,
            new_folder_target_mode: SyncFolderTargetMode::Peer,
            new_folder_draft: EndpointDraft::with_default_addr(default_manual),
            new_folder_legacy_policy: LegacyFilePolicy::Keep,
            new_folder_conflict_policy: ConflictResolutionPolicy::KeepBothCopy,
            folder_registry,
            folder_sync_left: String::new(),
            folder_sync_target_mode: FolderSyncTargetMode::Local,
            folder_sync_right_local: String::new(),
            folder_sync_remote_path: "default".to_string(),
            folder_sync_ftp_host: "192.168.43.1".to_string(),
            folder_sync_ftp_port: "2121".to_string(),
            folder_sync_ftp_user: String::new(),
            folder_sync_ftp_pass: String::new(),
            folder_sync_ftp_path: "/".to_string(),
            folder_sync_mtp_devices: list_mtp_devices().unwrap_or_default(),
            folder_sync_mtp_selected_idx: Some(0),
            folder_sync_mtp_path: String::new(),
            folder_sync_compute_hash: false,
            folder_sync_preset: SyncPreset::TwoWay,
            folder_sync_search: String::new(),
            folder_sync_filter: FolderSyncFilter::All,
            folder_sync_dir_filter: String::new(),
            folder_sync_ext_filter: String::new(),
            folder_sync_visible_limit: 250,
            folder_sync_selected: HashSet::new(),
            folder_sync_last_clicked: None,
            folder_sync_saved_actions: HashMap::new(),
            current_modifiers: iced::keyboard::Modifiers::default(),
            folder_sync_result: None,
            folder_sync_comparing: false,
            folder_sync_running: false,
            folder_sync_paused: false,
            folder_sync_progress: None,
            folder_sync_started_at: None,
            folder_sync_status: String::new(),
            folder_sync_control: None,
            folder_sync_saved_checkpoint: saved_cp,
            folder_sync_conflicts_modal: false,
            folder_sync_confirm_delete_modal: false,
            remote_activity_banner: None,
            ftp_server_port: "2121".to_string(),
            ftp_server_root: default_ftp_root,
            ftp_server_user: String::new(),
            ftp_server_pass: String::new(),
            ftp_server_read_only: false,
            ftp_server_handle: None,
            ftp_server_url: String::new(),
            auto_clipboard: saved_cfg.auto_clipboard,
            auto_clipboard_flag,
            clipboard_targets,
            clipboard_guard,
            clipboard_preview: LocalClipboardPreview::default(),
            channel_policy: saved_cfg.channel_policy,
            relay_endpoint: saved_cfg.relay_endpoint,
            channels,
            logs: vec![format!(
                "[{}] {}: {local_addr_label}",
                Local::now().format("%H:%M:%S"),
                tr(
                    lang,
                    "LierSync готов. Мой адрес",
                    "LierSync ready. My address"
                )
            )],
            logs_open: false,
            toasts: Vec::new(),
            next_toast_id: 1,
            ui_rx_handle: ReceiverHandle(1, Arc::new(tokio::sync::Mutex::new(ui_rx))),
            ui_tx,
            core_rx_handle: ReceiverHandle(2, Arc::new(tokio::sync::Mutex::new(core_rx))),
        };

        for f in saved_cfg.shared_folders {
            let target = f.effective_target();
            let dir = PathBuf::from(&f.path);
            app.mount_shared_folder(
                f.id,
                dir,
                target,
                f.auto_sync,
                f.direction,
                f.conflict_policy,
                f.legacy_policy,
                false,
            );
        }
        app.sync_clipboard_targets();
        app.refresh_clipboard_preview();
        if need_pin_save {
            app.save_config();
        }

        let sys_theme_task = iced::system::theme().map(Message::SystemThemeChanged);
        (app, Task::batch([open_task, sys_theme_task]))
    }

    fn title(&self, _window: window::Id) -> String {
        format!("LierSync v1.5 — {}", self.local_addr_label)
    }

    fn theme(&self, _window: window::Id) -> Theme {
        build_iced_theme(self.theme_pref, self.system_is_dark)
    }

    fn subscription(&self) -> Subscription<Message> {
        let core_sub = Subscription::run_with(self.core_rx_handle.clone(), core_event_stream)
            .map(Message::CoreEventReceived);
        let ui_sub = Subscription::run_with(self.ui_rx_handle.clone(), ui_update_stream)
            .map(Message::UiUpdateReceived);
        let closes = window::close_requests().map(Message::WindowCloseRequested);
        let sys_themes = iced::system::theme_changes().map(Message::SystemThemeChanged);
        let events = event::listen_with(|ev, _status, _id| match ev {
            iced::Event::Window(window::Event::FileHovered(_)) => Some(Message::FilesHovered),
            iced::Event::Window(window::Event::FilesHoveredLeft) => Some(Message::FilesHoveredLeft),
            iced::Event::Window(window::Event::FileDropped(path)) => {
                Some(Message::FileDropped(path))
            }
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                Some(Message::KeyPressed(key, modifiers))
            }
            iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers)) => {
                Some(Message::ModifiersChanged(modifiers))
            }
            _ => None,
        });

        Subscription::batch([core_sub, ui_sub, closes, sys_themes, events])
    }

    pub fn target_addr(&self) -> Option<SocketAddr> {
        if let Some(idx) = self.qs_draft.peer_idx.or(self.selected_peer_idx) {
            if let Some(peer) = self.peers.get(idx) {
                return Some(peer.addr);
            }
        }
        let qs = self.qs_draft.peer_addr.trim();
        if !qs.is_empty()
            && let Ok(addr) = qs.parse::<SocketAddr>()
        {
            return Some(addr);
        }
        self.manual_addr.trim().parse::<SocketAddr>().ok()
    }

    pub fn active_recipient_label(&self) -> String {
        let l = self.language;
        match self.qs_target_mode {
            QuickSendTargetMode::Peer => {
                if let Some(idx) = self.qs_draft.peer_idx.or(self.selected_peer_idx)
                    && let Some(peer) = self.peers.get(idx)
                {
                    return format!("{} ({})", peer.device_name, peer.addr);
                }
                if let Some(addr) = self.target_addr() {
                    format!("{}: {addr}", tr(l, "Вручную", "Manual"))
                } else {
                    tr(l, "Не выбран", "Not selected").to_string()
                }
            }
            QuickSendTargetMode::Bluetooth => {
                if self.selected_bt_mac.trim().is_empty() {
                    tr(l, "BT не выбран", "No BT device").to_string()
                } else {
                    let name = self
                        .bt_devices
                        .iter()
                        .find(|d| d.mac == self.selected_bt_mac)
                        .map(|d| d.name.as_str())
                        .unwrap_or("Bluetooth");
                    format!("Bluetooth: {name} ({})", self.selected_bt_mac)
                }
            }
            QuickSendTargetMode::Ftp => match self.qs_draft.build_ftp_config() {
                Ok(cfg) => format!("ftp://{}:{}{}", cfg.host, cfg.port, cfg.remote_dir),
                Err(()) => tr(l, "FTP не настроен", "FTP incomplete").to_string(),
            },
            QuickSendTargetMode::Mtp => {
                if let Some(dev) = self
                    .qs_draft
                    .mtp_selected_idx
                    .and_then(|i| self.folder_sync_mtp_devices.get(i))
                {
                    let sub = self.qs_draft.mtp_path.trim();
                    if sub.is_empty() {
                        format!("USB MTP: {}", dev.display_label())
                    } else {
                        format!("USB MTP: {} / {sub}", dev.display_label())
                    }
                } else {
                    tr(l, "MTP не выбран", "No MTP device").to_string()
                }
            }
            QuickSendTargetMode::Local => {
                let p = self.qs_draft.local_path.trim();
                if p.is_empty() {
                    tr(l, "Папка не выбрана", "No folder").to_string()
                } else {
                    format!("{}: {p}", tr(l, "Локально", "Local"))
                }
            }
        }
    }

    pub fn quick_send_ready(&self) -> bool {
        match self.qs_target_mode {
            QuickSendTargetMode::Peer => self.target_addr().is_some(),
            QuickSendTargetMode::Bluetooth => !self.selected_bt_mac.trim().is_empty(),
            QuickSendTargetMode::Ftp => self.qs_draft.build_ftp_config().is_ok(),
            QuickSendTargetMode::Mtp => self
                .qs_draft
                .mtp_selected_idx
                .and_then(|i| self.folder_sync_mtp_devices.get(i))
                .is_some(),
            QuickSendTargetMode::Local => !self.qs_draft.local_path.trim().is_empty(),
        }
    }

    pub fn quick_send_pull_ready(&self) -> bool {
        match self.qs_target_mode {
            QuickSendTargetMode::Ftp => self.qs_draft.build_ftp_config().is_ok(),
            QuickSendTargetMode::Mtp => self
                .qs_draft
                .mtp_selected_idx
                .and_then(|i| self.folder_sync_mtp_devices.get(i))
                .is_some(),
            QuickSendTargetMode::Local => !self.qs_draft.local_path.trim().is_empty(),
            QuickSendTargetMode::Peer | QuickSendTargetMode::Bluetooth => false,
        }
    }

    fn sync_clipboard_targets(&self) {
        let mut addrs: Vec<SocketAddr> = self.peers.iter().map(|p| p.addr).collect();
        if addrs.is_empty() {
            if let Some(manual) = self.target_addr() {
                addrs.push(manual);
            }
        }
        if let Ok(mut guard) = self.clipboard_targets.lock() {
            *guard = addrs;
        }
    }

    fn refresh_clipboard_preview(&mut self) {
        if let Ok(txt) = get_clipboard_text() {
            if !txt.trim().is_empty() {
                let preview = if txt.chars().count() > 280 {
                    let s: String = txt.chars().take(277).collect();
                    format!("{s}...")
                } else {
                    txt
                };
                self.clipboard_preview = LocalClipboardPreview {
                    text_preview: Some(preview),
                    image_handle: None,
                    image_dims: None,
                };
                return;
            }
        }
        if let Ok((w, h, png)) = get_clipboard_image_png() {
            self.clipboard_preview = LocalClipboardPreview {
                text_preview: None,
                image_handle: Some(iced_image::Handle::from_bytes(png)),
                image_dims: Some((w, h)),
            };
            return;
        }
        self.clipboard_preview = LocalClipboardPreview::default();
    }

    fn push_toast(&mut self, message: impl Into<String>, kind: ToastKind) {
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.wrapping_add(1);
        self.toasts.push(ToastItem {
            id,
            message: message.into(),
            kind,
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        let ui_tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(3500)).await;
            let _ = ui_tx.send(UiUpdate::ToastExpire(id)).await;
        });
    }

    fn save_config(&self) {
        let sec = self.security.snapshot();
        let cfg = AppConfig {
            manual_addr: self.manual_addr.clone(),
            auto_clipboard: self.auto_clipboard,
            channel_policy: self.channel_policy,
            relay_endpoint: self.relay_endpoint.clone(),
            shared_folders: self
                .shared_folders
                .iter()
                .map(|f| SharedFolderConfig {
                    id: f.id.clone(),
                    path: f.path.display().to_string(),
                    remote_addr: f.remote_addr.clone(),
                    target: Some(f.target.clone()),
                    auto_sync: f.auto_sync.load(Ordering::Relaxed),
                    direction: f.direction,
                    legacy_policy: f.legacy_policy,
                    conflict_policy: f.conflict_policy,
                })
                .collect(),
            transfer_history: self.transfer_history.iter().take(60).cloned().collect(),
            language: self.language,
            theme: self.theme_pref,
            encrypt_transport: sec.encrypt_transport,
            whitelist_only: sec.whitelist_only,
            pairing_pin: sec.pairing_pin,
            trusted_peers: sec.trusted_peers,
            minimize_to_tray_on_close: self.minimize_to_tray_on_close,
            confirm_incoming_files: self.confirm_incoming_files,
            incoming_policy: self.incoming_policy,
            confirm_outgoing_send: self.confirm_outgoing_send,
            notify_on_receive: self.notify_on_receive,
            autostart: self.autostart,
        };
        let _ = cfg.save_to(&AppConfig::default_path());
    }

    #[allow(clippy::too_many_arguments)]
    fn mount_shared_folder(
        &mut self,
        id: String,
        dir: PathBuf,
        target: SyncEndpoint,
        auto_enabled: bool,
        direction: SyncDirection,
        conflict_policy: ConflictResolutionPolicy,
        legacy_policy: LegacyFilePolicy,
        persist: bool,
    ) {
        let reg = self.folder_registry.clone();
        let dir_reg = dir.clone();
        let id_reg = id.clone();
        self.rt.spawn(async move {
            reg.register(id_reg, dir_reg).await;
        });

        let auto_flag = Arc::new(AtomicBool::new(auto_enabled));
        let dir_flag = Arc::new(std::sync::Mutex::new(direction));
        let conflict_flag = Arc::new(AtomicU8::new(conflict_policy_to_u8(conflict_policy)));
        let legacy_flag = Arc::new(AtomicU8::new(legacy_policy_to_u8(legacy_policy)));
        let sync_lock = Arc::new(tokio::sync::Mutex::new(()));

        let (watch_tx, mut watch_rx) = mpsc::channel(16);
        {
            let _guard = self.rt.enter();
            spawn_folder_watcher(id.clone(), dir.clone(), Duration::from_secs(3), watch_tx);
        }

        let remote_addr_compat = match &target {
            SyncEndpoint::Peer { addr, .. } => addr.clone(),
            _ => String::new(),
        };

        // 1. Local watcher reaction task
        let ui_tx = self.ui_tx.clone();
        let auto_clone = Arc::clone(&auto_flag);
        let dir_flag_clone = Arc::clone(&dir_flag);
        let conflict_clone = Arc::clone(&conflict_flag);
        let legacy_clone = Arc::clone(&legacy_flag);
        let lock_clone = Arc::clone(&sync_lock);
        let target_clone = target.clone();
        let identity_clone = self.identity.clone();
        let fid_clone = id.clone();
        let dir_clone = dir.clone();
        let lang_copy = self.language;

        self.rt.spawn(async move {
            while let Some(ev) = watch_rx.recv().await {
                let fid_ev = ev.folder_id.clone();
                let _ = ui_tx.send(UiUpdate::FolderChanged(ev)).await;
                if auto_clone.load(Ordering::Relaxed) {
                    let Ok(_guard) = lock_clone.try_lock() else {
                        continue;
                    };
                    let d_mode = *dir_flag_clone.lock().unwrap();
                    let c_pol = conflict_policy_from_u8(conflict_clone.load(Ordering::Relaxed));
                    let l_pol = legacy_policy_from_u8(legacy_clone.load(Ordering::Relaxed));
                    let ctrl = TransferControl::new();
                    match sync_shared_folder_endpoint(
                        &dir_clone,
                        &fid_clone,
                        &target_clone,
                        &identity_clone,
                        d_mode,
                        c_pol,
                        l_pol,
                        &ctrl,
                    )
                    .await
                    {
                        Ok(rep) => {
                            let total =
                                rep.items_transferred + rep.archived_legacy + rep.deleted_legacy;
                            if total > 0 {
                                let _ = ui_tx
                                    .send(UiUpdate::FolderStatus(
                                        fid_ev,
                                        format!(
                                            "{} ({})",
                                            tr(lang_copy, "Авто-синхр.", "Auto-synced"),
                                            total
                                        ),
                                    ))
                                    .await;
                            }
                        }
                        Err(e) => {
                            let _ = ui_tx
                                .send(UiUpdate::FolderStatus(
                                    fid_ev,
                                    format!("{}: {e}", tr(lang_copy, "Ожидание", "Pending")),
                                ))
                                .await;
                        }
                    }
                }
            }
        });

        // 2. Periodic remote/second-side poll for Local / FTP / MTP / Peer-with-path endpoints
        if !matches!(
            &target,
            SyncEndpoint::Peer {
                remote_folder: None,
                ..
            }
        ) {
            let ui_tx_p = self.ui_tx.clone();
            let auto_p = Arc::clone(&auto_flag);
            let dir_p = Arc::clone(&dir_flag);
            let conflict_p = Arc::clone(&conflict_flag);
            let legacy_p = Arc::clone(&legacy_flag);
            let lock_p = Arc::clone(&sync_lock);
            let target_p = target.clone();
            let id_p = self.identity.clone();
            let fid_p = id.clone();
            let path_p = dir.clone();
            let poll_secs = match &target {
                SyncEndpoint::Local { .. } => 6,
                SyncEndpoint::Mtp { .. } => 15,
                SyncEndpoint::Ftp { .. } | SyncEndpoint::Peer { .. } => 20,
            };
            self.rt.spawn(async move {
                let mut had_error = false;
                loop {
                    tokio::time::sleep(Duration::from_secs(poll_secs)).await;
                    if !auto_p.load(Ordering::Relaxed) {
                        continue;
                    }
                    let Ok(_guard) = lock_p.try_lock() else {
                        continue;
                    };
                    let d_mode = *dir_p.lock().unwrap();
                    let c_pol = conflict_policy_from_u8(conflict_p.load(Ordering::Relaxed));
                    let l_pol = legacy_policy_from_u8(legacy_p.load(Ordering::Relaxed));
                    let ctrl = TransferControl::new();
                    match sync_shared_folder_endpoint(
                        &path_p, &fid_p, &target_p, &id_p, d_mode, c_pol, l_pol, &ctrl,
                    )
                    .await
                    {
                        Ok(rep) => {
                            had_error = false;
                            let total =
                                rep.items_transferred + rep.archived_legacy + rep.deleted_legacy;
                            if total > 0 {
                                let _ = ui_tx_p
                                    .send(UiUpdate::FolderStatus(
                                        fid_p.clone(),
                                        format!(
                                            "{} ({})",
                                            tr(lang_copy, "Авто-синхр.", "Auto-synced"),
                                            total
                                        ),
                                    ))
                                    .await;
                            }
                        }
                        Err(e) => {
                            if !had_error {
                                had_error = true;
                                let _ = ui_tx_p
                                    .send(UiUpdate::FolderStatus(
                                        fid_p.clone(),
                                        format!(
                                            "{}: {e}",
                                            tr(lang_copy, "Ожидание цели", "Waiting target")
                                        ),
                                    ))
                                    .await;
                            }
                        }
                    }
                }
            });
        }

        self.shared_folders.push(SharedFolderItem {
            id: id.clone(),
            path: dir.clone(),
            status: folder_status_label(auto_enabled, direction, self.language),
            remote_addr: remote_addr_compat,
            target,
            auto_sync: auto_flag,
            direction,
            legacy_policy,
            legacy_flag,
            last_preview: None,
            legacy_preview_count: 0,
            conflict_policy,
            conflict_flag,
            sync_lock,
        });
        if persist {
            self.save_config();
            self.push_log(format!("Добавлена общая папка '{id}': {}", dir.display()));
        }
    }

    fn push_log(&mut self, msg: impl Into<String>) {
        let line = format!("[{}] {}", Local::now().format("%H:%M:%S"), msg.into());
        self.logs.insert(0, line);
        if self.logs.len() > 200 {
            self.logs.truncate(200);
        }
    }

    fn handle_core_event(&mut self, ev: CoreEvent) {
        match ev {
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
                // If user recently clicked "Accept all / Reject all" for this sender in this batch, honor it cleanly.
                let now = Instant::now();
                self.batch_peer_decisions.retain(|_, (_, exp)| *exp > now);
                if let Some(&(allowed, _)) = self.batch_peer_decisions.get(&from_peer) {
                    if let Ok(mut guard) = responder.lock()
                        && let Some(tx) = guard.take()
                    {
                        let _ = tx.send(allowed);
                    }
                    return;
                }

                self.pending_incoming.push(PendingIncomingOffer {
                    transfer_id,
                    from_peer: from_peer.clone(),
                    peer_trusted,
                    medium: medium.clone(),
                    file_name: file_name.clone(),
                    rel_path,
                    file_size,
                    responder,
                });
                if self.main_window.is_none() {
                    send_os_notification(
                        "LierSync",
                        &format!(
                            "{} ({medium}): {file_name} <- {from_peer}",
                            tr(
                                self.language,
                                "Требуется подтверждение приёма",
                                "Confirm incoming file"
                            )
                        ),
                    );
                }
            }
            CoreEvent::IncomingFile {
                from_peer,
                file_name,
                saved_path,
                bytes,
                ..
            } => {
                self.transfer_history.insert(
                    0,
                    TransferRecord {
                        file_name: file_name.clone(),
                        peer: from_peer.clone(),
                        path: saved_path.display().to_string(),
                        content_uri: None,
                        bytes,
                        time: Local::now().format("%H:%M:%S").to_string(),
                        direction: TransferDirection::Received,
                    },
                );
                if self.transfer_history.len() > 60 {
                    self.transfer_history.truncate(60);
                }
                self.save_config();
                let msg = format!(
                    "{} '{file_name}' ({}) <- {from_peer}",
                    tr(self.language, "Получен файл", "Received file"),
                    format_bytes(bytes, self.language)
                );
                self.push_log(format!("{msg} -> {}", saved_path.display()));
                self.push_toast(msg.clone(), ToastKind::Success);
                if self.notify_on_receive && self.main_window.is_none() {
                    send_os_notification("LierSync", &msg);
                }
            }
            CoreEvent::ClipboardReceived {
                from_peer, preview, ..
            } => {
                self.push_log(format!(
                    "{} {from_peer}: {preview}",
                    tr(self.language, "Буфер от", "Clipboard from")
                ));
                self.refresh_clipboard_preview();
            }
            CoreEvent::ClipboardImageReceived {
                from_peer,
                width,
                height,
                ..
            } => {
                self.push_log(format!(
                    "{} {from_peer}: [{} {width}x{height}]",
                    tr(
                        self.language,
                        "Картинка в буфере от",
                        "Clipboard image from"
                    ),
                    tr(self.language, "Изображение", "Image")
                ));
                self.refresh_clipboard_preview();
            }
            CoreEvent::SyncActivity { folder_id, message } => {
                self.push_log(format!("[{folder_id}] {message}"));
                self.remote_activity_banner = Some(format!("[{folder_id}] {message}"));
            }
            CoreEvent::TransferActivity {
                peer,
                direction,
                rel_path,
                bytes,
                total_bytes,
                completed,
            } => {
                let l = self.language;
                let arrow = match direction.as_str() {
                    "in" => tr(l, "Приём <-", "Receiving <-"),
                    "out" => tr(l, "Отдача ->", "Sending ->"),
                    "del" => tr(l, "Удалено", "Deleted"),
                    "move" => tr(l, "Перемещено", "Moved"),
                    _ => direction.as_str(),
                };
                if completed {
                    let msg = if total_bytes > 0 {
                        format!(
                            "P2P ({peer}): {arrow} {rel_path} ({})",
                            format_bytes(total_bytes, l)
                        )
                    } else {
                        format!("P2P ({peer}): {arrow} {rel_path}")
                    };
                    self.remote_activity_banner = Some(msg.clone());
                    self.push_log(msg);
                } else {
                    let size_txt = if total_bytes > 0 {
                        format!(
                            "{}/{}",
                            format_bytes(bytes, l),
                            format_bytes(total_bytes, l)
                        )
                    } else {
                        format_bytes(bytes, l)
                    };
                    self.remote_activity_banner =
                        Some(format!("P2P ({peer}): {arrow} {rel_path} ({size_txt})"));
                }
            }
            CoreEvent::PeerPaired(peer) => {
                self.save_config();
                let msg = format!(
                    "{}: {} ({})",
                    tr(self.language, "Сопряжено устройство", "Device paired"),
                    peer.device_name,
                    peer.fingerprint
                );
                self.push_log(msg.clone());
                self.push_toast(msg, ToastKind::Success);
            }
            CoreEvent::Error(e) => {
                let msg = format!("{}: {e}", tr(self.language, "Ошибка", "Error"));
                self.push_log(msg.clone());
                self.push_toast(msg, ToastKind::Error);
            }
        }
    }

    fn handle_ui_update(&mut self, upd: UiUpdate) -> Task<Message> {
        match upd {
            UiUpdate::Peers(list) => {
                self.peers = list;
                self.sync_clipboard_targets();
            }
            UiUpdate::QuickSendProgress(prog) => {
                let l = self.language;
                self.send_progress = if prog.total_bytes > 0 {
                    prog.total_sent_bytes as f32 / prog.total_bytes as f32
                } else {
                    1.0
                };
                self.file_progress = if prog.file_total_bytes > 0 {
                    prog.file_sent_bytes as f32 / prog.file_total_bytes as f32
                } else {
                    1.0
                };
                if let Some(started) = self.transfer_started_at {
                    let secs = started.elapsed().as_secs_f64();
                    if secs > 0.15 && prog.total_sent_bytes > 0 {
                        let bps = prog.total_sent_bytes as f64 / secs;
                        self.transfer_speed_bps = bps;
                        let remaining = prog.total_bytes.saturating_sub(prog.total_sent_bytes);
                        self.transfer_eta_secs = if bps > 1.0 {
                            Some((remaining as f64 / bps).ceil() as u64)
                        } else {
                            None
                        };
                    }
                }
                self.send_status = format!(
                    "[{}/{}] {} ({}/{})",
                    prog.file_index,
                    prog.total_files,
                    prog.rel_path,
                    format_bytes(prog.total_sent_bytes, l),
                    format_bytes(prog.total_bytes, l),
                );
            }
            UiUpdate::QuickSendFinished {
                message,
                ok,
                cancelled,
            } => {
                self.transfer_active = false;
                self.active_transfer_control = None;
                self.transfer_started_at = None;
                self.transfer_speed_bps = 0.0;
                self.transfer_eta_secs = None;
                self.send_progress = if ok { 1.0 } else { 0.0 };
                self.file_progress = if ok { 1.0 } else { 0.0 };
                self.send_status = message.clone();
                self.push_log(message.clone());
                let kind = if ok {
                    ToastKind::Success
                } else if cancelled {
                    ToastKind::Warning
                } else {
                    ToastKind::Error
                };
                self.push_toast(message, kind);
            }
            UiUpdate::SentFilesRecorded(records) => {
                for rec in records.into_iter().rev() {
                    self.transfer_history.insert(0, rec);
                }
                if self.transfer_history.len() > 60 {
                    self.transfer_history.truncate(60);
                }
                self.save_config();
            }
            UiUpdate::Log(msg) => self.push_log(msg),
            UiUpdate::FolderStatus(id, status) => {
                if let Some(f) = self.shared_folders.iter_mut().find(|f| f.id == id) {
                    f.status = status;
                }
            }
            UiUpdate::FolderChanged(ev) => {
                let summary = ev.format_alert(self.language);
                if let Some(f) = self
                    .shared_folders
                    .iter_mut()
                    .find(|f| f.id == ev.folder_id)
                {
                    f.status = format!("{}: {summary}", tr(self.language, "Изменено", "Changed"));
                }
                self.push_log(format!(
                    "[{}] {}: {summary}",
                    ev.folder_id,
                    tr(
                        self.language,
                        "Обнаружены изменения",
                        "Folder changes detected"
                    )
                ));
            }
            UiUpdate::FolderPreview(id, preview, legacy_count) => {
                if let Some(f) = self.shared_folders.iter_mut().find(|f| f.id == id) {
                    f.last_preview = Some(preview);
                    f.legacy_preview_count = legacy_count;
                }
            }
            UiUpdate::PingResult {
                addr,
                latency_ms,
                message,
            } => {
                if let Some(ms) = latency_ms {
                    self.peer_latencies.insert(addr, ms);
                }
                self.ping_status = message.clone();
                self.push_log(message.clone());
                self.push_toast(
                    message,
                    if latency_ms.is_some() {
                        ToastKind::Success
                    } else {
                        ToastKind::Error
                    },
                );
            }
            UiUpdate::PairFinished { message, ok } => {
                self.pair_status = message.clone();
                self.push_log(message.clone());
                self.push_toast(
                    message,
                    if ok {
                        ToastKind::Success
                    } else {
                        ToastKind::Error
                    },
                );
                self.save_config();
            }
            UiUpdate::EcosystemApps(list) => {
                self.ecosystem_apps = list;
            }
            UiUpdate::ExternalFilesQueued { paths, focus } => {
                let mut added = 0usize;
                for p in paths {
                    if !self.send_queue.contains(&p) {
                        self.send_queue.push(p);
                        added += 1;
                    }
                }
                if added > 0 {
                    self.tab = ActiveTab::QuickSend;
                    let msg = format!(
                        "{}: {added}",
                        tr(
                            self.language,
                            "Добавлено через меню «Отправить»",
                            "Added via Explorer SendTo"
                        )
                    );
                    self.push_log(msg.clone());
                    self.push_toast(msg, ToastKind::Success);
                }
                if focus {
                    return Task::done(Message::ShowOrFocusWindow);
                }
            }
            UiUpdate::ToastExpire(id) => {
                self.toasts.retain(|t| t.id != id);
            }
            UiUpdate::TrayOpenWindow => return Task::done(Message::ShowOrFocusWindow),
            UiUpdate::TrayPushClipboard => return Task::done(Message::SendClipboardNow),
            UiUpdate::TrayPullClipboard => return Task::done(Message::PullClipboardNow),
            UiUpdate::TrayOpenDownloads => return Task::done(Message::OpenDownloadsFolder),
            UiUpdate::TrayExit => return Task::done(Message::ExitApp),
            UiUpdate::FolderSyncCompared(res) => {
                self.folder_sync_comparing = false;
                self.folder_sync_control = None;
                let l = self.language;
                match res {
                    Ok(mut cmp) => {
                        apply_preset(&mut cmp, self.folder_sync_preset);
                        let counts = cmp.counts();
                        let msg = format!(
                            "{}: {} {} ({} {})",
                            tr(l, "Сравнение завершено", "Compare complete"),
                            cmp.items.len(),
                            tr(l, "файлов", "files"),
                            counts.actionable,
                            tr(l, "к синхронизации", "to sync"),
                        );
                        self.folder_sync_status = msg.clone();
                        self.folder_sync_result = Some(cmp);
                        self.folder_sync_selected.clear();
                        self.folder_sync_last_clicked = None;
                        self.folder_sync_saved_actions.clear();
                        self.folder_sync_visible_limit = 250;
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Success);
                    }
                    Err(e) => {
                        let msg = format!("{}: {e}", tr(l, "Ошибка сравнения", "Compare failed"));
                        self.folder_sync_status = msg.clone();
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Error);
                    }
                }
            }
            UiUpdate::FolderSyncProgress(prog) => {
                self.folder_sync_progress = Some(prog);
            }
            UiUpdate::FolderSyncFinished(res) => {
                self.folder_sync_running = false;
                self.folder_sync_paused = false;
                self.folder_sync_progress = None;
                self.folder_sync_started_at = None;
                self.folder_sync_control = None;
                self.folder_sync_saved_checkpoint =
                    SyncCheckpoint::load(&Self::folder_sync_checkpoint_path())
                        .filter(|c| c.remaining_count() > 0);
                let l = self.language;
                match res {
                    Ok(rep) => {
                        let msg = format!(
                            "{}: -> {} | <- {} | => {} | {} {} | {} {}",
                            tr(l, "Синхронизация завершена", "Folder sync finished"),
                            rep.copied_left_to_right,
                            rep.copied_right_to_left,
                            rep.moved_right,
                            tr(l, "удал.", "del"),
                            rep.deleted_left + rep.deleted_right,
                            tr(l, "конфл. оба:", "kept both:"),
                            rep.conflicts_kept_both,
                        );
                        self.folder_sync_status = msg.clone();
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Success);
                        // Automatically refresh comparison so the user sees updated identical items
                        return Task::done(Message::FolderSyncCompare);
                    }
                    Err(e) => {
                        let msg = format!(
                            "{}: {e}",
                            tr(l, "Синхронизация остановлена", "Folder sync stopped")
                        );
                        self.folder_sync_status = msg.clone();
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Warning);
                    }
                }
            }
            UiUpdate::MtpDevices(res) => {
                let l = self.language;
                match res {
                    Ok(devs) => {
                        let count = devs.len();
                        self.folder_sync_mtp_devices = devs;
                        if count == 0 {
                            self.folder_sync_mtp_selected_idx = None;
                        } else if self.folder_sync_mtp_selected_idx.is_none_or(|i| i >= count) {
                            self.folder_sync_mtp_selected_idx = Some(0);
                        }
                        self.push_log(format!(
                            "{}: {count}",
                            tr(l, "Найдено USB MTP устройств", "Found USB MTP devices")
                        ));
                    }
                    Err(e) => {
                        self.push_toast(
                            format!("{}: {e}", tr(l, "Ошибка MTP", "MTP error")),
                            ToastKind::Error,
                        );
                    }
                }
            }
            UiUpdate::FtpServerStarted(res) => {
                let l = self.language;
                match res {
                    Ok((handle, url)) => {
                        let msg = format!(
                            "{}: {url}",
                            tr(l, "FTP-сервер запущен", "FTP server started")
                        );
                        self.ftp_server_handle = Some(handle);
                        self.ftp_server_url = url;
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Success);
                    }
                    Err(e) => {
                        let msg =
                            format!("{}: {e}", tr(l, "Ошибка запуска FTP", "FTP server error"));
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Error);
                    }
                }
            }
            UiUpdate::FtpServerActivity(ev) => {
                let l = self.language;
                match ev {
                    FtpServerEvent::ClientConnected { peer } => {
                        let msg = format!(
                            "FTP: {} {peer}",
                            tr(l, "подключился клиент", "client connected")
                        );
                        self.remote_activity_banner = Some(msg.clone());
                        self.push_log(msg);
                    }
                    FtpServerEvent::TransferProgress {
                        peer,
                        op,
                        rel_path,
                        bytes,
                        total_bytes,
                    } => {
                        let arrow = if op == "in" {
                            tr(l, "Загрузка <-", "Upload <-")
                        } else {
                            tr(l, "Скачивание ->", "Download ->")
                        };
                        let sz = if total_bytes > 0 {
                            format!(
                                "{}/{}",
                                format_bytes(bytes, l),
                                format_bytes(total_bytes, l)
                            )
                        } else {
                            format_bytes(bytes, l)
                        };
                        self.remote_activity_banner =
                            Some(format!("FTP ({peer}): {arrow} {rel_path} ({sz})"));
                    }
                    FtpServerEvent::TransferCompleted {
                        peer,
                        op,
                        rel_path,
                        bytes,
                    } => {
                        let arrow = match op.as_str() {
                            "in" => tr(l, "Принят <-", "Received <-"),
                            "out" => tr(l, "Отдан ->", "Sent ->"),
                            "del" => tr(l, "Удалён", "Deleted"),
                            "move" => tr(l, "Перемещён", "Moved"),
                            _ => op.as_str(),
                        };
                        let msg = if bytes > 0 {
                            format!(
                                "FTP ({peer}): {arrow} {rel_path} ({})",
                                format_bytes(bytes, l)
                            )
                        } else {
                            format!("FTP ({peer}): {arrow} {rel_path}")
                        };
                        self.remote_activity_banner = Some(msg.clone());
                        self.push_log(msg);
                    }
                    FtpServerEvent::ClientDisconnected { peer } => {
                        let msg = format!(
                            "FTP: {} {peer}",
                            tr(l, "клиент отключился", "client disconnected")
                        );
                        self.remote_activity_banner = Some(msg.clone());
                        self.push_log(msg);
                    }
                }
            }
        }
        Task::none()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::CoreEventReceived(ev) => {
                self.handle_core_event(ev);
                Task::none()
            }
            Message::UiUpdateReceived(upd) => self.handle_ui_update(upd),
            Message::SystemThemeChanged(mode) => {
                self.system_is_dark = !matches!(mode, iced::theme::Mode::Light);
                Task::none()
            }
            Message::KeyPressed(key, modifiers) => {
                self.current_modifiers = modifiers;
                if matches!(key, Key::Named(key::Named::Escape)) {
                    self.drag_hovering = false;
                    self.outgoing_confirm_modal = false;
                    self.folder_sync_conflicts_modal = false;
                    self.folder_sync_confirm_delete_modal = false;
                    self.toasts.clear();
                    return Task::none();
                }
                if modifiers.command() {
                    match key {
                        Key::Character(ref c) => match c.as_str() {
                            "1" => return Task::done(Message::SelectTab(ActiveTab::QuickSend)),
                            "2" => return Task::done(Message::SelectTab(ActiveTab::FolderSync)),
                            "3" => return Task::done(Message::SelectTab(ActiveTab::SyncFolders)),
                            "4" => return Task::done(Message::SelectTab(ActiveTab::Clipboard)),
                            "5" => return Task::done(Message::SelectTab(ActiveTab::Channels)),
                            "6" => return Task::done(Message::SelectTab(ActiveTab::Settings)),
                            "7" => return Task::done(Message::SelectTab(ActiveTab::About)),
                            "v" | "V" => {
                                if let Ok(txt) = get_clipboard_text() {
                                    let trimmed = txt.trim().trim_matches('"');
                                    let p = PathBuf::from(trimmed);
                                    if p.exists() && !self.send_queue.contains(&p) {
                                        self.send_queue.push(p);
                                        self.push_toast(
                                            tr(
                                                self.language,
                                                "Путь из буфера добавлен в очередь",
                                                "Clipboard path added to queue",
                                            ),
                                            ToastKind::Info,
                                        );
                                    }
                                }
                            }
                            _ => {}
                        },
                        Key::Named(key::Named::Enter) => {
                            if !self.send_queue.is_empty()
                                && self.quick_send_ready()
                                && !self.transfer_active
                            {
                                return Task::done(Message::SendBatch);
                            }
                        }
                        _ => {}
                    }
                }
                Task::none()
            }
            Message::ModifiersChanged(modifiers) => {
                self.current_modifiers = modifiers;
                Task::none()
            }
            Message::WindowCloseRequested(id) => {
                if self.minimize_to_tray_on_close && self.tray.is_some() {
                    if self.main_window == Some(id) {
                        self.main_window = None;
                    }
                    window::close(id)
                } else {
                    iced::exit()
                }
            }
            Message::HideToTray => {
                if let Some(id) = self.main_window.take() {
                    window::close(id)
                } else {
                    Task::none()
                }
            }
            Message::ShowOrFocusWindow => {
                if let Some(id) = self.main_window {
                    window::gain_focus(id)
                } else {
                    let (id, open_task) = window::open(main_window_settings());
                    self.main_window = Some(id);
                    open_task.discard()
                }
            }
            Message::ExitApp => iced::exit(),
            Message::SelectTab(tab) => {
                self.tab = tab;
                if matches!(tab, ActiveTab::About) {
                    let ui_tx = self.ui_tx.clone();
                    let bridge_port = self.bridge_port;
                    self.rt.spawn(async move {
                        let apps = probe_ecosystem_apps(bridge_port).await;
                        let _ = ui_tx.send(UiUpdate::EcosystemApps(apps)).await;
                    });
                } else if matches!(tab, ActiveTab::Clipboard) {
                    self.refresh_clipboard_preview();
                }
                Task::none()
            }
            Message::ManualAddrChanged(val) => {
                self.manual_addr = val.clone();
                self.qs_draft.peer_addr = val;
                self.selected_peer_idx = None;
                self.qs_draft.peer_idx = None;
                self.sync_clipboard_targets();
                self.save_config();
                Task::none()
            }
            Message::CopyMyAddress => {
                let _ = self
                    .clipboard_guard
                    .should_emit_local(&self.local_addr_label);
                match set_clipboard_text(&self.local_addr_label) {
                    Ok(()) => {
                        let msg = format!(
                            "{}: {}",
                            tr(self.language, "Адрес скопирован", "Address copied"),
                            self.local_addr_label
                        );
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Success);
                    }
                    Err(e) => {
                        let msg = format!(
                            "{}: {e}",
                            tr(self.language, "Не удалось скопировать", "Copy failed")
                        );
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Error);
                    }
                }
                Task::none()
            }
            Message::PingTarget => {
                let l = self.language;
                if let Some(addr) = self.target_addr() {
                    self.ping_status = format!("{} {addr}...", tr(l, "Проверка", "Checking"));
                    let id = self.identity.clone();
                    let ui_tx = self.ui_tx.clone();
                    self.rt.spawn(async move {
                        let upd = match ping_peer(addr, &id).await {
                            Ok((name, os, ms)) => UiUpdate::PingResult {
                                addr,
                                latency_ms: Some(ms),
                                message: format!(
                                    "{}: {name} ({os}) · {ms} {}",
                                    tr(l, "Связь OK", "Link OK"),
                                    tr(l, "мс", "ms")
                                ),
                            },
                            Err(e) => UiUpdate::PingResult {
                                addr,
                                latency_ms: None,
                                message: format!(
                                    "{} {addr}: {e}",
                                    tr(l, "Нет связи с", "Unreachable")
                                ),
                            },
                        };
                        let _ = ui_tx.send(upd).await;
                    });
                } else {
                    self.ping_status =
                        tr(l, "Введите корректный ip:port", "Enter valid ip:port").into();
                }
                Task::none()
            }
            Message::OpenDownloadsFolder => {
                let _ = std::fs::create_dir_all(&self.receive_dir);
                open_in_os(&self.receive_dir);
                Task::none()
            }
            Message::OpenPath(path) => {
                open_in_os(&path);
                Task::none()
            }
            Message::RevealPath(path) => {
                reveal_in_os(&path);
                Task::none()
            }
            Message::PickFiles => Task::perform(
                async { rfd::FileDialog::new().pick_files().unwrap_or_default() },
                Message::FilesPicked,
            ),
            Message::PickFolderForSend => Task::perform(
                async { rfd::FileDialog::new().pick_folder().into_iter().collect() },
                Message::FilesPicked,
            ),
            Message::FilesPicked(paths) => {
                let mut added = 0;
                for p in paths {
                    if !self.send_queue.contains(&p) {
                        self.send_queue.push(p);
                        added += 1;
                    }
                }
                if added > 0 {
                    let msg = format!(
                        "{}: {added}",
                        tr(
                            self.language,
                            "В очередь добавлено объектов",
                            "Queued items"
                        )
                    );
                    self.push_log(msg.clone());
                    self.push_toast(msg, ToastKind::Info);
                }
                Task::none()
            }
            Message::FilesHovered => {
                self.drag_hovering = true;
                Task::none()
            }
            Message::FilesHoveredLeft => {
                self.drag_hovering = false;
                Task::none()
            }
            Message::FileDropped(path) => {
                self.drag_hovering = false;
                if !self.send_queue.contains(&path) {
                    self.send_queue.push(path);
                    self.push_log(tr(
                        self.language,
                        "Добавлен объект перетаскиванием",
                        "Added dropped item",
                    ));
                }
                Task::none()
            }
            Message::RemoveQueuedItem(idx) => {
                if idx < self.send_queue.len() {
                    self.send_queue.remove(idx);
                }
                Task::none()
            }
            Message::ClearQueue => {
                self.send_queue.clear();
                Task::none()
            }
            Message::ClearTransferHistory => {
                self.transfer_history.clear();
                self.save_config();
                Task::none()
            }
            Message::HistorySearchChanged(q) => {
                self.history_search = q;
                Task::none()
            }
            Message::HistoryFilterChanged(f) => {
                self.history_filter = f;
                Task::none()
            }
            Message::RetryTransfer(path) => {
                if path.exists() && !self.send_queue.contains(&path) {
                    self.send_queue.push(path);
                    self.push_toast(
                        tr(
                            self.language,
                            "Файл добавлен в очередь отправки",
                            "File added to send queue",
                        ),
                        ToastKind::Info,
                    );
                }
                Task::none()
            }
            Message::SendBatch => {
                if self.transfer_active || self.send_queue.is_empty() || !self.quick_send_ready() {
                    return Task::none();
                }
                if self.confirm_outgoing_send {
                    self.outgoing_confirm_modal = true;
                    return Task::none();
                }
                self.start_quick_send_batch();
                Task::none()
            }
            Message::ConfirmOutgoingSend(confirmed) => {
                self.outgoing_confirm_modal = false;
                if confirmed && !self.transfer_active && !self.send_queue.is_empty() {
                    self.start_quick_send_batch();
                }
                Task::none()
            }
            Message::QuickSendModeChanged(mode) => {
                self.qs_target_mode = mode;
                if mode == QuickSendTargetMode::Mtp {
                    return Task::done(Message::FolderSyncMtpRefresh);
                }
                if mode == QuickSendTargetMode::Bluetooth {
                    return Task::done(Message::RefreshBtDevices);
                }
                Task::none()
            }
            Message::QuickSendPull => {
                if self.transfer_active || !self.quick_send_pull_ready() {
                    return Task::none();
                }
                self.start_quick_pull();
                Task::none()
            }
            Message::DraftPeerSelected(ctx, idx) => {
                match ctx {
                    TargetContext::QuickSend => {
                        self.selected_peer_idx = Some(idx);
                        self.qs_draft.peer_idx = Some(idx);
                        if let Some(peer) = self.peers.get(idx) {
                            self.manual_addr = peer.addr.to_string();
                            self.qs_draft.peer_addr = peer.addr.to_string();
                            self.save_config();
                        }
                        self.sync_clipboard_targets();
                    }
                    TargetContext::NewSyncFolder => {
                        self.new_folder_draft.peer_idx = Some(idx);
                        if let Some(peer) = self.peers.get(idx) {
                            self.new_folder_draft.peer_addr = peer.addr.to_string();
                            self.new_folder_remote = peer.addr.to_string();
                        }
                    }
                }
                Task::none()
            }
            Message::DraftPeerAddrChanged(ctx, val) => {
                match ctx {
                    TargetContext::QuickSend => {
                        self.manual_addr = val.clone();
                        self.qs_draft.peer_addr = val;
                        self.selected_peer_idx = None;
                        self.qs_draft.peer_idx = None;
                        self.sync_clipboard_targets();
                        self.save_config();
                    }
                    TargetContext::NewSyncFolder => {
                        self.new_folder_draft.peer_addr = val.clone();
                        self.new_folder_remote = val;
                        self.new_folder_draft.peer_idx = None;
                    }
                }
                Task::none()
            }
            Message::DraftPeerRemoteChanged(ctx, val) => {
                self.draft_mut(ctx).peer_remote_folder = val;
                Task::none()
            }
            Message::DraftLocalChanged(ctx, val) => {
                self.draft_mut(ctx).local_path = val;
                Task::none()
            }
            Message::DraftPickLocal(ctx) => {
                Task::perform(async { rfd::FileDialog::new().pick_folder() }, move |dir| {
                    Message::DraftLocalPicked(ctx, dir)
                })
            }
            Message::DraftLocalPicked(ctx, Some(dir)) => {
                self.draft_mut(ctx).local_path = dir.display().to_string();
                Task::none()
            }
            Message::DraftLocalPicked(_, None) => Task::none(),
            Message::DraftFtpHostChanged(ctx, s) => {
                self.draft_mut(ctx).ftp_host = s;
                Task::none()
            }
            Message::DraftFtpPortChanged(ctx, s) => {
                self.draft_mut(ctx).ftp_port = s;
                Task::none()
            }
            Message::DraftFtpUserChanged(ctx, s) => {
                self.draft_mut(ctx).ftp_user = s;
                Task::none()
            }
            Message::DraftFtpPassChanged(ctx, s) => {
                self.draft_mut(ctx).ftp_pass = s;
                Task::none()
            }
            Message::DraftFtpPathChanged(ctx, s) => {
                self.draft_mut(ctx).ftp_path = s;
                Task::none()
            }
            Message::DraftMtpSelect(ctx, idx) => {
                self.draft_mut(ctx).mtp_selected_idx = Some(idx);
                Task::none()
            }
            Message::DraftMtpPathChanged(ctx, s) => {
                self.draft_mut(ctx).mtp_path = s;
                Task::none()
            }
            Message::TogglePauseTransfer => {
                if let Some(ctrl) = &self.active_transfer_control {
                    if ctrl.is_paused() {
                        ctrl.resume();
                        self.send_status =
                            tr(self.language, "Возобновлено...", "Resuming...").into();
                    } else {
                        ctrl.pause();
                        self.send_status = tr(self.language, "На паузе", "Paused").into();
                    }
                }
                Task::none()
            }
            Message::CancelTransfer => {
                if let Some(ctrl) = &self.active_transfer_control {
                    ctrl.cancel();
                }
                Task::none()
            }
            Message::RespondIncomingTransfer(tid, accepted) => {
                if let Some(pos) = self
                    .pending_incoming
                    .iter()
                    .position(|o| o.transfer_id == tid)
                {
                    let offer = self.pending_incoming.remove(pos);
                    if let Ok(mut guard) = offer.responder.lock() {
                        if let Some(tx) = guard.take() {
                            let _ = tx.send(accepted);
                        }
                    }
                    self.push_log(format!(
                        "{}: {} ({})",
                        if accepted {
                            tr(
                                self.language,
                                "Принят входящий файл",
                                "Accepted incoming file",
                            )
                        } else {
                            tr(
                                self.language,
                                "Отклонён входящий файл",
                                "Rejected incoming file",
                            )
                        },
                        offer.file_name,
                        offer.from_peer
                    ));
                }
                Task::none()
            }
            Message::RespondIncomingTransferAll(peer, accepted) => {
                self.batch_peer_decisions.insert(
                    peer.clone(),
                    (accepted, Instant::now() + Duration::from_secs(15)),
                );
                let mut kept = Vec::new();
                let mut resolved = 0usize;
                for offer in self.pending_incoming.drain(..) {
                    if offer.from_peer == peer {
                        if let Ok(mut guard) = offer.responder.lock()
                            && let Some(tx) = guard.take()
                        {
                            let _ = tx.send(accepted);
                        }
                        resolved += 1;
                    } else {
                        kept.push(offer);
                    }
                }
                self.pending_incoming = kept;
                self.push_log(format!(
                    "{} ({resolved}): {peer}",
                    if accepted {
                        tr(
                            self.language,
                            "Приняты все файлы от",
                            "Accepted all files from",
                        )
                    } else {
                        tr(
                            self.language,
                            "Отклонены все файлы от",
                            "Rejected all files from",
                        )
                    }
                ));
                Task::none()
            }
            Message::NewFolderIdChanged(s) => {
                self.new_folder_id = s;
                Task::none()
            }
            Message::NewFolderDirectionSelected(dir_mode) => {
                self.new_folder_direction = dir_mode;
                Task::none()
            }
            Message::NewFolderModeChanged(mode) => {
                self.new_folder_target_mode = mode;
                if mode == SyncFolderTargetMode::Mtp {
                    return Task::done(Message::FolderSyncMtpRefresh);
                }
                Task::none()
            }
            Message::NewFolderLegacyPolicySelected(pol) => {
                self.new_folder_legacy_policy = pol;
                Task::none()
            }
            Message::NewFolderConflictPolicySelected(pol) => {
                self.new_folder_conflict_policy = pol;
                Task::none()
            }
            Message::PickSyncFolder => {
                let l = self.language;
                if self.new_folder_id.trim().is_empty() {
                    self.push_toast(
                        tr(l, "Укажите ID папки", "Enter folder ID").to_string(),
                        ToastKind::Warning,
                    );
                    return Task::none();
                }
                if let Err(code) = self.new_folder_draft.to_sync_endpoint(
                    self.new_folder_target_mode,
                    &self.peers,
                    &self.folder_sync_mtp_devices,
                ) {
                    let msg = match code {
                        "invalid_peer" => tr(
                            l,
                            "Выберите пир или введите корректный IP:порт",
                            "Select a peer or enter valid IP:port",
                        ),
                        "empty_local" => tr(
                            l,
                            "Выберите целевую локальную папку",
                            "Select target local folder",
                        ),
                        "invalid_ftp" => tr(
                            l,
                            "Укажите корректные параметры FTP",
                            "Enter valid FTP settings",
                        ),
                        "no_mtp" => tr(l, "Выберите USB MTP устройство", "Select a USB MTP device"),
                        _ => tr(
                            l,
                            "Проверьте параметры подключения",
                            "Check connection parameters",
                        ),
                    };
                    self.push_toast(msg.to_string(), ToastKind::Warning);
                    return Task::none();
                }
                Task::perform(
                    async { rfd::FileDialog::new().pick_folder() },
                    Message::SyncFolderPicked,
                )
            }
            Message::SyncFolderPicked(Some(dir)) => {
                let id = self.new_folder_id.trim().to_string();
                if !id.is_empty() {
                    if let Ok(target) = self.new_folder_draft.to_sync_endpoint(
                        self.new_folder_target_mode,
                        &self.peers,
                        &self.folder_sync_mtp_devices,
                    ) {
                        let dir_mode = self.new_folder_direction;
                        let conf_pol = self.new_folder_conflict_policy;
                        let leg_pol = self.new_folder_legacy_policy;
                        self.mount_shared_folder(
                            id, dir, target, true, dir_mode, conf_pol, leg_pol, true,
                        );
                    }
                }
                Task::none()
            }
            Message::SyncFolderPicked(None) => Task::none(),
            Message::ToggleFolderAuto(idx, enabled) => {
                let lang = self.language;
                if let Some(folder) = self.shared_folders.get_mut(idx) {
                    folder.auto_sync.store(enabled, Ordering::Relaxed);
                    folder.status = folder_status_label(enabled, folder.direction, lang);
                }
                self.save_config();
                Task::none()
            }
            Message::ChangeFolderDirection(idx, dir_mode) => {
                let lang = self.language;
                if let Some(folder) = self.shared_folders.get_mut(idx) {
                    folder.direction = dir_mode;
                    let auto_on = folder.auto_sync.load(Ordering::Relaxed);
                    folder.status = folder_status_label(auto_on, dir_mode, lang);
                }
                self.save_config();
                Task::none()
            }
            Message::ChangeFolderConflictPolicy(idx, policy) => {
                if let Some(folder) = self.shared_folders.get_mut(idx) {
                    folder.conflict_policy = policy;
                    folder
                        .conflict_flag
                        .store(conflict_policy_to_u8(policy), Ordering::Relaxed);
                }
                self.save_config();
                Task::none()
            }
            Message::ChangeFolderLegacyPolicy(idx, policy) => {
                if let Some(folder) = self.shared_folders.get_mut(idx) {
                    folder.legacy_policy = policy;
                    folder
                        .legacy_flag
                        .store(legacy_policy_to_u8(policy), Ordering::Relaxed);
                }
                self.save_config();
                Task::none()
            }
            Message::OpenOrCreateIgnoreFile(idx) => {
                if let Some(folder) = self.shared_folders.get(idx) {
                    let ignore_path = folder.path.join(IGNORE_FILE_NAME);
                    if !ignore_path.exists() {
                        let _ = std::fs::write(&ignore_path, IgnoreRules::default_template());
                        self.push_toast(
                            format!(
                                "{}: {}",
                                tr(self.language, "Создан", "Created"),
                                ignore_path.display()
                            ),
                            ToastKind::Success,
                        );
                    }
                    open_in_os(&ignore_path);
                }
                Task::none()
            }
            Message::RemoveFolder(idx) => {
                if idx < self.shared_folders.len() {
                    let removed = self.shared_folders.remove(idx);
                    let reg = self.folder_registry.clone();
                    let fid = removed.id.clone();
                    self.rt.spawn(async move {
                        reg.unregister(&fid).await;
                    });
                    self.save_config();
                    self.push_log(format!(
                        "{} '{}'",
                        tr(
                            self.language,
                            "Удалена общая папка",
                            "Removed shared folder"
                        ),
                        removed.id
                    ));
                }
                Task::none()
            }
            Message::CompareFolder(idx) => {
                let l = self.language;
                if let Some(folder) = self.shared_folders.get(idx) {
                    let fid = folder.id.clone();
                    let dir = folder.path.clone();
                    let target = folder.target.clone();
                    let direction = folder.direction;
                    let conf_pol = folder.conflict_policy;
                    let leg_pol = folder.legacy_policy;
                    let id = self.identity.clone();
                    let ui_tx = self.ui_tx.clone();
                    self.rt.spawn(async move {
                        let _ = ui_tx
                            .send(UiUpdate::FolderStatus(
                                fid.clone(),
                                tr(l, "Сравнение...", "Comparing...").into(),
                            ))
                            .await;
                        match compare_shared_folder_endpoint(
                            &dir, &fid, &target, &id, direction, conf_pol, leg_pol,
                        )
                        .await
                        {
                            Ok(res) => {
                                let _ = ui_tx
                                    .send(UiUpdate::FolderPreview(
                                        fid.clone(),
                                        res.preview,
                                        res.legacy_count,
                                    ))
                                    .await;
                                let _ = ui_tx
                                    .send(UiUpdate::FolderStatus(
                                        fid,
                                        tr(l, "Сравнение завершено", "Compared").into(),
                                    ))
                                    .await;
                            }
                            Err(e) => {
                                let _ = ui_tx
                                    .send(UiUpdate::FolderStatus(
                                        fid,
                                        format!(
                                            "{}: {e}",
                                            tr(l, "Ошибка сравнения", "Compare error")
                                        ),
                                    ))
                                    .await;
                            }
                        }
                    });
                }
                Task::none()
            }
            Message::SyncFolder(idx) => {
                let l = self.language;
                if let Some(folder) = self.shared_folders.get(idx) {
                    let fid = folder.id.clone();
                    let dir = folder.path.clone();
                    let target = folder.target.clone();
                    let dir_mode = folder.direction;
                    let policy = folder.conflict_policy;
                    let legacy_policy = folder.legacy_policy;
                    let lock = Arc::clone(&folder.sync_lock);
                    let id = self.identity.clone();
                    let ui_tx = self.ui_tx.clone();
                    self.rt.spawn(async move {
                        let _guard = lock.lock().await;
                        let _ = ui_tx
                            .send(UiUpdate::FolderStatus(
                                fid.clone(),
                                tr(l, "Синхронизация...", "Syncing...").into(),
                            ))
                            .await;
                        let ctrl = TransferControl::new();
                        match sync_shared_folder_endpoint(
                            &dir,
                            &fid,
                            &target,
                            &id,
                            dir_mode,
                            policy,
                            legacy_policy,
                            &ctrl,
                        )
                        .await
                        {
                            Ok(rep) => {
                                let msg = format!(
                                    "{} ({}: {}, {}: {}, {}: {})",
                                    tr(l, "Синхронизировано", "Synced"),
                                    tr(l, "перед.", "xfer"),
                                    rep.items_transferred,
                                    tr(l, "архив", "arch"),
                                    rep.archived_legacy,
                                    tr(l, "удал.", "del"),
                                    rep.deleted_legacy,
                                );
                                let _ = ui_tx.send(UiUpdate::FolderStatus(fid.clone(), msg)).await;
                                let _ = ui_tx
                                    .send(UiUpdate::Log(format!(
                                        "{} '{fid}' [{}]: xfer={}, arch={}, del={}",
                                        tr(l, "Папка", "Folder"),
                                        target.mode_label(l),
                                        rep.items_transferred,
                                        rep.archived_legacy,
                                        rep.deleted_legacy
                                    )))
                                    .await;
                            }
                            Err(e) => {
                                let _ = ui_tx
                                    .send(UiUpdate::FolderStatus(
                                        fid,
                                        format!("{}: {e}", tr(l, "Ошибка", "Error")),
                                    ))
                                    .await;
                            }
                        }
                    });
                }
                Task::none()
            }
            Message::ToggleAutoClipboard(enabled) => {
                self.auto_clipboard = enabled;
                self.sync_clipboard_targets();
                self.auto_clipboard_flag.store(enabled, Ordering::Relaxed);
                self.save_config();
                self.push_log(if enabled {
                    tr(
                        self.language,
                        "Автосинхронизация буфера включена",
                        "Auto-clipboard enabled",
                    )
                } else {
                    tr(
                        self.language,
                        "Автосинхронизация буфера выключена",
                        "Auto-clipboard disabled",
                    )
                });
                Task::none()
            }
            Message::SendClipboardNow => {
                let l = self.language;
                self.refresh_clipboard_preview();
                if let Some(addr) = self.target_addr() {
                    if let Some(text) = get_clipboard_text().ok().filter(|t| !t.is_empty()) {
                        let id = self.identity.clone();
                        let guard = self.clipboard_guard.clone();
                        let ui_tx = self.ui_tx.clone();
                        let hash = lier_sync_core::hash_bytes(text.as_bytes());
                        guard.record_sent(&addr.to_string(), &text, &hash);
                        self.rt.spawn(async move {
                            if let Err(e) = send_clipboard_text(addr, &id, &text).await {
                                let _ = ui_tx
                                    .send(UiUpdate::Log(format!(
                                        "{}: {e}",
                                        tr(l, "Ошибка отправки буфера", "Clipboard send error")
                                    )))
                                    .await;
                            }
                        });
                        let msg =
                            format!("{} -> {addr}", tr(l, "Буфер отправлен", "Clipboard sent"));
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Success);
                    } else if let Ok((w, h, png)) = get_clipboard_image_png() {
                        let id = self.identity.clone();
                        let guard = self.clipboard_guard.clone();
                        let ui_tx = self.ui_tx.clone();
                        let hash = lier_sync_core::hash_bytes(&png);
                        guard.record_sent_image(&addr.to_string(), w, h, &png, &hash);
                        self.rt.spawn(async move {
                            if let Err(e) = send_clipboard_image_png(addr, &id, w, h, png).await {
                                let _ = ui_tx
                                    .send(UiUpdate::Log(format!(
                                        "{}: {e}",
                                        tr(l, "Ошибка отправки картинки", "Image send error")
                                    )))
                                    .await;
                            }
                        });
                        let msg = format!(
                            "{} ({w}x{h}) -> {addr}",
                            tr(l, "Картинка буфера отправлена", "Clipboard image sent")
                        );
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Success);
                    } else {
                        let msg = tr(
                            l,
                            "Буфер обмена пуст (нет текста и картинки)",
                            "Clipboard is empty (no text or image)",
                        );
                        self.push_log(msg);
                        self.push_toast(msg, ToastKind::Warning);
                    }
                } else {
                    let msg = tr(
                        l,
                        "Укажите получателя во вкладке «Отправка»",
                        "Select a recipient in Quick Send tab",
                    );
                    self.push_log(msg);
                    self.push_toast(msg, ToastKind::Warning);
                }
                Task::none()
            }
            Message::PullClipboardNow => {
                let l = self.language;
                if let Some(addr) = self.target_addr() {
                    let id = self.identity.clone();
                    let guard = self.clipboard_guard.clone();
                    let ui_tx = self.ui_tx.clone();
                    self.rt.spawn(async move {
                        match fetch_clipboard_payload_from_peer(addr, &id).await {
                            Ok(RemoteClipboardPayload::Text {
                                sender_name,
                                sha256,
                                text,
                            }) => {
                                if text.is_empty() {
                                    let _ = ui_tx
                                        .send(UiUpdate::Log(
                                            tr(
                                                l,
                                                "Буфер обмена на удалённом устройстве пуст",
                                                "Remote device clipboard is empty",
                                            )
                                            .into(),
                                        ))
                                        .await;
                                } else if guard.accept_remote(&sender_name, &text, &sha256) {
                                    let _ = set_clipboard_text(&text);
                                    let preview: String = text.chars().take(60).collect();
                                    let _ = ui_tx
                                        .send(UiUpdate::Log(format!(
                                            "{} {sender_name}: {preview}",
                                            tr(l, "Получен буфер от", "Clipboard pulled from")
                                        )))
                                        .await;
                                }
                            }
                            Ok(RemoteClipboardPayload::Image {
                                sender_name,
                                sha256,
                                width,
                                height,
                                png_bytes,
                            }) => {
                                if guard.accept_remote_image(
                                    &sender_name,
                                    width,
                                    height,
                                    &png_bytes,
                                    &sha256,
                                ) {
                                    let _ = set_clipboard_image_png(&png_bytes);
                                    let _ = ui_tx
                                        .send(UiUpdate::Log(format!(
                                            "{} {sender_name}: [{width}x{height}]",
                                            tr(
                                                l,
                                                "Получена картинка в буфер от",
                                                "Pulled clipboard image from"
                                            )
                                        )))
                                        .await;
                                }
                            }
                            Err(e) => {
                                let _ = ui_tx
                                    .send(UiUpdate::Log(format!(
                                        "{}: {e}",
                                        tr(l, "Ошибка получения буфера", "Clipboard pull error")
                                    )))
                                    .await;
                            }
                        }
                    });
                } else {
                    self.push_log(tr(
                        l,
                        "Укажите получателя во вкладке «Отправка»",
                        "Select a recipient in Quick Send tab",
                    ));
                }
                Task::none()
            }
            Message::RefreshClipboardPreview => {
                self.refresh_clipboard_preview();
                Task::none()
            }
            Message::CopyHistoryClipboard(idx) => {
                let entries = self.clipboard_guard.history();
                if let Some(entry) = entries.get(idx) {
                    let ok = if entry.is_image {
                        entry
                            .image_png
                            .as_ref()
                            .map(|png| set_clipboard_image_png(png).is_ok())
                            .unwrap_or(false)
                    } else {
                        let _ = self.clipboard_guard.should_emit_local(&entry.full_text);
                        set_clipboard_text(&entry.full_text).is_ok()
                    };
                    if ok {
                        self.refresh_clipboard_preview();
                        self.push_toast(
                            tr(self.language, "Скопировано в буфер", "Copied to clipboard"),
                            ToastKind::Success,
                        );
                    }
                }
                Task::none()
            }
            Message::SelectChannelPolicy(policy) => {
                self.channel_policy = policy;
                self.save_config();
                self.push_log(format!(
                    "{}: {}",
                    tr(
                        self.language,
                        "Выбран режим каналов",
                        "Channel policy selected"
                    ),
                    policy.label(self.language)
                ));
                Task::none()
            }
            Message::RelayEndpointChanged(val) => {
                self.relay_endpoint = val;
                self.channels = probe_channels_for_lang(
                    self.p2p_port,
                    Some(&self.relay_endpoint),
                    self.language,
                );
                self.save_config();
                Task::none()
            }
            Message::SelectLanguage(lang) => {
                self.language = lang;
                self.channels =
                    probe_channels_for_lang(self.p2p_port, Some(&self.relay_endpoint), lang);
                for f in &mut self.shared_folders {
                    f.status =
                        folder_status_label(f.auto_sync.load(Ordering::Relaxed), f.direction, lang);
                }
                if let Some(tray) = &self.tray {
                    tray.apply_language(lang);
                }
                self.ping_status = tr(lang, "Не проверялось", "Not checked").to_string();
                if !self.transfer_active {
                    self.send_status = tr(
                        lang,
                        "Перетащите файлы или выберите их кнопками",
                        "Drag & drop files here or pick them below",
                    )
                    .to_string();
                }
                self.save_config();
                self.push_log(tr(lang, "Язык: Русский", "Language: English"));
                Task::none()
            }
            Message::SelectTheme(theme) => {
                self.theme_pref = theme;
                self.save_config();
                Task::none()
            }
            Message::ToggleMinimizeToTray(v) => {
                self.minimize_to_tray_on_close = v;
                self.save_config();
                Task::none()
            }
            Message::SelectIncomingPolicy(pol) => {
                self.incoming_policy = pol;
                let ask = pol != IncomingTransferPolicy::AutoAccept;
                self.confirm_incoming_files = ask;
                self.confirm_incoming_flag.store(ask, Ordering::Relaxed);
                self.incoming_policy_atomic
                    .store(pol.as_u8(), Ordering::Relaxed);
                self.save_config();
                Task::none()
            }
            Message::ToggleConfirmOutgoing(v) => {
                self.confirm_outgoing_send = v;
                self.save_config();
                Task::none()
            }
            Message::ToggleNotifyOnReceive(v) => {
                self.notify_on_receive = v;
                self.save_config();
                Task::none()
            }
            Message::ToggleAutostart(v) => {
                self.autostart = v;
                self.save_config();
                Task::perform(async move { (v, set_autostart(v)) }, |(enabled, res)| {
                    Message::AutostartResult(enabled, res)
                })
            }
            Message::AutostartResult(v, res) => {
                match res {
                    Ok(()) => {
                        self.autostart = v;
                        self.save_config();
                        self.push_toast(
                            if v {
                                tr(self.language, "Автозапуск включён", "Autostart enabled")
                            } else {
                                tr(self.language, "Автозапуск выключен", "Autostart disabled")
                            },
                            ToastKind::Success,
                        );
                    }
                    Err(e) => {
                        self.autostart = !v;
                        self.save_config();
                        self.push_toast(
                            format!(
                                "{}: {e}",
                                tr(self.language, "Ошибка автозапуска", "Autostart error")
                            ),
                            ToastKind::Error,
                        );
                    }
                }
                Task::none()
            }
            Message::ToggleLogsDrawer => {
                self.logs_open = !self.logs_open;
                Task::none()
            }
            Message::ClearLogs => {
                self.logs.clear();
                Task::none()
            }
            Message::DismissToast(id) => {
                self.toasts.retain(|t| t.id != id);
                Task::none()
            }
            Message::ToggleEncryptTransport(enabled) => {
                self.security.set_encrypt_transport(enabled);
                self.save_config();
                self.push_log(if enabled {
                    tr(
                        self.language,
                        "Шифрование X25519 + ChaCha20 включено",
                        "X25519 + ChaCha20 encryption enabled",
                    )
                } else {
                    tr(
                        self.language,
                        "Шифрование выключено",
                        "Transport encryption disabled",
                    )
                });
                Task::none()
            }
            Message::ToggleWhitelistOnly(enabled) => {
                self.security.set_whitelist_only(enabled);
                self.save_config();
                self.push_log(if enabled {
                    tr(
                        self.language,
                        "Включён белый список доверенных устройств",
                        "Trusted whitelist mode enabled",
                    )
                } else {
                    tr(
                        self.language,
                        "Белый список отключён",
                        "Trusted whitelist mode disabled",
                    )
                });
                Task::none()
            }
            Message::RotatePairingPin => {
                let pin = self.security.rotate_pin();
                let uri = build_pairing_uri(
                    &self.local_addr_label,
                    &self.identity.device_id,
                    &self.identity.device_name,
                    &self.identity.fingerprint,
                    &pin,
                );
                if let Ok(png) = generate_qr_png(&uri, 200) {
                    self.qr_handle = iced_image::Handle::from_bytes(png);
                }
                self.save_config();
                self.push_log(format!(
                    "{}: {pin}",
                    tr(self.language, "Обновлён PIN сопряжения", "New pairing PIN")
                ));
                Task::none()
            }
            Message::PairPinInputChanged(v) => {
                self.pair_pin_input = v.chars().filter(|c| c.is_ascii_digit()).take(8).collect();
                Task::none()
            }
            Message::PairTargetPeer => {
                let l = self.language;
                if let Some(addr) = self.target_addr() {
                    let pin = self.pair_pin_input.trim().to_string();
                    if pin.is_empty() {
                        self.pair_status =
                            tr(l, "Введите PIN другого устройства", "Enter peer PIN").into();
                        return Task::none();
                    }
                    self.pair_status = tr(l, "Сопряжение...", "Pairing...").into();
                    let id = self.identity.clone();
                    let sec = self.security.clone();
                    let ui_tx = self.ui_tx.clone();
                    self.rt.spawn(async move {
                        let upd = match pair_with_peer(addr, &id, &pin).await {
                            Ok(peer) => {
                                sec.add_or_update_trusted(
                                    &peer.device_id,
                                    &peer.device_name,
                                    &peer.fingerprint,
                                );
                                UiUpdate::PairFinished {
                                    message: format!(
                                        "{}: {} ({})",
                                        tr(l, "Сопряжено", "Paired"),
                                        peer.device_name,
                                        peer.fingerprint
                                    ),
                                    ok: true,
                                }
                            }
                            Err(e) => UiUpdate::PairFinished {
                                message: format!(
                                    "{}: {e}",
                                    tr(l, "Ошибка сопряжения", "Pairing error")
                                ),
                                ok: false,
                            },
                        };
                        let _ = ui_tx.send(upd).await;
                    });
                } else {
                    self.pair_status = tr(l, "Укажите IP:порт пира", "Enter peer IP:port").into();
                }
                Task::none()
            }
            Message::RemoveTrustedPeer(id_or_fp) => {
                if self.security.remove_trusted(&id_or_fp) {
                    self.save_config();
                    self.push_log(tr(
                        self.language,
                        "Устройство удалено из белого списка",
                        "Removed device from whitelist",
                    ));
                }
                Task::none()
            }
            Message::RefreshBtDevices => {
                self.bt_devices = list_paired_bluetooth_devices();
                if self.selected_bt_mac.is_empty() {
                    if let Some(first) = self.bt_devices.first() {
                        self.selected_bt_mac = first.mac.clone();
                    }
                }
                self.channels = probe_channels_for_lang(
                    self.p2p_port,
                    Some(&self.relay_endpoint),
                    self.language,
                );
                Task::none()
            }
            Message::SelectBtDevice(mac) => {
                self.selected_bt_mac = mac;
                Task::none()
            }
            Message::SendClipboardBluetooth => {
                let l = self.language;
                if self.selected_bt_mac.is_empty() {
                    self.push_log(tr(
                        l,
                        "Выберите Bluetooth-устройство",
                        "Select a Bluetooth device",
                    ));
                    return Task::none();
                }
                let mac = self.selected_bt_mac.clone();
                let id = self.identity.clone();
                let ui_tx = self.ui_tx.clone();
                if let Some(text) = get_clipboard_text().ok().filter(|t| !t.is_empty()) {
                    let guard = self.clipboard_guard.clone();
                    let hash = lier_sync_core::hash_bytes(text.as_bytes());
                    guard.record_sent(&format!("BT {mac}"), &text, &hash);
                    self.rt.spawn(async move {
                        let msg = match send_bluetooth_clipboard_text(mac, id, text).await {
                            Ok(()) => format!(
                                "{}: BT",
                                tr(l, "Буфер отправлен через", "Clipboard sent via")
                            ),
                            Err(e) => {
                                format!("{}: {e}", tr(l, "Ошибка Bluetooth", "Bluetooth error"))
                            }
                        };
                        let _ = ui_tx.send(UiUpdate::Log(msg)).await;
                    });
                } else if let Ok((w, h, png)) = get_clipboard_image_png() {
                    let guard = self.clipboard_guard.clone();
                    let hash = lier_sync_core::hash_bytes(&png);
                    guard.record_sent_image(&format!("BT {mac}"), w, h, &png, &hash);
                    self.rt.spawn(async move {
                        let msg = match send_bluetooth_clipboard_image(mac, id, w, h, png).await {
                            Ok(()) => format!(
                                "{}: BT ({w}x{h})",
                                tr(l, "Картинка отправлена через", "Image sent via")
                            ),
                            Err(e) => {
                                format!("{}: {e}", tr(l, "Ошибка Bluetooth", "Bluetooth error"))
                            }
                        };
                        let _ = ui_tx.send(UiUpdate::Log(msg)).await;
                    });
                } else {
                    self.push_log(tr(l, "Буфер обмена пуст", "Clipboard is empty"));
                }
                Task::none()
            }
            Message::SendQueueBluetooth => {
                let l = self.language;
                if self.selected_bt_mac.is_empty() || self.send_queue.is_empty() {
                    self.push_log(tr(
                        l,
                        "Выберите Bluetooth-устройство и добавьте файлы в очередь",
                        "Select a Bluetooth device and queue files first",
                    ));
                    return Task::none();
                }
                self.qs_target_mode = QuickSendTargetMode::Bluetooth;
                self.start_quick_send_batch();
                Task::none()
            }
            Message::InstallSendToShortcut => Task::perform(
                async { install_windows_sendto() },
                Message::SendToInstallResult,
            ),
            Message::SendToInstallResult(res) => {
                let l = self.language;
                match res {
                    Ok(path) => {
                        self.sendto_installed = true;
                        let msg = format!(
                            "{}: {}",
                            tr(
                                l,
                                "Добавлено в контекстное меню «Отправить»",
                                "Added to Explorer SendTo menu"
                            ),
                            path.display()
                        );
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Success);
                    }
                    Err(e) => {
                        let msg = format!(
                            "{}: {e}",
                            tr(l, "Ошибка создания ярлыка SendTo", "SendTo shortcut error")
                        );
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Error);
                    }
                }
                Task::none()
            }
            Message::FtpServerPortChanged(s) => {
                self.ftp_server_port = s;
                Task::none()
            }
            Message::FtpServerRootChanged(s) => {
                self.ftp_server_root = s;
                Task::none()
            }
            Message::PickFtpServerRoot => Task::perform(
                async { rfd::FileDialog::new().pick_folder() },
                Message::FtpServerRootPicked,
            ),
            Message::FtpServerRootPicked(Some(dir)) => {
                self.ftp_server_root = dir.display().to_string();
                Task::none()
            }
            Message::FtpServerRootPicked(None) => Task::none(),
            Message::FtpServerUserChanged(s) => {
                self.ftp_server_user = s;
                Task::none()
            }
            Message::FtpServerPassChanged(s) => {
                self.ftp_server_pass = s;
                Task::none()
            }
            Message::FtpServerToggleReadOnly(v) => {
                self.ftp_server_read_only = v;
                Task::none()
            }
            Message::FtpServerToggleStart => {
                let l = self.language;
                if let Some(handle) = self.ftp_server_handle.take() {
                    handle.stop();
                    self.ftp_server_url.clear();
                    let msg = tr(l, "FTP-сервер остановлен", "FTP server stopped").to_string();
                    self.push_log(msg.clone());
                    self.push_toast(msg, ToastKind::Info);
                    return Task::none();
                }
                let Ok(port) = self.ftp_server_port.trim().parse::<u16>() else {
                    self.push_toast(
                        tr(l, "Укажите корректный порт FTP", "Enter valid FTP port").to_string(),
                        ToastKind::Warning,
                    );
                    return Task::none();
                };
                let root_raw = self.ftp_server_root.trim().to_string();
                let root_dir = if root_raw.is_empty() {
                    self.receive_dir.clone()
                } else {
                    PathBuf::from(root_raw)
                };
                let username = self.ftp_server_user.trim().to_string();
                let password = self.ftp_server_pass.clone();
                let read_only = self.ftp_server_read_only;
                let ui_tx = self.ui_tx.clone();

                self.rt.spawn(async move {
                    let (ftp_tx, mut ftp_rx) = tokio::sync::mpsc::channel(128);
                    let ui_ev = ui_tx.clone();
                    tokio::spawn(async move {
                        while let Some(ev) = ftp_rx.recv().await {
                            let _ = ui_ev.send(UiUpdate::FtpServerActivity(ev)).await;
                        }
                    });
                    let res = start_ftp_server_with_events(
                        lier_sync_core::FtpServerConfig {
                            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port),
                            root_dir,
                            username,
                            password,
                            read_only,
                        },
                        Some(ftp_tx),
                    )
                    .await
                    .map(|h| {
                        let actual_port = h.addr().port();
                        let ip = detect_local_ipv4s()
                            .into_iter()
                            .next()
                            .unwrap_or(Ipv4Addr::LOCALHOST);
                        let url = format!("ftp://{ip}:{actual_port}");
                        (h, url)
                    })
                    .map_err(|e| e.to_string());
                    let _ = ui_tx.send(UiUpdate::FtpServerStarted(res)).await;
                });
                Task::none()
            }
            Message::CopyFtpServerUrl => {
                if !self.ftp_server_url.is_empty()
                    && set_clipboard_text(&self.ftp_server_url).is_ok()
                {
                    let msg = format!(
                        "{}: {}",
                        tr(self.language, "Скопирован URL", "Copied URL"),
                        self.ftp_server_url
                    );
                    self.push_toast(msg, ToastKind::Info);
                }
                Task::none()
            }
            Message::RemoveSendToShortcut => Task::perform(
                async { uninstall_windows_sendto() },
                Message::SendToRemoveResult,
            ),
            Message::SendToRemoveResult(res) => {
                let l = self.language;
                match res {
                    Ok(()) => {
                        self.sendto_installed = false;
                        let msg = tr(
                            l,
                            "Удалено из меню «Отправить»",
                            "Removed from Explorer SendTo menu",
                        )
                        .to_string();
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Info);
                    }
                    Err(e) => {
                        let msg = format!(
                            "{}: {e}",
                            tr(l, "Ошибка удаления ярлыка SendTo", "SendTo remove error")
                        );
                        self.push_log(msg.clone());
                        self.push_toast(msg, ToastKind::Error);
                    }
                }
                Task::none()
            }
            Message::FolderSyncLeftChanged(s) => {
                self.folder_sync_left = s;
                Task::none()
            }
            Message::PickFolderSyncLeft => Task::perform(
                async { rfd::FileDialog::new().pick_folder() },
                Message::FolderSyncLeftPicked,
            ),
            Message::FolderSyncLeftPicked(Some(dir)) => {
                self.folder_sync_left = dir.display().to_string();
                Task::none()
            }
            Message::FolderSyncLeftPicked(None) => Task::none(),
            Message::FolderSyncTargetModeChanged(mode) => {
                self.folder_sync_target_mode = mode;
                self.folder_sync_result = None;
                if mode == FolderSyncTargetMode::Mtp {
                    return Task::done(Message::FolderSyncMtpRefresh);
                }
                Task::none()
            }
            Message::FolderSyncRightLocalChanged(s) => {
                self.folder_sync_right_local = s;
                Task::none()
            }
            Message::PickFolderSyncRightLocal => Task::perform(
                async { rfd::FileDialog::new().pick_folder() },
                Message::FolderSyncRightLocalPicked,
            ),
            Message::FolderSyncRightLocalPicked(Some(dir)) => {
                self.folder_sync_right_local = dir.display().to_string();
                Task::none()
            }
            Message::FolderSyncRightLocalPicked(None) => Task::none(),
            Message::FolderSyncRemotePathChanged(s) => {
                self.folder_sync_remote_path = s;
                Task::none()
            }
            Message::FolderSyncFtpHostChanged(s) => {
                self.folder_sync_ftp_host = s;
                Task::none()
            }
            Message::FolderSyncFtpPortChanged(s) => {
                self.folder_sync_ftp_port = s;
                Task::none()
            }
            Message::FolderSyncFtpUserChanged(s) => {
                self.folder_sync_ftp_user = s;
                Task::none()
            }
            Message::FolderSyncFtpPassChanged(s) => {
                self.folder_sync_ftp_pass = s;
                Task::none()
            }
            Message::FolderSyncFtpPathChanged(s) => {
                self.folder_sync_ftp_path = s;
                Task::none()
            }
            Message::FolderSyncMtpRefresh => {
                let ui_tx = self.ui_tx.clone();
                self.rt.spawn(async move {
                    let res = tokio::task::spawn_blocking(list_mtp_devices)
                        .await
                        .unwrap_or_else(|e| Err(lier_sync_core::LierError::Protocol(e.to_string())))
                        .map_err(|e| e.to_string());
                    let _ = ui_tx.send(UiUpdate::MtpDevices(res)).await;
                });
                Task::none()
            }
            Message::FolderSyncMtpSelectDevice(idx) => {
                self.folder_sync_mtp_selected_idx = Some(idx);
                Task::none()
            }
            Message::FolderSyncMtpPathChanged(s) => {
                self.folder_sync_mtp_path = s;
                Task::none()
            }
            Message::FolderSyncToggleHash(v) => {
                self.folder_sync_compute_hash = v;
                Task::none()
            }
            Message::FolderSyncCompare => {
                if self.folder_sync_comparing || self.folder_sync_running {
                    return Task::none();
                }
                let l = self.language;
                let left_raw = self.folder_sync_left.trim().to_string();
                if left_raw.is_empty() {
                    self.push_toast(
                        tr(l, "Укажите левую папку", "Specify left folder").to_string(),
                        ToastKind::Warning,
                    );
                    return Task::none();
                }
                let left_dir = PathBuf::from(&left_raw);
                if !left_dir.is_dir() {
                    self.push_toast(
                        tr(l, "Левая папка не найдена", "Left folder not found").to_string(),
                        ToastKind::Error,
                    );
                    return Task::none();
                }

                let compute_hash = self.folder_sync_compute_hash;
                let preset = self.folder_sync_preset;
                let ui_tx = self.ui_tx.clone();
                let ctrl = TransferControl::new();

                match self.folder_sync_target_mode {
                    FolderSyncTargetMode::Local => {
                        let right_raw = self.folder_sync_right_local.trim().to_string();
                        if right_raw.is_empty() {
                            self.push_toast(
                                tr(l, "Укажите правую папку", "Specify right folder").to_string(),
                                ToastKind::Warning,
                            );
                            return Task::none();
                        }
                        let right_dir = PathBuf::from(&right_raw);
                        if left_dir == right_dir {
                            self.push_toast(
                                tr(
                                    l,
                                    "Левая и правая папки совпадают",
                                    "Left and right folders are identical paths",
                                )
                                .to_string(),
                                ToastKind::Warning,
                            );
                            return Task::none();
                        }
                        self.folder_sync_comparing = true;
                        self.folder_sync_control = Some(ctrl.clone());
                        self.folder_sync_status = tr(
                            l,
                            "Сканирование локальных папок...",
                            "Scanning local folders...",
                        )
                        .to_string();

                        self.rt.spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                if ctrl.is_cancelled() {
                                    return Err(tr(l, "Отменено", "Cancelled").to_string());
                                }
                                compare_folders_local_smart(
                                    &left_dir,
                                    &right_dir,
                                    compute_hash,
                                    preset,
                                )
                                .map_err(|e| e.to_string())
                            })
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()));
                            let _ = ui_tx.send(UiUpdate::FolderSyncCompared(res)).await;
                        });
                    }
                    FolderSyncTargetMode::Remote => {
                        let Some(addr) = self.target_addr() else {
                            self.push_toast(
                                tr(l, "Сначала выберите пир", "Select a peer first").to_string(),
                                ToastKind::Warning,
                            );
                            return Task::none();
                        };
                        let remote_dir = self.folder_sync_remote_path.trim().to_string();
                        if remote_dir.is_empty() {
                            self.push_toast(
                                tr(
                                    l,
                                    "Укажите путь или ID папки на пире",
                                    "Specify remote folder ID or path",
                                )
                                .to_string(),
                                ToastKind::Warning,
                            );
                            return Task::none();
                        }
                        self.folder_sync_comparing = true;
                        self.folder_sync_control = Some(ctrl);
                        self.folder_sync_status = tr(
                            l,
                            "Сравнение с удалённым пиром...",
                            "Comparing with remote peer...",
                        )
                        .to_string();
                        let identity = self.identity.clone();
                        self.rt.spawn(async move {
                            let res = compare_folders_remote(
                                addr,
                                &identity,
                                &left_dir,
                                &remote_dir,
                                compute_hash,
                                preset,
                            )
                            .await
                            .map_err(|e| e.to_string());
                            let _ = ui_tx.send(UiUpdate::FolderSyncCompared(res)).await;
                        });
                    }
                    FolderSyncTargetMode::Ftp => {
                        let Ok(cfg) = self.build_ftp_config() else {
                            self.push_toast(
                                tr(
                                    l,
                                    "Укажите корректный FTP хост и порт",
                                    "Enter valid FTP host and port",
                                )
                                .to_string(),
                                ToastKind::Warning,
                            );
                            return Task::none();
                        };
                        self.folder_sync_comparing = true;
                        self.folder_sync_control = Some(ctrl);
                        self.folder_sync_status = tr(
                            l,
                            "Сравнение с FTP сервером...",
                            "Comparing with FTP server...",
                        )
                        .to_string();
                        self.rt.spawn(async move {
                            let res = compare_folders_ftp(&left_dir, &cfg, compute_hash, preset)
                                .await
                                .map_err(|e| e.to_string());
                            let _ = ui_tx.send(UiUpdate::FolderSyncCompared(res)).await;
                        });
                    }
                    FolderSyncTargetMode::Mtp => {
                        let Some(dev) = self
                            .folder_sync_mtp_selected_idx
                            .and_then(|i| self.folder_sync_mtp_devices.get(i))
                            .cloned()
                        else {
                            self.push_toast(
                                tr(
                                    l,
                                    "Выберите USB MTP устройство (нажмите Обновить USB)",
                                    "Select a USB MTP device (click Refresh USB)",
                                )
                                .to_string(),
                                ToastKind::Warning,
                            );
                            return Task::none();
                        };
                        let subpath = self.folder_sync_mtp_path.trim().to_string();
                        self.folder_sync_comparing = true;
                        self.folder_sync_control = Some(ctrl);
                        self.folder_sync_status = tr(
                            l,
                            "Сканирование USB устройства (MTP)...",
                            "Scanning USB MTP device...",
                        )
                        .to_string();
                        self.rt.spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                compare_folders_mtp(
                                    &left_dir,
                                    &dev.device_id,
                                    &subpath,
                                    compute_hash,
                                    preset,
                                )
                                .map_err(|e| e.to_string())
                            })
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()));
                            let _ = ui_tx.send(UiUpdate::FolderSyncCompared(res)).await;
                        });
                    }
                }
                Task::none()
            }
            Message::FolderSyncTogglePause => {
                if let Some(ctrl) = &self.folder_sync_control {
                    if self.folder_sync_paused {
                        ctrl.resume();
                        self.folder_sync_paused = false;
                        self.folder_sync_status = tr(
                            self.language,
                            "Возобновление синхронизации...",
                            "Resuming sync...",
                        )
                        .to_string();
                    } else {
                        ctrl.pause();
                        self.folder_sync_paused = true;
                        self.folder_sync_status =
                            tr(self.language, "Пауза синхронизации", "Sync paused").to_string();
                    }
                }
                Task::none()
            }
            Message::FolderSyncResumeSaved => {
                if self.folder_sync_running || self.folder_sync_comparing {
                    return Task::none();
                }
                let Some(cp) = self.folder_sync_saved_checkpoint.clone() else {
                    return Task::none();
                };
                let l = self.language;
                let left_dir = PathBuf::from(&cp.left_dir);
                let target = match cp.mode.as_str() {
                    "local" => SyncResumeTarget::Local {
                        right_dir: PathBuf::from(&cp.right_target),
                    },
                    "ftp" => match cp.ftp_config() {
                        Ok(cfg) => SyncResumeTarget::Ftp { cfg },
                        Err(e) => {
                            self.push_toast(
                                format!("{}: {e}", tr(l, "Ошибка FTP конфига", "FTP config error")),
                                ToastKind::Error,
                            );
                            return Task::none();
                        }
                    },
                    "mtp" => {
                        let (dev_id, sub) = cp
                            .right_target
                            .split_once('|')
                            .map(|(a, b)| (a.to_string(), b.to_string()))
                            .unwrap_or_else(|| (cp.right_target.clone(), String::new()));
                        SyncResumeTarget::Mtp {
                            device_id: dev_id,
                            subpath: sub,
                        }
                    }
                    _ => match cp.right_target.trim().parse::<SocketAddr>() {
                        Ok(addr) => SyncResumeTarget::Remote {
                            addr,
                            identity: self.identity.clone(),
                            remote_dir: cp.ftp_config_json.clone(),
                        },
                        Err(_) => {
                            let Some(addr) = self.target_addr() else {
                                self.push_toast(
                                    tr(l, "Сначала выберите пир", "Select a peer first")
                                        .to_string(),
                                    ToastKind::Warning,
                                );
                                return Task::none();
                            };
                            SyncResumeTarget::Remote {
                                addr,
                                identity: self.identity.clone(),
                                remote_dir: cp.right_target.clone(),
                            }
                        }
                    },
                };
                self.folder_sync_status = tr(
                    l,
                    "Возобновление прерванной синхронизации...",
                    "Resuming interrupted sync...",
                )
                .to_string();
                self.launch_resumable_folder_sync(
                    target,
                    left_dir,
                    cp.right_target,
                    cp.ftp_config_json,
                    cp.items,
                    cp.completed_rel_paths,
                );
                Task::none()
            }
            Message::FolderSyncDiscardSaved => {
                SyncCheckpoint::clear(&Self::folder_sync_checkpoint_path());
                self.folder_sync_saved_checkpoint = None;
                Task::none()
            }
            Message::FolderSyncCancel => {
                if let Some(ctrl) = &self.folder_sync_control {
                    ctrl.cancel();
                }
                self.folder_sync_comparing = false;
                self.folder_sync_running = false;
                self.folder_sync_paused = false;
                self.folder_sync_started_at = None;
                self.folder_sync_progress = None;
                self.folder_sync_saved_checkpoint =
                    SyncCheckpoint::load(&Self::folder_sync_checkpoint_path())
                        .filter(|c| c.remaining_count() > 0);
                self.folder_sync_status =
                    tr(self.language, "Отменено пользователем", "Cancelled by user").to_string();
                Task::none()
            }
            Message::FolderSyncApplyPreset(preset) => {
                self.folder_sync_preset = preset;
                self.folder_sync_saved_actions.clear();
                if let Some(ref mut res) = self.folder_sync_result {
                    apply_preset(res, preset);
                }
                Task::none()
            }
            Message::FolderSyncCycleItemAction(rel_path) => {
                if let Some(ref mut res) = self.folder_sync_result
                    && let Some(item) = res.items.iter_mut().find(|i| i.rel_path == rel_path)
                {
                    item.action = cycle_sync_action(item.status, item.action);
                    if item.action == lier_sync_core::SyncAction::Skip {
                        self.folder_sync_saved_actions.remove(&rel_path);
                    }
                }
                Task::none()
            }
            Message::FolderSyncSearchChanged(s) => {
                self.folder_sync_search = s;
                self.folder_sync_visible_limit = 250;
                Task::none()
            }
            Message::FolderSyncFilterChanged(f) => {
                self.folder_sync_filter = f;
                self.folder_sync_visible_limit = 250;
                Task::none()
            }
            Message::FolderSyncDirFilterChanged(d) => {
                self.folder_sync_dir_filter = d;
                self.folder_sync_visible_limit = 250;
                Task::none()
            }
            Message::FolderSyncExtFilterChanged(e) => {
                self.folder_sync_ext_filter = e;
                self.folder_sync_visible_limit = 250;
                Task::none()
            }
            Message::FolderSyncClearFilters => {
                self.folder_sync_filter = FolderSyncFilter::All;
                self.folder_sync_dir_filter.clear();
                self.folder_sync_ext_filter.clear();
                self.folder_sync_search.clear();
                self.folder_sync_visible_limit = 250;
                Task::none()
            }
            Message::FolderSyncToggleItemEnabled(rel_path, enabled) => {
                if let Some(ref mut res) = self.folder_sync_result
                    && let Some(item) = res.items.iter_mut().find(|i| i.rel_path == rel_path)
                {
                    set_item_enabled(
                        item,
                        enabled,
                        &mut self.folder_sync_saved_actions,
                        self.folder_sync_preset,
                    );
                }
                Task::none()
            }
            Message::FolderSyncToggleCategory(cat, enabled) => {
                if let Some(ref mut res) = self.folder_sync_result {
                    for item in &mut res.items {
                        if item_matches_category(item, cat) {
                            set_item_enabled(
                                item,
                                enabled,
                                &mut self.folder_sync_saved_actions,
                                self.folder_sync_preset,
                            );
                        }
                    }
                }
                Task::none()
            }
            Message::FolderSyncToggleFilteredEnabled(enabled) => {
                if let Some(ref mut res) = self.folder_sync_result {
                    let targets: HashSet<String> = filtered_folder_sync_items(
                        &res.items,
                        self.folder_sync_filter,
                        &self.folder_sync_dir_filter,
                        &self.folder_sync_ext_filter,
                        &self.folder_sync_search,
                    )
                    .into_iter()
                    .map(|i| i.rel_path.clone())
                    .collect();
                    for item in &mut res.items {
                        if targets.contains(&item.rel_path) {
                            set_item_enabled(
                                item,
                                enabled,
                                &mut self.folder_sync_saved_actions,
                                self.folder_sync_preset,
                            );
                        }
                    }
                }
                Task::none()
            }
            Message::FolderSyncToggleRowSelect(rel_path) => {
                if self.current_modifiers.shift()
                    && let (Some(res), Some(anchor)) = (
                        self.folder_sync_result.as_ref(),
                        self.folder_sync_last_clicked.as_ref(),
                    )
                {
                    let filtered = filtered_folder_sync_items(
                        &res.items,
                        self.folder_sync_filter,
                        &self.folder_sync_dir_filter,
                        &self.folder_sync_ext_filter,
                        &self.folder_sync_search,
                    );
                    let a_idx = filtered.iter().position(|i| &i.rel_path == anchor);
                    let b_idx = filtered.iter().position(|i| i.rel_path == rel_path);
                    if let (Some(a), Some(b)) = (a_idx, b_idx) {
                        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                        for it in &filtered[lo..=hi] {
                            self.folder_sync_selected.insert(it.rel_path.clone());
                        }
                        self.folder_sync_last_clicked = Some(rel_path);
                        return Task::none();
                    }
                }
                if !self.folder_sync_selected.remove(&rel_path) {
                    self.folder_sync_selected.insert(rel_path.clone());
                }
                self.folder_sync_last_clicked = Some(rel_path);
                Task::none()
            }
            Message::FolderSyncSelectAllFiltered(select_all) => {
                if select_all {
                    if let Some(ref res) = self.folder_sync_result {
                        for item in filtered_folder_sync_items(
                            &res.items,
                            self.folder_sync_filter,
                            &self.folder_sync_dir_filter,
                            &self.folder_sync_ext_filter,
                            &self.folder_sync_search,
                        ) {
                            self.folder_sync_selected.insert(item.rel_path.clone());
                        }
                    }
                } else {
                    self.folder_sync_selected.clear();
                    self.folder_sync_last_clicked = None;
                }
                Task::none()
            }
            Message::FolderSyncBatchAction(op) => {
                if let Some(ref mut res) = self.folder_sync_result {
                    let targets: HashSet<String> = if !self.folder_sync_selected.is_empty() {
                        self.folder_sync_selected.clone()
                    } else {
                        filtered_folder_sync_items(
                            &res.items,
                            self.folder_sync_filter,
                            &self.folder_sync_dir_filter,
                            &self.folder_sync_ext_filter,
                            &self.folder_sync_search,
                        )
                        .into_iter()
                        .map(|i| i.rel_path.clone())
                        .collect()
                    };
                    for item in &mut res.items {
                        if targets.contains(&item.rel_path) {
                            apply_batch_op_to_item(
                                item,
                                op,
                                &mut self.folder_sync_saved_actions,
                                self.folder_sync_preset,
                            );
                        }
                    }
                }
                Task::none()
            }
            Message::FolderSyncShowMoreRows => {
                self.folder_sync_visible_limit = self.folder_sync_visible_limit.saturating_add(250);
                Task::none()
            }
            Message::FolderSyncShowAllRows => {
                self.folder_sync_visible_limit = usize::MAX;
                Task::none()
            }
            Message::FolderSyncOpenConflictsModal => {
                self.folder_sync_conflicts_modal = true;
                Task::none()
            }
            Message::FolderSyncCloseConflictsModal => {
                self.folder_sync_conflicts_modal = false;
                Task::none()
            }
            Message::FolderSyncResolveConflict(rel_path, choice) => {
                if let Some(ref mut res) = self.folder_sync_result
                    && let Some(item) = res.items.iter_mut().find(|i| i.rel_path == rel_path)
                {
                    item.action = resolve_conflict_action(choice);
                }
                Task::none()
            }
            Message::FolderSyncResolveAllConflicts(choice) => {
                if let Some(ref mut res) = self.folder_sync_result {
                    let act = resolve_conflict_action(choice);
                    for item in &mut res.items {
                        if item.status == lier_sync_core::DiffStatus::Conflict {
                            item.action = act;
                        }
                    }
                }
                Task::none()
            }
            Message::FolderSyncRequestExecute => {
                if self.folder_sync_comparing || self.folder_sync_running {
                    return Task::none();
                }
                let Some(ref res) = self.folder_sync_result else {
                    return Task::none();
                };
                let counts = res.counts();
                if counts.actionable == 0 {
                    return Task::none();
                }
                if counts.pending_deletes > 0 {
                    self.folder_sync_confirm_delete_modal = true;
                    return Task::none();
                }
                self.start_folder_sync_execution();
                Task::none()
            }
            Message::FolderSyncConfirmDeleteModal(confirmed) => {
                self.folder_sync_confirm_delete_modal = false;
                if confirmed {
                    self.start_folder_sync_execution();
                }
                Task::none()
            }

            Message::RefreshEcosystem => {
                let ui_tx = self.ui_tx.clone();
                let bridge_port = self.bridge_port;
                self.rt.spawn(async move {
                    let apps = probe_ecosystem_apps(bridge_port).await;
                    let _ = ui_tx.send(UiUpdate::EcosystemApps(apps)).await;
                });
                Task::none()
            }
        }
    }

    fn view(&self, _window: window::Id) -> Element<'_, Message> {
        let l = self.language;
        let p = resolve_palette(self.theme_pref, self.system_is_dark);

        let active_medium = select_active_medium(self.channel_policy, &self.channels)
            .map(|m| m.to_string())
            .unwrap_or_else(|| tr(l, "Нет канала", "No channel").to_string());

        let logo_widget = iced_image(self.logo_handle.clone()).width(28).height(28);
        let accent_teal = p.accent_teal;

        let version_badge = container(text("v1.5").size(11).color(accent_teal))
            .padding([3, 8])
            .style(move |theme| {
                let pal = theme::LierPalette::from_theme(theme);
                container::Style {
                    background: Some(Background::Color(pal.bg_elevated)),
                    border: Border {
                        width: 1.0,
                        color: Color {
                            a: 0.35,
                            ..pal.accent_teal
                        },
                        radius: 4.0.into(),
                    },
                    ..container::Style::default()
                }
            });

        let header = container(
            row![
                row![logo_widget, text("LierSync").size(20), version_badge]
                    .spacing(8)
                    .align_y(Alignment::Center),
                Space::new().width(Fill),
                row![
                    column![
                        text(format!(
                            "{}: {}",
                            tr(l, "Мой адрес", "My address"),
                            self.local_addr_label
                        ))
                        .size(13)
                        .color(p.accent_teal),
                        text(format!(
                            "{} · {}: {} · {active_medium}",
                            self.identity.device_name,
                            tr(l, "пиров", "peers"),
                            self.peers.len()
                        ))
                        .size(11)
                        .color(p.text_muted),
                    ]
                    .align_x(Alignment::End)
                    .spacing(2),
                    button(
                        row![
                            icon(ICON_COPY, 14.0),
                            text(tr(l, "Копировать", "Copy")).size(12)
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center)
                    )
                    .on_press(Message::CopyMyAddress)
                    .style(secondary_btn_style),
                    button(text(tr(l, "В трей", "To tray")).size(12))
                        .on_press(Message::HideToTray)
                        .style(secondary_btn_style),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .align_y(Alignment::Center),
        )
        .padding([10, 14])
        .style(surface_card_style);

        let tabs = row![
            tab_button(
                tr(l, "Отправка", "Quick Send"),
                ICON_SEND,
                ActiveTab::QuickSend,
                self.tab
            ),
            tab_button(
                tr(l, "Разовая синхр.", "Folder Sync"),
                ICON_SYNC,
                ActiveTab::FolderSync,
                self.tab
            ),
            tab_button(
                tr(l, "Автосинхр.", "Auto Sync"),
                ICON_SYNC,
                ActiveTab::SyncFolders,
                self.tab
            ),
            tab_button(
                tr(l, "Буфер обмена", "Clipboard"),
                ICON_CLIPBOARD,
                ActiveTab::Clipboard,
                self.tab
            ),
            tab_button(
                tr(l, "Каналы связи", "Channels"),
                ICON_CHANNELS,
                ActiveTab::Channels,
                self.tab
            ),
            Space::new().width(Fill),
            tab_button(
                tr(l, "Настройки", "Settings"),
                ICON_SETTINGS,
                ActiveTab::Settings,
                self.tab
            ),
            tab_button(
                tr(l, "О программе", "About"),
                ICON_INFO,
                ActiveTab::About,
                self.tab
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let body: Element<'_, Message> = match self.tab {
            ActiveTab::QuickSend => views::quick_send::view(self, p),
            ActiveTab::FolderSync => views::folder_sync::view(self, p),
            ActiveTab::SyncFolders => views::sync_folders::view(self, p),
            ActiveTab::Clipboard => views::clipboard::view(self, p),
            ActiveTab::Channels => views::channels::view(self, p),
            ActiveTab::Settings => views::settings::view(self, p),
            ActiveTab::About => views::about::view(self, p),
        };

        let logs_label = if self.logs_open {
            format!("{} ({}) ▼", tr(l, "Журнал", "Logs"), self.logs.len())
        } else {
            format!("{} ({}) ▲", tr(l, "Журнал", "Logs"), self.logs.len())
        };

        let footer = container(
            row![
                text(format!(
                    "{}: {}",
                    tr(l, "Сохранение", "Save folder"),
                    self.receive_dir.display()
                ))
                .size(11)
                .color(p.text_muted),
                button(
                    row![
                        icon(ICON_FOLDER, 13.0),
                        text(tr(l, "Открыть папку", "Open folder")).size(11)
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center)
                )
                .on_press(Message::OpenDownloadsFolder)
                .style(secondary_btn_style),
                Space::new().width(Fill),
                button(text(logs_label).size(11))
                    .on_press(Message::ToggleLogsDrawer)
                    .style(secondary_btn_style),
                text(format!("ID: {}", self.identity.fingerprint))
                    .size(11)
                    .color(p.text_muted),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([7, 12])
        .style(surface_card_style);

        let mut root_col = column![header, tabs, container(body).height(Fill)].spacing(10);
        if self.logs_open {
            root_col = root_col.push(views::logs_drawer::view(self, p));
        }
        root_col = root_col.push(footer);

        let base = container(root_col.padding(14)).width(Fill).height(Fill);

        let mut layers: Vec<Element<'_, Message>> = vec![base.into()];
        if self.drag_hovering {
            layers.push(views::overlays::drag_overlay(self, p));
        }
        if let Some(modal) = views::overlays::incoming_approval_modal(self, p) {
            layers.push(modal);
        }
        if let Some(modal) = views::overlays::outgoing_confirm_modal(self, p) {
            layers.push(modal);
        }
        if let Some(modal) = views::overlays::folder_sync_conflict_modal(self, p) {
            layers.push(modal);
        }
        if let Some(modal) = views::overlays::folder_sync_delete_confirm_modal(self, p) {
            layers.push(modal);
        }
        if !self.toasts.is_empty() {
            layers.push(views::overlays::toast_stack(self, p));
        }

        stack(layers).width(Fill).height(Fill).into()
    }

    fn folder_sync_checkpoint_path() -> PathBuf {
        AppConfig::default_path()
            .parent()
            .map(SyncCheckpoint::default_path)
            .unwrap_or_else(|| SyncCheckpoint::default_path(std::path::Path::new(".")))
    }

    fn launch_resumable_folder_sync(
        &mut self,
        target: SyncResumeTarget,
        left_dir: PathBuf,
        right_target_str: String,
        ftp_config_json: String,
        items: Vec<lier_sync_core::ComparisonItem>,
        initial_completed: std::collections::BTreeSet<String>,
    ) {
        let ctrl = TransferControl::new();
        self.folder_sync_running = true;
        self.folder_sync_paused = false;
        self.folder_sync_started_at = Some(Instant::now());
        self.folder_sync_control = Some(ctrl.clone());
        let ui_tx = self.ui_tx.clone();
        let cp_path = Self::folder_sync_checkpoint_path();

        self.rt.spawn(async move {
            let tx_prog = ui_tx.clone();
            let res = execute_sync_resumable(
                &target,
                &left_dir,
                &right_target_str,
                &ftp_config_json,
                items,
                Some(&cp_path),
                initial_completed,
                &ctrl,
                move |prog| {
                    let _ = tx_prog.try_send(UiUpdate::FolderSyncProgress(prog));
                },
            )
            .await
            .map_err(|e| e.to_string());
            let _ = ui_tx.send(UiUpdate::FolderSyncFinished(res)).await;
        });
    }

    fn start_folder_sync_execution(&mut self) {
        let Some(ref res) = self.folder_sync_result else {
            return;
        };
        let items = res.items.clone();
        let left_dir = PathBuf::from(self.folder_sync_left.trim());
        let l = self.language;

        match self.folder_sync_target_mode {
            FolderSyncTargetMode::Local => {
                let right_dir = PathBuf::from(self.folder_sync_right_local.trim());
                let right_str = right_dir.display().to_string();
                self.folder_sync_status =
                    tr(l, "Выполнение синхронизации...", "Executing folder sync...").to_string();
                self.launch_resumable_folder_sync(
                    SyncResumeTarget::Local { right_dir },
                    left_dir,
                    right_str,
                    String::new(),
                    items,
                    std::collections::BTreeSet::new(),
                );
            }
            FolderSyncTargetMode::Remote => {
                let Some(addr) = self.target_addr() else {
                    self.push_toast(
                        tr(l, "Сначала выберите пир", "Select a peer first").to_string(),
                        ToastKind::Warning,
                    );
                    return;
                };
                let remote_dir = self.folder_sync_remote_path.trim().to_string();
                let identity = self.identity.clone();
                self.folder_sync_status = tr(
                    l,
                    "Удалённая P2P синхронизация...",
                    "Executing remote P2P folder sync...",
                )
                .to_string();
                self.launch_resumable_folder_sync(
                    SyncResumeTarget::Remote {
                        addr,
                        identity,
                        remote_dir: remote_dir.clone(),
                    },
                    left_dir,
                    addr.to_string(),
                    remote_dir,
                    items,
                    std::collections::BTreeSet::new(),
                );
            }
            FolderSyncTargetMode::Ftp => {
                let Ok(cfg) = self.build_ftp_config() else {
                    self.push_toast(
                        tr(
                            l,
                            "Укажите корректный FTP хост и порт",
                            "Enter valid FTP host and port",
                        )
                        .to_string(),
                        ToastKind::Warning,
                    );
                    return;
                };
                let ftp_json = SyncCheckpoint::encode_ftp_config(&cfg);
                let right_str = cfg.remote_dir.clone();
                self.folder_sync_status =
                    tr(l, "FTP синхронизация...", "Executing FTP folder sync...").to_string();
                self.launch_resumable_folder_sync(
                    SyncResumeTarget::Ftp { cfg },
                    left_dir,
                    right_str,
                    ftp_json,
                    items,
                    std::collections::BTreeSet::new(),
                );
            }
            FolderSyncTargetMode::Mtp => {
                let Some(dev) = self
                    .folder_sync_mtp_selected_idx
                    .and_then(|i| self.folder_sync_mtp_devices.get(i))
                    .cloned()
                else {
                    self.push_toast(
                        tr(l, "Выберите USB MTP устройство", "Select a USB MTP device").to_string(),
                        ToastKind::Warning,
                    );
                    return;
                };
                let subpath = self.folder_sync_mtp_path.trim().to_string();
                let right_str = format!("{}|{}", dev.device_id, subpath);
                self.folder_sync_status = tr(
                    l,
                    "USB MTP синхронизация...",
                    "Executing USB MTP folder sync...",
                )
                .to_string();
                self.launch_resumable_folder_sync(
                    SyncResumeTarget::Mtp {
                        device_id: dev.device_id,
                        subpath,
                    },
                    left_dir,
                    right_str,
                    String::new(),
                    items,
                    std::collections::BTreeSet::new(),
                );
            }
        }
    }

    fn draft_mut(&mut self, ctx: TargetContext) -> &mut EndpointDraft {
        match ctx {
            TargetContext::QuickSend => &mut self.qs_draft,
            TargetContext::NewSyncFolder => &mut self.new_folder_draft,
        }
    }

    fn start_quick_send_batch(&mut self) {
        let l = self.language;
        if self.transfer_active || self.send_queue.is_empty() || !self.quick_send_ready() {
            return;
        }
        let paths = self.send_queue.clone();
        let id = self.identity.clone();
        let ui_tx = self.ui_tx.clone();
        let control = TransferControl::new();
        let control_clone = control.clone();
        let target_label = self.active_recipient_label();
        let mode = self.qs_target_mode;
        let peer_addr = self.target_addr();
        let bt_mac = self.selected_bt_mac.clone();
        let ftp_cfg = self.qs_draft.build_ftp_config().ok();
        let mtp_dev = self
            .qs_draft
            .mtp_selected_idx
            .and_then(|i| self.folder_sync_mtp_devices.get(i))
            .map(|d| d.device_id.clone());
        let mtp_sub = self.qs_draft.mtp_path.trim().to_string();
        let local_dir = PathBuf::from(self.qs_draft.local_path.trim());

        self.transfer_active = true;
        self.transfer_started_at = Some(Instant::now());
        self.transfer_speed_bps = 0.0;
        self.transfer_eta_secs = None;
        self.active_transfer_control = Some(control);
        self.send_progress = 0.0;
        self.file_progress = 0.0;
        self.send_status = format!(
            "{} {} -> {target_label}...",
            tr(l, "Отправка", "Sending"),
            paths.len()
        );

        self.rt.spawn(async move {
            let ui_prog = ui_tx.clone();
            let res = match mode {
                QuickSendTargetMode::Peer => {
                    let Some(addr) = peer_addr else {
                        return;
                    };
                    send_quick_batch_controlled(addr, &id, &paths, &control_clone, move |prog| {
                        let _ = ui_prog.try_send(UiUpdate::QuickSendProgress(prog));
                    })
                    .await
                }
                QuickSendTargetMode::Bluetooth => {
                    send_bluetooth_quick_batch_controlled(
                        bt_mac,
                        id,
                        paths.clone(),
                        &control_clone,
                        move |prog| {
                            let _ = ui_prog.try_send(UiUpdate::QuickSendProgress(prog));
                        },
                    )
                    .await
                }
                QuickSendTargetMode::Ftp => {
                    let Some(cfg) = ftp_cfg else {
                        return;
                    };
                    send_quick_ftp_controlled(&cfg, &paths, &control_clone, move |prog| {
                        let _ = ui_prog.try_send(UiUpdate::QuickSendProgress(prog));
                    })
                    .await
                }
                QuickSendTargetMode::Mtp => {
                    let Some(dev_id) = mtp_dev else {
                        return;
                    };
                    let paths_m = paths.clone();
                    let ctrl_m = control_clone.clone();
                    tokio::task::spawn_blocking(move || {
                        send_quick_mtp_controlled(
                            &dev_id,
                            &mtp_sub,
                            &paths_m,
                            &ctrl_m,
                            move |prog| {
                                let _ = ui_prog.try_send(UiUpdate::QuickSendProgress(prog));
                            },
                        )
                    })
                    .await
                    .unwrap_or_else(|e| Err(lier_sync_core::LierError::Protocol(e.to_string())))
                }
                QuickSendTargetMode::Local => {
                    send_quick_local_controlled(
                        local_dir,
                        paths.clone(),
                        &control_clone,
                        move |prog| {
                            let _ = ui_prog.try_send(UiUpdate::QuickSendProgress(prog));
                        },
                    )
                    .await
                }
            };

            match res {
                Ok(count) => {
                    let now = Local::now().format("%H:%M:%S").to_string();
                    let sent_recs: Vec<TransferRecord> = paths
                        .iter()
                        .map(|p| TransferRecord {
                            file_name: p
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("item")
                                .to_string(),
                            peer: target_label.clone(),
                            path: p.display().to_string(),
                            content_uri: None,
                            bytes: std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
                            time: now.clone(),
                            direction: TransferDirection::Sent,
                        })
                        .collect();
                    let _ = ui_tx.send(UiUpdate::SentFilesRecorded(sent_recs)).await;
                    let _ = ui_tx
                        .send(UiUpdate::QuickSendFinished {
                            message: format!(
                                "{}: {count} -> {target_label}",
                                tr(l, "Отправлено файлов", "Sent files")
                            ),
                            ok: true,
                            cancelled: false,
                        })
                        .await;
                }
                Err(lier_sync_core::LierError::Cancelled) => {
                    let _ = ui_tx
                        .send(UiUpdate::QuickSendFinished {
                            message: tr(
                                l,
                                "Отправка отменена пользователем",
                                "Transfer cancelled by user",
                            )
                            .to_string(),
                            ok: false,
                            cancelled: true,
                        })
                        .await;
                }
                Err(e) => {
                    let _ = ui_tx
                        .send(UiUpdate::QuickSendFinished {
                            message: format!("{}: {e}", tr(l, "Ошибка", "Error")),
                            ok: false,
                            cancelled: false,
                        })
                        .await;
                }
            }
        });
    }

    fn start_quick_pull(&mut self) {
        let l = self.language;
        if self.transfer_active || !self.quick_send_pull_ready() {
            return;
        }
        let ui_tx = self.ui_tx.clone();
        let control = TransferControl::new();
        let control_clone = control.clone();
        let target_label = self.active_recipient_label();
        let mode = self.qs_target_mode;
        let rx_dir = self.receive_dir.clone();
        let ftp_cfg = self.qs_draft.build_ftp_config().ok();
        let mtp_dev = self
            .qs_draft
            .mtp_selected_idx
            .and_then(|i| self.folder_sync_mtp_devices.get(i))
            .map(|d| d.device_id.clone());
        let mtp_sub = self.qs_draft.mtp_path.trim().to_string();
        let local_src = PathBuf::from(self.qs_draft.local_path.trim());

        self.transfer_active = true;
        self.transfer_started_at = Some(Instant::now());
        self.transfer_speed_bps = 0.0;
        self.transfer_eta_secs = None;
        self.active_transfer_control = Some(control);
        self.send_progress = 0.0;
        self.file_progress = 0.0;
        self.send_status = format!(
            "{} <- {target_label}...",
            tr(l, "Получение файлов", "Receiving files"),
        );

        self.rt.spawn(async move {
            let ui_prog = ui_tx.clone();
            let res = match mode {
                QuickSendTargetMode::Ftp => {
                    let Some(cfg) = ftp_cfg else {
                        return;
                    };
                    pull_quick_ftp_controlled(&cfg, &rx_dir, &control_clone, move |prog| {
                        let _ = ui_prog.try_send(UiUpdate::QuickSendProgress(prog));
                    })
                    .await
                }
                QuickSendTargetMode::Mtp => {
                    let Some(dev_id) = mtp_dev else {
                        return;
                    };
                    let rx_m = rx_dir.clone();
                    let ctrl_m = control_clone.clone();
                    tokio::task::spawn_blocking(move || {
                        pull_quick_mtp_controlled(&dev_id, &mtp_sub, &rx_m, &ctrl_m, move |prog| {
                            let _ = ui_prog.try_send(UiUpdate::QuickSendProgress(prog));
                        })
                    })
                    .await
                    .unwrap_or_else(|e| Err(lier_sync_core::LierError::Protocol(e.to_string())))
                }
                QuickSendTargetMode::Local => {
                    pull_quick_local_controlled(local_src, rx_dir, &control_clone, move |prog| {
                        let _ = ui_prog.try_send(UiUpdate::QuickSendProgress(prog));
                    })
                    .await
                }
                _ => Ok(Vec::new()),
            };

            match res {
                Ok(pulled) => {
                    let count = pulled.len();
                    let now = Local::now().format("%H:%M:%S").to_string();
                    let recs: Vec<TransferRecord> = pulled
                        .into_iter()
                        .map(|(rel, saved_path, bytes)| TransferRecord {
                            file_name: rel,
                            peer: target_label.clone(),
                            path: saved_path.display().to_string(),
                            content_uri: None,
                            bytes,
                            time: now.clone(),
                            direction: TransferDirection::Received,
                        })
                        .collect();
                    if !recs.is_empty() {
                        let _ = ui_tx.send(UiUpdate::SentFilesRecorded(recs)).await;
                    }
                    let _ = ui_tx
                        .send(UiUpdate::QuickSendFinished {
                            message: format!(
                                "{}: {count} <- {target_label}",
                                tr(l, "Получено файлов", "Pulled files")
                            ),
                            ok: true,
                            cancelled: false,
                        })
                        .await;
                }
                Err(lier_sync_core::LierError::Cancelled) => {
                    let _ = ui_tx
                        .send(UiUpdate::QuickSendFinished {
                            message: tr(
                                l,
                                "Получение отменено пользователем",
                                "Pull cancelled by user",
                            )
                            .to_string(),
                            ok: false,
                            cancelled: true,
                        })
                        .await;
                }
                Err(e) => {
                    let _ = ui_tx
                        .send(UiUpdate::QuickSendFinished {
                            message: format!("{}: {e}", tr(l, "Ошибка", "Error")),
                            ok: false,
                            cancelled: false,
                        })
                        .await;
                }
            }
        });
    }

    fn build_ftp_config(&self) -> std::result::Result<lier_sync_core::FtpTargetConfig, ()> {
        let host = self.folder_sync_ftp_host.trim().to_string();
        if host.is_empty() {
            return Err(());
        }
        let port = self
            .folder_sync_ftp_port
            .trim()
            .parse::<u16>()
            .map_err(|_| ())?;
        Ok(lier_sync_core::FtpTargetConfig {
            host,
            port,
            username: self.folder_sync_ftp_user.trim().to_string(),
            password: self.folder_sync_ftp_pass.clone(),
            remote_dir: if self.folder_sync_ftp_path.trim().is_empty() {
                "/".to_string()
            } else {
                self.folder_sync_ftp_path.trim().to_string()
            },
        })
    }
}

fn conflict_policy_to_u8(p: ConflictResolutionPolicy) -> u8 {
    match p {
        ConflictResolutionPolicy::KeepBothCopy => 0,
        ConflictResolutionPolicy::KeepLocal => 1,
        ConflictResolutionPolicy::KeepRemote => 2,
    }
}

fn conflict_policy_from_u8(v: u8) -> ConflictResolutionPolicy {
    match v {
        1 => ConflictResolutionPolicy::KeepLocal,
        2 => ConflictResolutionPolicy::KeepRemote,
        _ => ConflictResolutionPolicy::KeepBothCopy,
    }
}

fn legacy_policy_to_u8(p: LegacyFilePolicy) -> u8 {
    match p {
        LegacyFilePolicy::Keep => 0,
        LegacyFilePolicy::Archive => 1,
        LegacyFilePolicy::Delete => 2,
    }
}

fn legacy_policy_from_u8(v: u8) -> LegacyFilePolicy {
    match v {
        1 => LegacyFilePolicy::Archive,
        2 => LegacyFilePolicy::Delete,
        _ => LegacyFilePolicy::Keep,
    }
}

fn core_event_stream(handle: &ReceiverHandle<CoreEvent>) -> impl Stream<Item = CoreEvent> + use<> {
    let rx_arc = Arc::clone(&handle.1);
    stream::channel(
        64,
        move |mut output: iced::futures::channel::mpsc::Sender<CoreEvent>| async move {
            let mut rx = rx_arc.lock().await;
            while let Some(ev) = rx.recv().await {
                if output.send(ev).await.is_err() {
                    break;
                }
            }
        },
    )
}

fn ui_update_stream(handle: &ReceiverHandle<UiUpdate>) -> impl Stream<Item = UiUpdate> + use<> {
    let rx_arc = Arc::clone(&handle.1);
    stream::channel(
        64,
        move |mut output: iced::futures::channel::mpsc::Sender<UiUpdate>| async move {
            let mut rx = rx_arc.lock().await;
            while let Some(upd) = rx.recv().await {
                if output.send(upd).await.is_err() {
                    break;
                }
            }
        },
    )
}

fn main_window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(980.0, 660.0),
        min_size: Some(Size::new(720.0, 480.0)),
        icon: load_window_icon(),
        exit_on_close_request: false,
        ..window::Settings::default()
    }
}

fn load_window_icon() -> Option<window::Icon> {
    let img = image::load_from_memory(LOGO_PNG).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    window::icon::from_rgba(rgba.into_raw(), w, h).ok()
}

fn main() -> iced::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let is_minimized = args.iter().any(|a| a == "--minimized");
    let cli_paths: Vec<PathBuf> = args
        .iter()
        .filter(|a| a.as_str() != "--send" && a.as_str() != "--minimized")
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .collect();

    let Some(_single_instance_guard) = system::SingleInstanceGuard::acquire() else {
        // Another LierSync instance is already running: bring it to foreground (unless --minimized)
        // and forward any queued file paths.
        for _ in 0..8 {
            if try_forward_paths_to_running_instance(
                LIERSYNC_BRIDGE_PORT,
                &cli_paths,
                !is_minimized,
            ) {
                break;
            }
            std::thread::sleep(Duration::from_millis(75));
        }
        return Ok(());
    };

    iced::daemon(LierSyncApp::new, LierSyncApp::update, LierSyncApp::view)
        .title(LierSyncApp::title)
        .theme(LierSyncApp::theme)
        .subscription(LierSyncApp::subscription)
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{ConflictChoice, ThemeChoice, conflict_choices, theme_choices};
    use crate::state::FolderSyncBatchOp;
    use lier_sync_core::{AppLanguage, AppTheme};

    #[test]
    fn theme_palette_resolves_dark_light_and_system() {
        assert!(resolve_palette(AppTheme::Dark, false).is_dark);
        assert!(!resolve_palette(AppTheme::Light, true).is_dark);
        assert!(resolve_palette(AppTheme::System, true).is_dark);
        assert!(!resolve_palette(AppTheme::System, false).is_dark);
    }

    #[test]
    fn i18n_theme_and_conflict_choices_display_cleanly() {
        let themes = theme_choices(AppLanguage::En);
        assert_eq!(themes.len(), 3);
        assert_eq!(
            ThemeChoice(AppTheme::Light, AppLanguage::En).to_string(),
            "Light"
        );

        let conflicts = conflict_choices(AppLanguage::Ru);
        assert_eq!(conflicts.len(), 3);
        assert_eq!(
            ConflictChoice(ConflictResolutionPolicy::KeepRemote, AppLanguage::Ru).to_string(),
            "Брать удалённый"
        );
    }

    #[test]
    fn folder_sync_action_cycling_and_filtering_work() {
        use crate::state::{FolderSyncConflictChoice, filtered_folder_sync_items};
        use lier_sync_core::{ComparisonItem, DiffStatus, FolderFileInfo, SyncAction};

        assert_eq!(
            cycle_sync_action(DiffStatus::OnlyLeft, SyncAction::CopyLeftToRight),
            SyncAction::DeleteLeft
        );
        assert_eq!(
            cycle_sync_action(DiffStatus::OnlyLeft, SyncAction::DeleteLeft),
            SyncAction::Skip
        );
        assert_eq!(
            cycle_sync_action(DiffStatus::OnlyLeft, SyncAction::Skip),
            SyncAction::CopyLeftToRight
        );
        assert_eq!(
            cycle_sync_action(DiffStatus::Moved, SyncAction::MoveRight),
            SyncAction::CopyLeftToRight
        );
        assert_eq!(
            cycle_sync_action(DiffStatus::Moved, SyncAction::CopyLeftToRight),
            SyncAction::Skip
        );
        assert_eq!(
            resolve_conflict_action(FolderSyncConflictChoice::KeepBoth),
            SyncAction::KeepBoth
        );

        let sample_info = |name: &str| FolderFileInfo {
            rel_path: name.into(),
            size: 10,
            mtime: 100,
            file_hash: None,
        };
        let items = vec![
            ComparisonItem {
                rel_path: "a/one.txt".into(),
                left: Some(sample_info("a/one.txt")),
                right: None,
                status: DiffStatus::OnlyLeft,
                action: SyncAction::CopyLeftToRight,
                legacy_right_path: None,
            },
            ComparisonItem {
                rel_path: "b/conflict.txt".into(),
                left: Some(sample_info("b/conflict.txt")),
                right: Some(sample_info("b/conflict.txt")),
                status: DiffStatus::Conflict,
                action: SyncAction::Skip,
                legacy_right_path: None,
            },
        ];

        assert_eq!(
            filtered_folder_sync_items(&items, FolderSyncFilter::All, "", "", "").len(),
            2
        );
        assert_eq!(
            filtered_folder_sync_items(&items, FolderSyncFilter::Actionable, "", "", "").len(),
            1
        );
        assert_eq!(
            filtered_folder_sync_items(&items, FolderSyncFilter::Conflicts, "", "", "CONF").len(),
            1
        );
        assert_eq!(
            filtered_folder_sync_items(&items, FolderSyncFilter::All, "a/", ".txt", "one !conf")
                .len(),
            1
        );

        let mut test_items = items.clone();
        let mut saved = HashMap::new();
        set_item_enabled(&mut test_items[0], false, &mut saved, SyncPreset::TwoWay);
        assert_eq!(test_items[0].action, SyncAction::Skip);
        set_item_enabled(&mut test_items[0], true, &mut saved, SyncPreset::TwoWay);
        assert_eq!(test_items[0].action, SyncAction::CopyLeftToRight);

        apply_batch_op_to_item(
            &mut test_items[1],
            FolderSyncBatchOp::CopyLeftToRight,
            &mut saved,
            SyncPreset::TwoWay,
        );
        assert_eq!(test_items[1].action, SyncAction::CopyLeftToRight);
    }

    #[test]
    fn endpoint_draft_resolves_all_sync_modes_and_validates_inputs() {
        use lier_sync_core::{MtpDeviceInfo, PeerInfo};
        use std::time::Instant;

        let peers = vec![PeerInfo {
            device_id: "p1".into(),
            device_name: "Pixel".into(),
            os: "android".into(),
            addr: "192.168.43.10:47789".parse().unwrap(),
            last_seen: Instant::now(),
        }];
        let mtp = vec![MtpDeviceInfo {
            device_id: "usb-1".into(),
            friendly_name: "Pixel 8".into(),
            manufacturer: "Google".into(),
            description: "MTP".into(),
        }];

        let mut draft = EndpointDraft::with_default_addr("192.168.1.20:47789".into());
        assert_eq!(
            draft.resolve_peer_addr(&peers),
            Some("192.168.1.20:47789".parse().unwrap())
        );
        draft.peer_idx = Some(0);
        assert_eq!(
            draft.resolve_peer_addr(&peers),
            Some("192.168.43.10:47789".parse().unwrap())
        );

        let peer_ep = draft
            .to_sync_endpoint(SyncFolderTargetMode::Peer, &peers, &mtp)
            .unwrap();
        assert_eq!(
            peer_ep,
            SyncEndpoint::Peer {
                addr: "192.168.43.10:47789".into(),
                remote_folder: None,
            }
        );

        assert_eq!(
            draft.to_sync_endpoint(SyncFolderTargetMode::Local, &peers, &mtp),
            Err("empty_local")
        );
        draft.local_path = "D:\\SyncTarget".into();
        assert_eq!(
            draft
                .to_sync_endpoint(SyncFolderTargetMode::Local, &peers, &mtp)
                .unwrap(),
            SyncEndpoint::Local {
                path: "D:\\SyncTarget".into(),
            }
        );

        draft.ftp_host = "192.168.43.1".into();
        draft.ftp_port = "2121".into();
        draft.ftp_path = "/Music".into();
        assert_eq!(
            draft
                .to_sync_endpoint(SyncFolderTargetMode::Ftp, &peers, &mtp)
                .unwrap()
                .summary_label(),
            "ftp://192.168.43.1:2121/Music"
        );

        assert_eq!(
            draft
                .to_sync_endpoint(SyncFolderTargetMode::Mtp, &peers, &mtp)
                .unwrap()
                .mode_label(AppLanguage::En),
            "USB MTP"
        );
    }

    #[test]
    fn i18n_legacy_and_incoming_policy_choices_and_u8_roundtrips_work() {
        use crate::i18n::{
            IncomingPolicyChoice, LegacyChoice, incoming_policy_choices, legacy_choices,
        };

        assert_eq!(legacy_choices(AppLanguage::Ru).len(), 3);
        assert_eq!(
            LegacyChoice(LegacyFilePolicy::Archive, AppLanguage::En).to_string(),
            "Move to archive"
        );
        assert_eq!(incoming_policy_choices(AppLanguage::En).len(), 3);
        assert_eq!(
            IncomingPolicyChoice(IncomingTransferPolicy::TrustedOnly, AppLanguage::Ru).to_string(),
            "Доверенные без запроса"
        );

        for p in [
            ConflictResolutionPolicy::KeepBothCopy,
            ConflictResolutionPolicy::KeepLocal,
            ConflictResolutionPolicy::KeepRemote,
        ] {
            assert_eq!(conflict_policy_from_u8(conflict_policy_to_u8(p)), p);
        }
        for lp in LegacyFilePolicy::ALL {
            assert_eq!(legacy_policy_from_u8(legacy_policy_to_u8(lp)), lp);
        }
    }
}
