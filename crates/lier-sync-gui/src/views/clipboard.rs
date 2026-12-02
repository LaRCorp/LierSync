// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::assets::{ICON_ARROW_DOWN, ICON_ARROW_UP, ICON_CLIPBOARD, ICON_COPY, ICON_SYNC, icon};
use crate::i18n::tr;
use crate::state::{LierSyncApp, Message};
use crate::theme::{
    LierPalette, elevated_card_style, secondary_btn_style, surface_card_style, teal_btn_style,
};
use iced::widget::{
    Space, button, checkbox, column, container, image as iced_image, row, scrollable, text,
};
use iced::{Alignment, Element, Fill};
use lier_sync_core::ClipboardDirection;

pub fn view<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let l = app.language;
    let controls = container(
        row![
            checkbox(app.auto_clipboard)
                .label(tr(
                    l,
                    "Автосинхронизация буфера обмена (в фоне, анти-эхо)",
                    "Auto-sync clipboard (background, anti-echo)",
                ))
                .on_toggle(Message::ToggleAutoClipboard),
            Space::new().width(Fill),
            button(
                row![
                    icon(ICON_ARROW_DOWN, 14.0),
                    text(tr(l, "Получить с устройства", "Pull from peer")).size(12)
                ]
                .spacing(6)
                .align_y(Alignment::Center)
            )
            .on_press(Message::PullClipboardNow)
            .style(secondary_btn_style),
            button(
                row![
                    icon(ICON_CLIPBOARD, 14.0),
                    text(tr(l, "Отправить сейчас", "Send now")).size(12)
                ]
                .spacing(6)
                .align_y(Alignment::Center)
            )
            .on_press(Message::SendClipboardNow)
            .style(teal_btn_style),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(12)
    .width(Fill)
    .style(surface_card_style);

    let mut preview_col = column![
        row![
            text(tr(
                l,
                "Текущий буфер обмена на этом ПК",
                "Current local clipboard"
            ))
            .size(14),
            Space::new().width(Fill),
            button(
                row![
                    icon(ICON_SYNC, 13.0),
                    text(tr(l, "Обновить", "Refresh")).size(11)
                ]
                .spacing(5)
                .align_y(Alignment::Center)
            )
            .on_press(Message::RefreshClipboardPreview)
            .style(secondary_btn_style),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(6);

    if let Some(handle) = &app.clipboard_preview.image_handle {
        let dims = app
            .clipboard_preview
            .image_dims
            .map(|(w, h)| format!("{w}×{h} PNG"))
            .unwrap_or_else(|| "PNG".to_string());
        preview_col = preview_col.push(
            row![
                container(iced_image(handle.clone()).width(96).height(64))
                    .padding(4)
                    .style(elevated_card_style),
                text(dims).size(12).color(p.accent_teal),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
    } else if let Some(txt) = &app.clipboard_preview.text_preview {
        preview_col = preview_col.push(
            container(text(txt).size(12))
                .padding(8)
                .width(Fill)
                .style(elevated_card_style),
        );
    } else {
        preview_col = preview_col.push(
            text(tr(
                l,
                "Буфер обмена пуст или содержит неподдерживаемый формат",
                "Clipboard is empty or contains an unsupported format",
            ))
            .size(12)
            .color(p.text_muted),
        );
    }

    let preview_card = container(preview_col)
        .padding(12)
        .width(Fill)
        .style(surface_card_style);

    let entries = app.clipboard_guard.history();
    let mut hist_col =
        column![text(tr(l, "История буфера обмена:", "Clipboard history:")).size(15)].spacing(6);
    if entries.is_empty() {
        hist_col = hist_col.push(
            text(tr(l, "История пуста", "History is empty"))
                .size(13)
                .color(p.text_muted),
        );
    } else {
        for (idx, entry) in entries.into_iter().enumerate() {
            let (dir_icon, dir_label) = match entry.direction {
                ClipboardDirection::Sent => (ICON_ARROW_UP, tr(l, "Отправлено", "Sent")),
                ClipboardDirection::Received => (ICON_ARROW_DOWN, tr(l, "Получено", "Received")),
            };
            hist_col = hist_col.push(
                container(
                    column![
                        row![
                            icon(dir_icon, 14.0),
                            text(format!(
                                "{dir_label} · {} · {}",
                                entry.timestamp.format("%H:%M:%S"),
                                entry.peer_name
                            ))
                            .size(12)
                            .color(p.text_muted)
                            .width(Fill),
                            button(
                                row![
                                    icon(ICON_COPY, 12.0),
                                    text(tr(l, "В буфер", "Copy")).size(11)
                                ]
                                .spacing(4)
                                .align_y(Alignment::Center)
                            )
                            .on_press(Message::CopyHistoryClipboard(idx))
                            .style(secondary_btn_style),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        text(entry.preview).size(13),
                    ]
                    .spacing(4),
                )
                .padding(10)
                .width(Fill)
                .style(surface_card_style),
            );
        }
    }

    column![controls, preview_card, scrollable(hist_col).height(Fill)]
        .spacing(10)
        .height(Fill)
        .into()
}
