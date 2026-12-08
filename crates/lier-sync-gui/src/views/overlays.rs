// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::assets::{ICON_CLOSE, ICON_FILE, ICON_SEND, ICON_SYNC, ICON_TRASH, icon};
use crate::format::format_bytes;
use crate::i18n::tr;
use crate::state::{FolderSyncConflictChoice, LierSyncApp, Message, ToastKind};
use crate::theme::{
    LierPalette, crimson_btn_style, drop_overlay_backdrop_style, elevated_card_style,
    modal_backdrop_style, secondary_btn_style, surface_card_style, teal_btn_style,
    toast_card_style,
};
use iced::widget::{Space, button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Fill};
use lier_sync_core::{DiffStatus, SyncAction};

pub fn drag_overlay<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let l = app.language;
    container(
        container(
            column![
                icon(ICON_SEND, 38.0),
                text(tr(
                    l,
                    "Отпустите файлы или папки, чтобы добавить их в очередь",
                    "Drop files or folders here to add them to the queue"
                ))
                .size(18)
                .color(p.accent_teal),
                text(tr(l, "Нажмите Esc для отмены", "Press Esc to dismiss"))
                    .size(12)
                    .color(p.text_muted),
            ]
            .spacing(10)
            .align_x(Alignment::Center),
        )
        .padding(32)
        .center_x(Fill)
        .center_y(Fill)
        .style(drop_overlay_backdrop_style),
    )
    .padding(24)
    .width(Fill)
    .height(Fill)
    .into()
}

pub fn incoming_approval_modal<'a>(
    app: &'a LierSyncApp,
    p: LierPalette,
) -> Option<Element<'a, Message>> {
    let offer = app.pending_incoming.first()?;
    let l = app.language;
    let tid = offer.transfer_id.clone();
    let tid_reject = offer.transfer_id.clone();
    let peer_accept_all = offer.from_peer.clone();
    let peer_reject_all = offer.from_peer.clone();
    let display_name = offer
        .rel_path
        .as_deref()
        .unwrap_or(offer.file_name.as_str());
    let trust_badge = if offer.peer_trusted {
        tr(l, "✓ Доверенное устройство", "✓ Trusted device")
    } else {
        tr(
            l,
            "⚠ Неизвестный отправитель (не в доверенных)",
            "⚠ Unknown sender (not in trusted list)",
        )
    };
    let trust_color = if offer.peer_trusted {
        p.accent_teal
    } else {
        p.warning
    };

    let dialog = container(
        column![
            row![
                icon(ICON_FILE, 20.0),
                text(format!(
                    "{} ({})",
                    tr(l, "Запрос на приём файла", "Incoming File Request"),
                    offer.medium
                ))
                .size(17),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(format!(
                "{}: {}",
                tr(l, "Отправитель", "From"),
                offer.from_peer
            ))
            .size(13)
            .color(p.accent_teal),
            text(trust_badge).size(12).color(trust_color),
            text(format!(
                "{display_name} ({})",
                format_bytes(offer.file_size, l)
            ))
            .size(14),
            if app.pending_incoming.len() > 1 {
                text(format!(
                    "{}: {}",
                    tr(l, "Ещё в ожидании", "More pending"),
                    app.pending_incoming.len() - 1
                ))
                .size(11)
                .color(p.text_muted)
            } else {
                text("").size(1)
            },
            row![
                button(text(tr(l, "Отклонить все", "Reject all")).size(12))
                    .on_press(Message::RespondIncomingTransferAll(peer_reject_all, false))
                    .style(crimson_btn_style),
                button(text(tr(l, "Отклонить", "Reject")).size(12))
                    .on_press(Message::RespondIncomingTransfer(tid_reject, false))
                    .style(secondary_btn_style),
                Space::new().width(Fill),
                button(text(tr(l, "Принять", "Accept")).size(12))
                    .on_press(Message::RespondIncomingTransfer(tid, true))
                    .style(secondary_btn_style),
                button(text(tr(l, "Принять все", "Accept all")).size(12))
                    .on_press(Message::RespondIncomingTransferAll(peer_accept_all, true))
                    .style(teal_btn_style),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(10),
    )
    .padding(20)
    .width(500)
    .style(surface_card_style);

    Some(
        container(dialog)
            .width(Fill)
            .height(Fill)
            .center_x(Fill)
            .center_y(Fill)
            .style(modal_backdrop_style)
            .into(),
    )
}

pub fn outgoing_confirm_modal<'a>(
    app: &'a LierSyncApp,
    p: LierPalette,
) -> Option<Element<'a, Message>> {
    if !app.outgoing_confirm_modal {
        return None;
    }
    let l = app.language;
    let total_bytes: u64 = app
        .send_queue
        .iter()
        .filter_map(|path| {
            std::fs::metadata(path)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len())
        })
        .sum();
    let size_note = if total_bytes > 0 {
        format!(" ({})", format_bytes(total_bytes, l))
    } else {
        String::new()
    };

    let dialog = container(
        column![
            row![
                icon(ICON_SEND, 20.0),
                text(tr(l, "Подтвердите отправку", "Confirm Outgoing Transfer")).size(17),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(format!(
                "{}: {}{size_note}",
                tr(l, "Элементов в очереди", "Queued items"),
                app.send_queue.len(),
            ))
            .size(13),
            text(format!(
                "{}: {}",
                tr(l, "Получатель", "Target"),
                app.active_recipient_label()
            ))
            .size(13)
            .color(p.accent_teal),
            text(tr(
                l,
                "Нажмите «Отправить» для начала передачи. Эту проверку можно отключить переключателем «Подтверждать перед отправкой».",
                "Click Send to start transferring. You can toggle this prompt via 'Confirm before sending'.",
            ))
            .size(11)
            .color(p.text_muted),
            row![
                Space::new().width(Fill),
                button(text(tr(l, "Отмена", "Cancel")).size(13))
                    .on_press(Message::ConfirmOutgoingSend(false))
                    .style(secondary_btn_style),
                button(text(tr(l, "Отправить", "Send now")).size(13))
                    .on_press(Message::ConfirmOutgoingSend(true))
                    .style(teal_btn_style),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(10),
    )
    .padding(20)
    .width(460)
    .style(surface_card_style);

    Some(
        container(dialog)
            .width(Fill)
            .height(Fill)
            .center_x(Fill)
            .center_y(Fill)
            .style(modal_backdrop_style)
            .into(),
    )
}

pub fn toast_stack<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let mut stack_col = column![].spacing(6).align_x(Alignment::End);
    for toast in &app.toasts {
        let accent = match toast.kind {
            ToastKind::Success | ToastKind::Info => p.accent_teal,
            ToastKind::Warning => p.warning,
            ToastKind::Error => p.accent_red,
        };
        let id = toast.id;
        stack_col = stack_col.push(
            container(
                row![
                    text(&toast.message).size(12).width(Fill),
                    button(icon(ICON_CLOSE, 12.0))
                        .on_press(Message::DismissToast(id))
                        .style(button::text),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .width(340)
            .style(move |theme| toast_card_style(theme, accent)),
        );
    }

    container(
        column![
            Space::new().height(Fill),
            row![Space::new().width(Fill), stack_col],
        ]
        .padding([0, 18]),
    )
    .padding(iced::Padding {
        top: 0.0,
        right: 0.0,
        bottom: 52.0,
        left: 0.0,
    })
    .width(Fill)
    .height(Fill)
    .into()
}

pub fn folder_sync_conflict_modal<'a>(
    app: &'a LierSyncApp,
    p: LierPalette,
) -> Option<Element<'a, Message>> {
    if !app.folder_sync_conflicts_modal {
        return None;
    }
    let result = app.folder_sync_result.as_ref()?;
    let l = app.language;

    let conflicts: Vec<_> = result
        .items
        .iter()
        .filter(|i| i.status == DiffStatus::Conflict)
        .collect();

    let mut list_col = column![].spacing(6);
    if conflicts.is_empty() {
        list_col = list_col.push(
            text(tr(l, "Конфликты отсутствуют.", "No conflicts remaining."))
                .size(12)
                .color(p.text_muted),
        );
    } else {
        for item in conflicts {
            let rel_l = item.rel_path.clone();
            let rel_r = item.rel_path.clone();
            let rel_b = item.rel_path.clone();
            let rel_s = item.rel_path.clone();

            let active_label = match item.action {
                SyncAction::CopyLeftToRight => tr(l, "Левый", "Keep Left"),
                SyncAction::CopyRightToLeft => tr(l, "Правый", "Keep Right"),
                SyncAction::KeepBoth => tr(l, "Оба (.sync-conflict)", "Keep Both"),
                _ => tr(l, "Пропуск", "Skip"),
            };

            list_col = list_col.push(
                container(
                    row![
                        column![
                            text(&item.rel_path).size(12),
                            text(format!(
                                "{}: {}",
                                tr(l, "Выбрано", "Selected"),
                                active_label
                            ))
                            .size(11)
                            .color(p.accent_teal),
                        ]
                        .spacing(2)
                        .width(Fill),
                        button(text(tr(l, "Левый", "Left")).size(11))
                            .on_press(Message::FolderSyncResolveConflict(
                                rel_l,
                                FolderSyncConflictChoice::KeepLeft,
                            ))
                            .style(if item.action == SyncAction::CopyLeftToRight {
                                teal_btn_style
                            } else {
                                secondary_btn_style
                            }),
                        button(text(tr(l, "Правый", "Right")).size(11))
                            .on_press(Message::FolderSyncResolveConflict(
                                rel_r,
                                FolderSyncConflictChoice::KeepRight,
                            ))
                            .style(if item.action == SyncAction::CopyRightToLeft {
                                teal_btn_style
                            } else {
                                secondary_btn_style
                            }),
                        button(text(tr(l, "Оба", "Both")).size(11))
                            .on_press(Message::FolderSyncResolveConflict(
                                rel_b,
                                FolderSyncConflictChoice::KeepBoth,
                            ))
                            .style(if item.action == SyncAction::KeepBoth {
                                teal_btn_style
                            } else {
                                secondary_btn_style
                            }),
                        button(text(tr(l, "Пропуск", "Skip")).size(11))
                            .on_press(Message::FolderSyncResolveConflict(
                                rel_s,
                                FolderSyncConflictChoice::Skip,
                            ))
                            .style(if item.action == SyncAction::Skip {
                                crimson_btn_style
                            } else {
                                secondary_btn_style
                            }),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([8, 10])
                .width(Fill)
                .style(elevated_card_style),
            );
        }
    }

    let dialog = container(
        column![
            row![
                icon(ICON_SYNC, 18.0),
                text(tr(l, "Разрешение конфликтов", "Resolve Sync Conflicts")).size(17),
                Space::new().width(Fill),
                button(icon(ICON_CLOSE, 14.0))
                    .on_press(Message::FolderSyncCloseConflictsModal)
                    .style(secondary_btn_style),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text(tr(l, "Применить ко всем:", "Apply to all:"))
                    .size(12)
                    .color(p.text_muted),
                button(text(tr(l, "Все левые", "All Left")).size(11))
                    .on_press(Message::FolderSyncResolveAllConflicts(
                        FolderSyncConflictChoice::KeepLeft,
                    ))
                    .style(secondary_btn_style),
                button(text(tr(l, "Все правые", "All Right")).size(11))
                    .on_press(Message::FolderSyncResolveAllConflicts(
                        FolderSyncConflictChoice::KeepRight,
                    ))
                    .style(secondary_btn_style),
                button(text(tr(l, "Сохранять оба", "Keep Both")).size(11))
                    .on_press(Message::FolderSyncResolveAllConflicts(
                        FolderSyncConflictChoice::KeepBoth,
                    ))
                    .style(secondary_btn_style),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            scrollable(list_col).height(260).width(Fill),
            row![
                Space::new().width(Fill),
                button(text(tr(l, "Готово", "Done")).size(13))
                    .on_press(Message::FolderSyncCloseConflictsModal)
                    .style(teal_btn_style),
            ],
        ]
        .spacing(12),
    )
    .padding(18)
    .width(640)
    .style(surface_card_style);

    Some(
        container(dialog)
            .width(Fill)
            .height(Fill)
            .center_x(Fill)
            .center_y(Fill)
            .style(modal_backdrop_style)
            .into(),
    )
}

pub fn folder_sync_delete_confirm_modal<'a>(
    app: &'a LierSyncApp,
    p: LierPalette,
) -> Option<Element<'a, Message>> {
    if !app.folder_sync_confirm_delete_modal {
        return None;
    }
    let result = app.folder_sync_result.as_ref()?;
    let counts = result.counts();
    let l = app.language;

    let dialog =
        container(
            column![
            row![
                icon(ICON_TRASH, 20.0),
                text(tr(l, "Подтвердите удаление файлов", "Confirm File Deletions")).size(17),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(format!(
                "{} {} {}",
                tr(l, "Эта операция безвозвратно удалит", "This sync will permanently delete"),
                counts.pending_deletes,
                tr(l, "файл(ов).", "file(s).")
            ))
            .size(13)
            .color(p.warning),
            text(tr(
                l,
                "Проверьте действия перед запуском или отмените, чтобы изменить их вручную.",
                "Review actions before continuing, or cancel to adjust per-file actions manually."
            ))
            .size(12)
            .color(p.text_muted),
            row![
                Space::new().width(Fill),
                button(text(tr(l, "Отмена", "Cancel")).size(13))
                    .on_press(Message::FolderSyncConfirmDeleteModal(false))
                    .style(secondary_btn_style),
                button(text(tr(l, "Удалить и синхронизировать", "Delete & Sync")).size(13))
                    .on_press(Message::FolderSyncConfirmDeleteModal(true))
                    .style(crimson_btn_style),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
            .spacing(12),
        )
        .padding(20)
        .width(460)
        .style(surface_card_style);

    Some(
        container(dialog)
            .width(Fill)
            .height(Fill)
            .center_x(Fill)
            .center_y(Fill)
            .style(modal_backdrop_style)
            .into(),
    )
}
