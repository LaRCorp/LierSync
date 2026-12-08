// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use lier_sync_core::{
    AppLanguage, AppTheme, ChannelPolicy, ConflictResolutionPolicy, IncomingTransferPolicy,
    LegacyFilePolicy, SyncDirection,
};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirChoice(pub SyncDirection, pub AppLanguage);

impl fmt::Display for DirChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.label(self.1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolicyChoice(pub ChannelPolicy, pub AppLanguage);

impl fmt::Display for PolicyChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.label(self.1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeChoice(pub AppTheme, pub AppLanguage);

impl fmt::Display for ThemeChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.label(self.1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConflictChoice(pub ConflictResolutionPolicy, pub AppLanguage);

impl fmt::Display for ConflictChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match (self.0, self.1) {
            (ConflictResolutionPolicy::KeepBothCopy, AppLanguage::Ru) => "Создавать копию",
            (ConflictResolutionPolicy::KeepLocal, AppLanguage::Ru) => "Оставлять локальный",
            (ConflictResolutionPolicy::KeepRemote, AppLanguage::Ru) => "Брать удалённый",
            (ConflictResolutionPolicy::KeepBothCopy, AppLanguage::En) => "Keep conflict copy",
            (ConflictResolutionPolicy::KeepLocal, AppLanguage::En) => "Keep local",
            (ConflictResolutionPolicy::KeepRemote, AppLanguage::En) => "Take remote",
        };
        f.write_str(label)
    }
}

pub fn dir_choices(lang: AppLanguage) -> [DirChoice; 3] {
    [
        DirChoice(SyncDirection::Bidirectional, lang),
        DirChoice(SyncDirection::SendOnly, lang),
        DirChoice(SyncDirection::ReceiveOnly, lang),
    ]
}

pub fn policy_choices(lang: AppLanguage) -> [PolicyChoice; 5] {
    [
        PolicyChoice(ChannelPolicy::Auto, lang),
        PolicyChoice(ChannelPolicy::WifiLanOnly, lang),
        PolicyChoice(ChannelPolicy::WifiDirectUsbOnly, lang),
        PolicyChoice(ChannelPolicy::BluetoothPreferred, lang),
        PolicyChoice(ChannelPolicy::InternetRelay, lang),
    ]
}

pub fn theme_choices(lang: AppLanguage) -> [ThemeChoice; 3] {
    [
        ThemeChoice(AppTheme::Dark, lang),
        ThemeChoice(AppTheme::Light, lang),
        ThemeChoice(AppTheme::System, lang),
    ]
}

pub fn conflict_choices(lang: AppLanguage) -> [ConflictChoice; 3] {
    [
        ConflictChoice(ConflictResolutionPolicy::KeepBothCopy, lang),
        ConflictChoice(ConflictResolutionPolicy::KeepLocal, lang),
        ConflictChoice(ConflictResolutionPolicy::KeepRemote, lang),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegacyChoice(pub LegacyFilePolicy, pub AppLanguage);

impl fmt::Display for LegacyChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.label(self.1))
    }
}

pub fn legacy_choices(lang: AppLanguage) -> [LegacyChoice; 3] {
    [
        LegacyChoice(LegacyFilePolicy::Keep, lang),
        LegacyChoice(LegacyFilePolicy::Archive, lang),
        LegacyChoice(LegacyFilePolicy::Delete, lang),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IncomingPolicyChoice(pub IncomingTransferPolicy, pub AppLanguage);

impl fmt::Display for IncomingPolicyChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.label(self.1))
    }
}

pub fn incoming_policy_choices(lang: AppLanguage) -> [IncomingPolicyChoice; 3] {
    [
        IncomingPolicyChoice(IncomingTransferPolicy::AskAlways, lang),
        IncomingPolicyChoice(IncomingTransferPolicy::TrustedOnly, lang),
        IncomingPolicyChoice(IncomingTransferPolicy::AutoAccept, lang),
    ]
}

pub fn tr<'a>(lang: AppLanguage, ru: &'a str, en: &'a str) -> &'a str {
    match lang {
        AppLanguage::Ru => ru,
        AppLanguage::En => en,
    }
}

pub fn folder_status_label(auto_enabled: bool, dir: SyncDirection, lang: AppLanguage) -> String {
    let mode = if auto_enabled {
        tr(lang, "Авто", "Auto")
    } else {
        tr(lang, "Ручной", "Manual")
    };
    format!("{mode} · {}", dir.label(lang))
}
