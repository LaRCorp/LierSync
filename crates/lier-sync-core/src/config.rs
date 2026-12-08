// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::channel::ChannelPolicy;
use crate::error::Result;
use crate::ftp_sync::FtpTargetConfig;
use crate::merkle::ConflictResolutionPolicy;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AppLanguage {
    #[default]
    Ru,
    En,
}

impl AppLanguage {
    pub fn as_code(self) -> &'static str {
        match self {
            AppLanguage::Ru => "ru",
            AppLanguage::En => "en",
        }
    }

    pub fn from_code(code: &str) -> Self {
        if code.eq_ignore_ascii_case("en") {
            AppLanguage::En
        } else {
            AppLanguage::Ru
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SyncDirection {
    #[default]
    Bidirectional,
    SendOnly,
    ReceiveOnly,
}

impl SyncDirection {
    pub const ALL: [SyncDirection; 3] = [
        SyncDirection::Bidirectional,
        SyncDirection::SendOnly,
        SyncDirection::ReceiveOnly,
    ];

    pub fn as_code(self) -> &'static str {
        match self {
            SyncDirection::Bidirectional => "bidirectional",
            SyncDirection::SendOnly => "send_only",
            SyncDirection::ReceiveOnly => "receive_only",
        }
    }

    pub fn from_code(code: &str) -> Self {
        match code {
            "send_only" => SyncDirection::SendOnly,
            "receive_only" => SyncDirection::ReceiveOnly,
            _ => SyncDirection::Bidirectional,
        }
    }

    pub fn label(self, lang: AppLanguage) -> &'static str {
        match (self, lang) {
            (SyncDirection::Bidirectional, AppLanguage::Ru) => "Общая (двусторонняя)",
            (SyncDirection::SendOnly, AppLanguage::Ru) => "Отправитель (отдавать)",
            (SyncDirection::ReceiveOnly, AppLanguage::Ru) => "Получатель (принимать)",
            (SyncDirection::Bidirectional, AppLanguage::En) => "Bidirectional (shared)",
            (SyncDirection::SendOnly, AppLanguage::En) => "Send only (upload)",
            (SyncDirection::ReceiveOnly, AppLanguage::En) => "Receive only (download)",
        }
    }
}

impl fmt::Display for SyncDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncDirection::Bidirectional => write!(f, "Общая (двусторонняя)"),
            SyncDirection::SendOnly => write!(f, "Отправитель (отдавать)"),
            SyncDirection::ReceiveOnly => write!(f, "Получатель (принимать)"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferDirection {
    Sent,
    Received,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferRecord {
    pub file_name: String,
    pub peer: String,
    pub path: String,
    #[serde(default)]
    pub content_uri: Option<String>,
    pub bytes: u64,
    pub time: String,
    pub direction: TransferDirection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LegacyFilePolicy {
    /// Leave extra/old files on the target untouched (safest default).
    #[default]
    Keep,
    /// Move extra/old files into `.liersync-archive/` on the target instead of deleting them.
    Archive,
    /// Delete extra/old files from the target (mirror behavior).
    Delete,
}

impl LegacyFilePolicy {
    pub const ALL: [LegacyFilePolicy; 3] = [
        LegacyFilePolicy::Keep,
        LegacyFilePolicy::Archive,
        LegacyFilePolicy::Delete,
    ];

    pub fn label(self, lang: AppLanguage) -> &'static str {
        match (self, lang) {
            (LegacyFilePolicy::Keep, AppLanguage::Ru) => "Не трогать старые",
            (LegacyFilePolicy::Archive, AppLanguage::Ru) => "Переместить в архив",
            (LegacyFilePolicy::Delete, AppLanguage::Ru) => "Удалять лишние",
            (LegacyFilePolicy::Keep, AppLanguage::En) => "Keep old files",
            (LegacyFilePolicy::Archive, AppLanguage::En) => "Move to archive",
            (LegacyFilePolicy::Delete, AppLanguage::En) => "Delete extra files",
        }
    }

    pub fn description(self, lang: AppLanguage) -> &'static str {
        match (self, lang) {
            (LegacyFilePolicy::Keep, AppLanguage::Ru) => {
                "Новые и изменённые файлы передаются; старые файлы на приёмнике остаются нетронутыми."
            }
            (LegacyFilePolicy::Archive, AppLanguage::Ru) => {
                "Старые/лишние файлы на приёмнике переносятся в папку .liersync-archive/ вместо удаления."
            }
            (LegacyFilePolicy::Delete, AppLanguage::Ru) => {
                "Приёмник приводится к точному виду источника: лишние и старые файлы удаляются."
            }
            (LegacyFilePolicy::Keep, AppLanguage::En) => {
                "New and modified files are synced; extra/old files on the target remain untouched."
            }
            (LegacyFilePolicy::Archive, AppLanguage::En) => {
                "Extra/old files on the target are moved into .liersync-archive/ instead of being deleted."
            }
            (LegacyFilePolicy::Delete, AppLanguage::En) => {
                "Target mirrors the source: extra and old files on the target are deleted."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum IncomingTransferPolicy {
    /// Always ask before receiving incoming Quick Send files.
    #[default]
    AskAlways,
    /// Auto-accept from paired/trusted devices; ask for unknown peers.
    TrustedOnly,
    /// Accept all incoming transfers automatically without prompting.
    AutoAccept,
}

impl IncomingTransferPolicy {
    pub const ALL: [IncomingTransferPolicy; 3] = [
        IncomingTransferPolicy::AskAlways,
        IncomingTransferPolicy::TrustedOnly,
        IncomingTransferPolicy::AutoAccept,
    ];

    pub fn as_u8(self) -> u8 {
        match self {
            IncomingTransferPolicy::AskAlways => 0,
            IncomingTransferPolicy::TrustedOnly => 1,
            IncomingTransferPolicy::AutoAccept => 2,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => IncomingTransferPolicy::TrustedOnly,
            2 => IncomingTransferPolicy::AutoAccept,
            _ => IncomingTransferPolicy::AskAlways,
        }
    }

    pub fn label(self, lang: AppLanguage) -> &'static str {
        match (self, lang) {
            (IncomingTransferPolicy::AskAlways, AppLanguage::Ru) => "Спрашивать всегда",
            (IncomingTransferPolicy::TrustedOnly, AppLanguage::Ru) => "Доверенные без запроса",
            (IncomingTransferPolicy::AutoAccept, AppLanguage::Ru) => "Принимать автоматически",
            (IncomingTransferPolicy::AskAlways, AppLanguage::En) => "Always ask",
            (IncomingTransferPolicy::TrustedOnly, AppLanguage::En) => "Auto for trusted",
            (IncomingTransferPolicy::AutoAccept, AppLanguage::En) => "Auto-accept all",
        }
    }
}

fn default_ftp_root() -> String {
    "/".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SyncEndpoint {
    Peer {
        addr: String,
        #[serde(default)]
        remote_folder: Option<String>,
    },
    Local {
        path: String,
    },
    Ftp {
        host: String,
        port: u16,
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: String,
        #[serde(default = "default_ftp_root")]
        remote_dir: String,
    },
    Mtp {
        device_id: String,
        #[serde(default)]
        device_label: String,
        #[serde(default)]
        subpath: String,
    },
}

impl SyncEndpoint {
    pub fn mode_label(&self, lang: AppLanguage) -> &'static str {
        match (self, lang) {
            (SyncEndpoint::Peer { .. }, _) => "P2P",
            (SyncEndpoint::Local { .. }, AppLanguage::Ru) => "Локальная",
            (SyncEndpoint::Local { .. }, AppLanguage::En) => "Local",
            (SyncEndpoint::Ftp { .. }, _) => "FTP",
            (SyncEndpoint::Mtp { .. }, _) => "USB MTP",
        }
    }

    pub fn summary_label(&self) -> String {
        match self {
            SyncEndpoint::Peer {
                addr,
                remote_folder,
            } => match remote_folder
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(rf) => format!("{addr} ({rf})"),
                None => addr.clone(),
            },
            SyncEndpoint::Local { path } => path.clone(),
            SyncEndpoint::Ftp {
                host,
                port,
                remote_dir,
                ..
            } => format!("ftp://{host}:{port}{remote_dir}"),
            SyncEndpoint::Mtp {
                device_label,
                device_id,
                subpath,
            } => {
                let name = if device_label.trim().is_empty() {
                    device_id.as_str()
                } else {
                    device_label.as_str()
                };
                if subpath.trim().is_empty() {
                    format!("mtp://{name}")
                } else {
                    format!("mtp://{name}/{}", subpath.trim_start_matches('/'))
                }
            }
        }
    }

    pub fn to_ftp_config(&self) -> Option<FtpTargetConfig> {
        match self {
            SyncEndpoint::Ftp {
                host,
                port,
                username,
                password,
                remote_dir,
            } => Some(FtpTargetConfig {
                host: host.clone(),
                port: *port,
                username: username.clone(),
                password: password.clone(),
                remote_dir: if remote_dir.trim().is_empty() {
                    "/".to_string()
                } else {
                    remote_dir.clone()
                },
            }),
            _ => None,
        }
    }

    pub fn from_ftp_config(cfg: &FtpTargetConfig) -> Self {
        SyncEndpoint::Ftp {
            host: cfg.host.clone(),
            port: cfg.port,
            username: cfg.username.clone(),
            password: cfg.password.clone(),
            remote_dir: cfg.remote_dir.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedFolderConfig {
    pub id: String,
    pub path: String,
    #[serde(default)]
    pub remote_addr: String,
    #[serde(default)]
    pub target: Option<SyncEndpoint>,
    pub auto_sync: bool,
    #[serde(default)]
    pub direction: SyncDirection,
    #[serde(default)]
    pub legacy_policy: LegacyFilePolicy,
    #[serde(default)]
    pub conflict_policy: ConflictResolutionPolicy,
}

impl SharedFolderConfig {
    pub fn effective_target(&self) -> SyncEndpoint {
        self.target.clone().unwrap_or_else(|| SyncEndpoint::Peer {
            addr: self.remote_addr.clone(),
            remote_folder: None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrustedPeer {
    pub device_id: String,
    pub device_name: String,
    pub fingerprint: String,
    #[serde(default)]
    pub added_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AppTheme {
    #[default]
    Dark,
    Light,
    System,
}

impl AppTheme {
    pub const ALL: [AppTheme; 3] = [AppTheme::Dark, AppTheme::Light, AppTheme::System];

    pub fn label(self, lang: AppLanguage) -> &'static str {
        match (self, lang) {
            (AppTheme::Dark, AppLanguage::Ru) => "Тёмная (LierTags)",
            (AppTheme::Light, AppLanguage::Ru) => "Светлая",
            (AppTheme::System, AppLanguage::Ru) => "Системная",
            (AppTheme::Dark, AppLanguage::En) => "Dark (LierTags)",
            (AppTheme::Light, AppLanguage::En) => "Light",
            (AppTheme::System, AppLanguage::En) => "System",
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub manual_addr: String,
    #[serde(default)]
    pub auto_clipboard: bool,
    #[serde(default)]
    pub channel_policy: ChannelPolicy,
    #[serde(default)]
    pub relay_endpoint: String,
    #[serde(default)]
    pub shared_folders: Vec<SharedFolderConfig>,
    #[serde(default)]
    pub transfer_history: Vec<TransferRecord>,
    #[serde(default)]
    pub language: AppLanguage,
    #[serde(default)]
    pub theme: AppTheme,
    #[serde(default = "default_true")]
    pub encrypt_transport: bool,
    #[serde(default)]
    pub whitelist_only: bool,
    #[serde(default)]
    pub pairing_pin: String,
    #[serde(default)]
    pub trusted_peers: Vec<TrustedPeer>,
    #[serde(default = "default_true")]
    pub minimize_to_tray_on_close: bool,
    #[serde(default)]
    pub confirm_incoming_files: bool,
    #[serde(default)]
    pub incoming_policy: IncomingTransferPolicy,
    #[serde(default)]
    pub confirm_outgoing_send: bool,
    #[serde(default = "default_true")]
    pub notify_on_receive: bool,
    #[serde(default)]
    pub autostart: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            manual_addr: String::new(),
            auto_clipboard: false,
            channel_policy: ChannelPolicy::Auto,
            relay_endpoint: String::new(),
            shared_folders: Vec::new(),
            transfer_history: Vec::new(),
            language: AppLanguage::Ru,
            theme: AppTheme::Dark,
            encrypt_transport: true,
            whitelist_only: false,
            pairing_pin: String::new(),
            trusted_peers: Vec::new(),
            minimize_to_tray_on_close: true,
            confirm_incoming_files: true,
            incoming_policy: IncomingTransferPolicy::AskAlways,
            confirm_outgoing_send: true,
            notify_on_receive: true,
            autostart: false,
        }
    }
}

impl AppConfig {
    pub fn default_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("LaRevole")
            .join("LierSync")
            .join("config.json")
    }

    pub fn load_from(path: &Path) -> Self {
        if path.exists() {
            if let Ok(raw) = fs::read_to_string(path) {
                if let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw) {
                    return cfg;
                }
            }
        }
        Self::default()
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        fs::write(path, json)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_v12_config_deserializes_with_v13_defaults() {
        let legacy_json =
            r#"{"manual_addr":"192.168.1.10:47789","auto_clipboard":true,"language":"en"}"#;
        let cfg: AppConfig = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(cfg.manual_addr, "192.168.1.10:47789");
        assert!(cfg.auto_clipboard);
        assert_eq!(cfg.language, AppLanguage::En);
        assert_eq!(cfg.theme, AppTheme::Dark);
        assert!(cfg.minimize_to_tray_on_close);
        assert!(!cfg.confirm_incoming_files);
        assert!(cfg.notify_on_receive);
        assert!(!cfg.autostart);
        assert_eq!(cfg.incoming_policy, IncomingTransferPolicy::AskAlways);
    }

    #[test]
    fn shared_folder_legacy_migration_and_sync_endpoint_roundtrip() {
        let old_json = r#"{
            "id":"docs",
            "path":"C:\\Docs",
            "remote_addr":"192.168.1.50:47789",
            "auto_sync":true
        }"#;
        let sf: SharedFolderConfig = serde_json::from_str(old_json).unwrap();
        assert_eq!(
            sf.effective_target(),
            SyncEndpoint::Peer {
                addr: "192.168.1.50:47789".into(),
                remote_folder: None,
            }
        );
        assert_eq!(sf.legacy_policy, LegacyFilePolicy::Keep);

        let ftp_sf = SharedFolderConfig {
            id: "music".into(),
            path: "/tmp/music".into(),
            remote_addr: String::new(),
            target: Some(SyncEndpoint::Ftp {
                host: "192.168.43.1".into(),
                port: 2121,
                username: "u".into(),
                password: "p".into(),
                remote_dir: "/Music".into(),
            }),
            auto_sync: true,
            direction: SyncDirection::SendOnly,
            legacy_policy: LegacyFilePolicy::Archive,
            conflict_policy: ConflictResolutionPolicy::KeepLocal,
        };
        let encoded = serde_json::to_string(&ftp_sf).unwrap();
        let decoded: SharedFolderConfig = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.legacy_policy, LegacyFilePolicy::Archive);
        assert_eq!(
            decoded.effective_target().summary_label(),
            "ftp://192.168.43.1:2121/Music"
        );
    }
}
