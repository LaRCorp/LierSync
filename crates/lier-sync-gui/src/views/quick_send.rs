// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::assets::{
    ICON_ARROW_DOWN, ICON_ARROW_UP, ICON_CLOSE, ICON_FILE, ICON_FOLDER, ICON_SEND, ICON_TRASH, icon,
};
use crate::format::{
    HistoryFilter, filter_transfer_history, format_bytes, format_eta, format_speed,
};
use crate::i18n::{IncomingPolicyChoice, incoming_policy_choices, tr};
use crate::state::{LierSyncApp, Message, QuickSendTargetMode, TargetContext};
use crate::theme::{
    LierPalette, crimson_btn_style, secondary_btn_style, surface_card_style, teal_btn_style,
};
use crate::views::target_picker::{
    bluetooth_endpoint_view, ftp_endpoint_view, local_endpoint_view, mtp_endpoint_view,
    peer_endpoint_view,
};
use iced::widget::{
    Space, button, checkbox, column, container, pick_list, progress_bar, row, scrollable, text,
    text_input,
};
use iced::{Alignment, Element, Fill};
use lier_sync_core::TransferDirection;
use std::path::PathBuf;

pub fn view<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let l = app.language;
    let mode_btn = |mode: QuickSendTargetMode, label: &'a str| {
        button(text(label).size(12))
            .on_press_maybe((!app.transfer_active).then_some(Message::QuickSendModeChanged(mode)))
            .style(if app.qs_target_mode == mode {
                teal_btn_style
            } else {
                secondary_btn_style
            })
    };

    let target_body: Element<'a, Message> = match app.qs_target_mode {
        QuickSendTargetMode::Peer => {
            peer_endpoint_view(app, p, TargetContext::QuickSend, &app.qs_draft, false, true)
        }
        QuickSendTargetMode::Bluetooth => bluetooth_endpoint_view(app, p),
        QuickSendTargetMode::Ftp => {
            ftp_endpoint_view(app, p, TargetContext::QuickSend, &app.qs_draft)
        }
        QuickSendTargetMode::Mtp => {
            mtp_endpoint_view(app, p, TargetContext::QuickSend, &app.qs_draft)
        }
        QuickSendTargetMode::Local => local_endpoint_view(
            app,
            p,
            TargetContext::QuickSend,
            &app.qs_draft,
            "Папка назначения / источник:",
            "Target / source folder:",
        ),
    };

    let incoming_opts = incoming_policy_choices(l);
    let consent_row = row![
        text(tr(l, "Приём входящих:", "Incoming files:"))
            .size(12)
            .color(p.text_muted),
        pick_list(
            incoming_opts,
            Some(IncomingPolicyChoice(app.incoming_policy, l)),
            |c| Message::SelectIncomingPolicy(c.0),
        )
        .width(205),
        Space::new().width(10),
        checkbox(app.confirm_outgoing_send)
            .label(tr(
                l,
                "Подтверждать перед отправкой",
                "Confirm before sending",
            ))
            .on_toggle(Message::ToggleConfirmOutgoing),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let peers_col = column![
        row![
            text(tr(
                l,
                "1. Получатель и способ передачи",
                "1. Recipient & Transfer Channel"
            ))
            .size(15),
            Space::new().width(Fill),
            text(app.active_recipient_label())
                .size(12)
                .color(p.accent_teal),
        ]
        .align_y(Alignment::Center),
        row![
            mode_btn(QuickSendTargetMode::Peer, tr(l, "Пир (P2P)", "Peer (P2P)")),
            mode_btn(QuickSendTargetMode::Bluetooth, "Bluetooth"),
            mode_btn(QuickSendTargetMode::Ftp, "FTP"),
            mode_btn(
                QuickSendTargetMode::Mtp,
                tr(l, "Телефон USB (MTP)", "USB Phone (MTP)")
            ),
            mode_btn(
                QuickSendTargetMode::Local,
                tr(l, "Локальная папка", "Local Folder")
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        target_body,
        consent_row,
    ]
    .spacing(8);

    let peers_card = container(peers_col)
        .padding(12)
        .width(Fill)
        .style(surface_card_style);

    let mut actions = row![
        text(tr(l, "2. Файлы и папки", "2. Files & Folders")).size(15),
        Space::new().width(Fill),
        button(
            row![
                icon(ICON_FILE, 14.0),
                text(tr(l, "Выбрать файлы", "Pick files")).size(12)
            ]
            .spacing(5)
            .align_y(Alignment::Center)
        )
        .on_press(Message::PickFiles)
        .style(secondary_btn_style),
        button(
            row![
                icon(ICON_FOLDER, 14.0),
                text(tr(l, "Добавить папку", "Add folder")).size(12)
            ]
            .spacing(5)
            .align_y(Alignment::Center)
        )
        .on_press(Message::PickFolderForSend)
        .style(secondary_btn_style),
        button(
            row![
                icon(ICON_TRASH, 14.0),
                text(tr(l, "Очистить", "Clear")).size(12)
            ]
            .spacing(5)
            .align_y(Alignment::Center)
        )
        .on_press(Message::ClearQueue)
        .style(crimson_btn_style),
        text(format!(
            "{}: {}",
            tr(l, "В очереди", "Queued"),
            app.send_queue.len()
        ))
        .size(12)
        .color(p.text_muted),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if cfg!(target_os = "windows") && !app.sendto_installed {
        actions = actions.push(
            button(text(tr(l, "+ В «Отправить»", "+ SendTo")).size(11))
                .on_press(Message::InstallSendToShortcut)
                .style(secondary_btn_style),
        );
    }

    let mut queue_col = column![].spacing(4);
    if app.send_queue.is_empty() {
        queue_col = queue_col.push(
            text(tr(
                l,
                "Перетащите сюда файлы или папки (либо Ctrl+V / выберите кнопками выше)",
                "Drag & drop files or folders here (or Ctrl+V / pick with buttons above)",
            ))
            .size(12)
            .color(p.text_muted),
        );
    } else {
        for (i, path) in app.send_queue.iter().enumerate() {
            let kind_icon = if path.is_dir() {
                ICON_FOLDER
            } else {
                ICON_FILE
            };
            let size_hint = std::fs::metadata(path)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| format!(" ({})", format_bytes(m.len(), l)))
                .unwrap_or_default();
            queue_col = queue_col.push(
                row![
                    icon(kind_icon, 14.0),
                    text(format!("{}{size_hint}", path.display()))
                        .size(12)
                        .width(Fill),
                    button(icon(ICON_CLOSE, 13.0))
                        .on_press(Message::RemoveQueuedItem(i))
                        .style(button::text),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
    }

    let send_btn = button(
        row![
            icon(ICON_SEND, 15.0),
            text(tr(l, "Отправить всё", "Send all")).size(13)
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .on_press_maybe(
        (!app.transfer_active && !app.send_queue.is_empty() && app.quick_send_ready())
            .then_some(Message::SendBatch),
    )
    .style(teal_btn_style);

    let mut progress_row = row![send_btn].spacing(8).align_y(Alignment::Center);

    if matches!(
        app.qs_target_mode,
        QuickSendTargetMode::Ftp | QuickSendTargetMode::Mtp | QuickSendTargetMode::Local
    ) {
        progress_row = progress_row.push(
            button(
                row![
                    icon(ICON_ARROW_DOWN, 14.0),
                    text(tr(l, "Получить в Загрузки", "Pull to Downloads")).size(12)
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .on_press_maybe(
                (!app.transfer_active && app.quick_send_pull_ready())
                    .then_some(Message::QuickSendPull),
            )
            .style(secondary_btn_style),
        );
    }

    progress_row = progress_row.push(
        column![
            progress_bar(0.0..=1.0, app.send_progress),
            progress_bar(0.0..=1.0, app.file_progress).girth(4.0),
        ]
        .spacing(3)
        .width(Fill),
    );

    if app.transfer_active {
        let is_paused = app
            .active_transfer_control
            .as_ref()
            .map(|c| c.is_paused())
            .unwrap_or(false);
        let pause_label = if is_paused {
            tr(l, "Продолжить", "Resume")
        } else {
            tr(l, "Пауза", "Pause")
        };
        progress_row = progress_row
            .push(
                button(text(pause_label).size(12))
                    .on_press(Message::TogglePauseTransfer)
                    .style(secondary_btn_style),
            )
            .push(
                button(text(tr(l, "Отмена", "Cancel")).size(12))
                    .on_press(Message::CancelTransfer)
                    .style(crimson_btn_style),
            );
    }

    let telemetry = if app.transfer_active && app.transfer_speed_bps > 0.0 {
        let speed = format_speed(app.transfer_speed_bps, l);
        let eta = app
            .transfer_eta_secs
            .map(|s| format!(" · ETA {}", format_eta(s, l)))
            .unwrap_or_default();
        format!("{} · {speed}{eta}", app.send_status)
    } else {
        app.send_status.clone()
    };

    let transfer_card = container(
        column![
            actions,
            scrollable(queue_col).height(85),
            progress_row,
            text(telemetry).size(12).color(p.text_muted),
        ]
        .spacing(8),
    )
    .padding(12)
    .width(Fill)
    .style(surface_card_style);

    let filter_btn = |f: HistoryFilter| {
        button(text(f.label(l)).size(11))
            .on_press(Message::HistoryFilterChanged(f))
            .style(if app.history_filter == f {
                teal_btn_style
            } else {
                secondary_btn_style
            })
    };

    let mut hist_col = column![
        row![
            text(tr(l, "История передач:", "Transfer history:")).size(13),
            text_input(
                tr(l, "Поиск по файлу или пиру...", "Search file or peer..."),
                &app.history_search
            )
            .on_input(Message::HistorySearchChanged)
            .size(12)
            .width(200),
            filter_btn(HistoryFilter::All),
            filter_btn(HistoryFilter::Sent),
            filter_btn(HistoryFilter::Received),
            Space::new().width(Fill),
            button(text(tr(l, "Очистить", "Clear")).size(11))
                .on_press(Message::ClearTransferHistory)
                .style(secondary_btn_style),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
    ]
    .spacing(6);

    let filtered = filter_transfer_history(
        &app.transfer_history,
        &app.history_search,
        app.history_filter,
    );

    if filtered.is_empty() {
        hist_col = hist_col.push(
            text(if app.transfer_history.is_empty() {
                tr(
                    l,
                    "Отправленные и полученные файлы будут сохраняться здесь",
                    "Sent and received files will appear here",
                )
            } else {
                tr(
                    l,
                    "Нет записей по текущему фильтру",
                    "No matching transfers",
                )
            })
            .size(12)
            .color(p.text_muted),
        );
    } else {
        for item in filtered.into_iter().take(30) {
            let (dir_icon, dir_txt) = match item.direction {
                TransferDirection::Sent => (ICON_ARROW_UP, tr(l, "Отпр.", "Sent")),
                TransferDirection::Received => (ICON_ARROW_DOWN, tr(l, "Получ.", "Recv")),
            };
            let path = PathBuf::from(&item.path);
            let mut r = row![
                icon(dir_icon, 13.0),
                text(format!(
                    "{} · {dir_txt} · {} ({}) · {}",
                    item.time,
                    item.file_name,
                    format_bytes(item.bytes, l),
                    item.peer
                ))
                .size(12)
                .width(Fill),
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            if item.direction == TransferDirection::Sent && path.exists() {
                r = r.push(
                    button(text(tr(l, "Повторить", "Retry")).size(11))
                        .on_press(Message::RetryTransfer(path.clone()))
                        .style(secondary_btn_style),
                );
            }
            r = r
                .push(
                    button(text(tr(l, "Открыть", "Open")).size(11))
                        .on_press(Message::OpenPath(path.clone()))
                        .style(teal_btn_style),
                )
                .push(
                    button(text(tr(l, "Папка", "Folder")).size(11))
                        .on_press(Message::RevealPath(path))
                        .style(secondary_btn_style),
                );

            hist_col = hist_col.push(r);
        }
    }

    let received_card = container(scrollable(hist_col).height(Fill))
        .padding(10)
        .width(Fill)
        .height(Fill)
        .style(surface_card_style);

    column![peers_card, transfer_card, received_card]
        .spacing(8)
        .height(Fill)
        .into()
}
