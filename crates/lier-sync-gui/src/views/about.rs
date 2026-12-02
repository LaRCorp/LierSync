// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::i18n::tr;
use crate::state::{LierSyncApp, Message};
use crate::theme::{LierPalette, secondary_btn_style, surface_card_style};
use iced::widget::{
    Space, button, column, container, image as iced_image, row, rule, scrollable, text,
};
use iced::{Alignment, Element, Fill};

pub fn view<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let l = app.language;
    let logo_large = iced_image(app.logo_handle.clone()).width(56).height(56);

    let card = container(
        column![
            row![
                logo_large,
                column![
                    row![
                        text("LierSync").size(22),
                        text("v1.3").size(13).color(p.accent_teal),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text(tr(
                        l,
                        "Реактивный интерфейс на Iced 0.14 · P2P на Rust + Tokio",
                        "Reactive Iced 0.14 UI · P2P powered by Rust + Tokio",
                    ))
                    .size(12)
                    .color(p.text_muted),
                ]
                .spacing(3),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            rule::horizontal(1),
            text(tr(
                l,
                "Лёгкий нативный P2P-клиент для передачи файлов, синхронизации папок и общего буфера обмена.",
                "Lightweight native P2P client for fast file transfers, folder sync and shared clipboard.",
            ))
            .size(13),
            text(tr(
                l,
                "Разработчик: LaRevole (LaRCorp)",
                "Developer: LaRevole (LaRCorp)",
            ))
            .size(13)
            .color(p.text_muted),
            text(tr(
                l,
                "Лицензия: GNU General Public License v3.0 (GPLv3)",
                "License: GNU General Public License v3.0 (GPLv3)",
            ))
            .size(13)
            .color(p.text_muted),
            rule::horizontal(1),
            text(format!(
                "{}: {}",
                tr(l, "Имя узла", "Node name"),
                app.identity.device_name
            ))
            .size(12),
            text(format!(
                "{}: {}",
                tr(l, "Отпечаток", "Fingerprint"),
                app.identity.fingerprint
            ))
            .size(12),
            text(format!(
                "{}: {}",
                tr(l, "Папка загрузок", "Downloads folder"),
                app.receive_dir.display()
            ))
            .size(12),
            rule::horizontal(1),
            text(tr(
                l,
                "Горячие клавиши: Ctrl+1..6 (вкладки) · Ctrl+V (вставить в очередь) · Ctrl+Enter (отправить)",
                "Shortcuts: Ctrl+1..6 (tabs) · Ctrl+V (queue clipboard) · Ctrl+Enter (send batch)",
            ))
            .size(11)
            .color(p.text_muted),
            rule::horizontal(1),
            row![
                text(tr(
                    l,
                    "Экосистема LIER (локальные мосты)",
                    "LIER Ecosystem (local bridges)"
                ))
                .size(13),
                Space::new().width(Fill),
                button(text(tr(l, "Обновить", "Refresh")).size(11))
                    .on_press(Message::RefreshEcosystem)
                    .style(secondary_btn_style),
            ]
            .align_y(Alignment::Center),
            column(
                app.ecosystem_apps
                    .iter()
                    .map(|app_item| {
                        let badge_color = if app_item.online {
                            p.accent_teal
                        } else {
                            p.text_muted
                        };
                        let state_label = if app_item.online {
                            format!("ONLINE ({})", app_item.detail)
                        } else {
                            tr(l, "не запущено", "offline").to_string()
                        };
                        row![
                            text(&app_item.name).size(12),
                            text(format!(":{}", app_item.port))
                                .size(12)
                                .color(p.text_muted),
                            Space::new().width(Fill),
                            text(state_label).size(12).color(badge_color),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .into()
                    })
                    .collect::<Vec<_>>()
            )
            .spacing(4),
        ]
        .spacing(10),
    )
    .padding(18)
    .width(Fill)
    .style(surface_card_style);

    scrollable(card).height(Fill).into()
}
