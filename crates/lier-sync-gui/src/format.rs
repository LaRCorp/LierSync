// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::i18n::tr;
use lier_sync_core::{AppLanguage, TransferDirection, TransferRecord};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryFilter {
    #[default]
    All,
    Sent,
    Received,
}

impl HistoryFilter {
    pub fn label(self, lang: AppLanguage) -> &'static str {
        match (self, lang) {
            (HistoryFilter::All, AppLanguage::Ru) => "Все",
            (HistoryFilter::Sent, AppLanguage::Ru) => "Отправленные",
            (HistoryFilter::Received, AppLanguage::Ru) => "Полученные",
            (HistoryFilter::All, AppLanguage::En) => "All",
            (HistoryFilter::Sent, AppLanguage::En) => "Sent",
            (HistoryFilter::Received, AppLanguage::En) => "Received",
        }
    }
}

pub fn format_bytes(bytes: u64, lang: AppLanguage) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} {}", b / GB, tr(lang, "ГБ", "GB"))
    } else if b >= MB {
        format!("{:.2} {}", b / MB, tr(lang, "МБ", "MB"))
    } else if b >= KB {
        format!("{:.1} {}", b / KB, tr(lang, "КБ", "KB"))
    } else {
        format!("{bytes} {}", tr(lang, "Б", "B"))
    }
}

pub fn format_speed(bytes_per_sec: f64, lang: AppLanguage) -> String {
    if bytes_per_sec <= 0.0 {
        return format!("0 {}/{}", tr(lang, "КБ", "KB"), tr(lang, "с", "s"));
    }
    let unit = format_bytes(bytes_per_sec.round() as u64, lang);
    format!("{unit}/{}", tr(lang, "с", "s"))
}

pub fn format_eta(seconds: u64, lang: AppLanguage) -> String {
    if seconds >= 3600 {
        let h = seconds / 3600;
        let m = (seconds % 3600) / 60;
        format!("~{h}{} {m}{}", tr(lang, "ч", "h"), tr(lang, "м", "m"))
    } else if seconds >= 60 {
        let m = seconds / 60;
        let s = seconds % 60;
        format!("~{m}{} {s}{}", tr(lang, "м", "m"), tr(lang, "с", "s"))
    } else {
        format!("~{seconds}{}", tr(lang, "с", "s"))
    }
}

pub fn filter_transfer_history<'a>(
    records: &'a [TransferRecord],
    query: &str,
    filter: HistoryFilter,
) -> Vec<&'a TransferRecord> {
    let needle = query.trim().to_lowercase();
    records
        .iter()
        .filter(|rec| match filter {
            HistoryFilter::All => true,
            HistoryFilter::Sent => rec.direction == TransferDirection::Sent,
            HistoryFilter::Received => rec.direction == TransferDirection::Received,
        })
        .filter(|rec| {
            if needle.is_empty() {
                true
            } else {
                rec.file_name.to_lowercase().contains(&needle)
                    || rec.peer.to_lowercase().contains(&needle)
                    || rec.path.to_lowercase().contains(&needle)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record(name: &str, peer: &str, direction: TransferDirection) -> TransferRecord {
        TransferRecord {
            file_name: name.to_string(),
            peer: peer.to_string(),
            path: format!("/tmp/{name}"),
            content_uri: None,
            bytes: 2048,
            time: "12:00:00".to_string(),
            direction,
        }
    }

    #[test]
    fn format_bytes_and_eta_are_human_readable() {
        assert_eq!(format_bytes(512, AppLanguage::En), "512 B");
        assert_eq!(format_bytes(2048, AppLanguage::En), "2.0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024, AppLanguage::Ru), "5.00 МБ");
        assert_eq!(format_eta(45, AppLanguage::En), "~45s");
        assert_eq!(format_eta(125, AppLanguage::Ru), "~2м 5с");
    }

    #[test]
    fn filter_history_applies_direction_and_search_query() {
        let recs = vec![
            sample_record("photo.png", "Phone", TransferDirection::Received),
            sample_record("report.pdf", "Laptop", TransferDirection::Sent),
            sample_record("notes.txt", "Phone", TransferDirection::Sent),
        ];

        assert_eq!(
            filter_transfer_history(&recs, "", HistoryFilter::All).len(),
            3
        );
        assert_eq!(
            filter_transfer_history(&recs, "", HistoryFilter::Sent).len(),
            2
        );
        let filtered = filter_transfer_history(&recs, "phone", HistoryFilter::Received);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].file_name, "photo.png");
    }
}
