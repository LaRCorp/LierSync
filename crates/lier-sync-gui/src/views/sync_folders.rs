// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::assets::{ICON_FOLDER, ICON_PLUS, ICON_SEARCH, ICON_SYNC, ICON_TRASH, icon};
use crate::i18n::{
    ConflictChoice, DirChoice, LegacyChoice, conflict_choices, dir_choices, legacy_choices, tr,
};
use crate::state::{LierSyncApp, Message, SyncFolderTargetMode, TargetContext};
use crate::theme::{
    LierPalette, crimson_btn_style, secondary_btn_style, surface_card_style, teal_btn_style,
};
use crate::views::target_picker::{
    ftp_endpoint_view, local_endpoint_view, mtp_endpoint_view, peer_endpoint_view,
};
use iced::widget::{
    Space, button, checkbox, column, container, pick_list, row, scrollable, text, text_input,
};
use iced::{Alignment, Element, Fill};
use lier_sync_core::{IGNORE_FILE_NAME, SyncDirection};
use std::sync::atomic::Ordering;

pub fn view<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let l = app.language;
    let dir_opts = dir_choices(l);
    let conf_opts = conflict_choices(l);
    let legacy_opts = legacy_choices(l);

    let mode_btn = |mode: SyncFolderTargetMode, label: &'a str| {
        button(text(label).size(12))
            .on_press(Message::NewFolderModeChanged(mode))
            .style(if app.new_folder_target_mode == mode {
                teal_btn_style
            } else {
                secondary_btn_style
            })
    };

    let endpoint_body: Element<'a, Message> = match app.new_folder_target_mode {
        SyncFolderTargetMode::Peer => peer_endpoint_view(
            app,
            p,
            TargetContext::NewSyncFolder,
            &app.new_folder_draft,
            true,
            false,
        ),
        SyncFolderTargetMode::Local => local_endpoint_view(
            app,
            p,
            TargetContext::NewSyncFolder,
            &app.new_folder_draft,
            "Целевая папка:",
            "Target folder:",
        ),
        SyncFolderTargetMode::Ftp => {
            ftp_endpoint_view(app, p, TargetContext::NewSyncFolder, &app.new_folder_draft)
        }
        SyncFolderTargetMode::Mtp => {
            mtp_endpoint_view(app, p, TargetContext::NewSyncFolder, &app.new_folder_draft)
        }
    };

    let mut add_col = column![
        row![
            text("ID:").size(12).color(p.text_muted),
            text_input("default", &app.new_folder_id)
                .on_input(Message::NewFolderIdChanged)
                .width(95),
            pick_list(
                dir_opts,
                Some(DirChoice(app.new_folder_direction, l)),
                |c| Message::NewFolderDirectionSelected(c.0),
            )
            .width(185),
            pick_list(
                conf_opts,
                Some(ConflictChoice(app.new_folder_conflict_policy, l)),
                |c| Message::NewFolderConflictPolicySelected(c.0),
            )
            .width(165),
            pick_list(
                legacy_opts,
                Some(LegacyChoice(app.new_folder_legacy_policy, l)),
                |c| Message::NewFolderLegacyPolicySelected(c.0),
            )
            .width(175),
            Space::new().width(Fill),
            button_choose_folder(l),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            text(tr(l, "Способ подключения:", "Connection mode:"))
                .size(12)
                .color(p.text_muted),
            mode_btn(SyncFolderTargetMode::Peer, tr(l, "Пир (P2P)", "Peer (P2P)")),
            mode_btn(
                SyncFolderTargetMode::Local,
                tr(l, "Локальная папка", "Local Folder")
            ),
            mode_btn(SyncFolderTargetMode::Ftp, "FTP"),
            mode_btn(
                SyncFolderTargetMode::Mtp,
                tr(l, "Телефон USB (MTP)", "USB Phone (MTP)")
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        endpoint_body,
    ]
    .spacing(8);

    if app.new_folder_direction != SyncDirection::Bidirectional {
        add_col = add_col.push(
            text(app.new_folder_legacy_policy.description(l))
                .size(11)
                .color(p.text_muted),
        );
    }

    let add_bar = container(add_col)
        .padding(12)
        .width(Fill)
        .style(surface_card_style);

    let mut list_col = column![].spacing(8);
    if app.shared_folders.is_empty() {
        list_col = list_col.push(
            container(
                text(tr(
                    l,
                    "Общих папок пока нет. Выберите способ подключения (Пир P2P, Локальная папка, FTP или USB MTP), направление и локальную папку.",
                    "No shared folders yet. Pick a connection mode (Peer P2P, Local Folder, FTP, or USB MTP), direction, and choose a local folder.",
                ))
                .size(13)
                .color(p.text_muted),
            )
            .padding(12)
            .width(Fill)
            .style(surface_card_style),
        );
    } else {
        for (i, folder) in app.shared_folders.iter().enumerate() {
            let auto_on = folder.auto_sync.load(Ordering::Relaxed);
            let ignore_exists = folder.path.join(IGNORE_FILE_NAME).exists();
            let ignore_btn_label = if ignore_exists {
                ".liersyncignore"
            } else {
                "+ .liersyncignore"
            };
            let target_badge = format!(
                "[{}] {}",
                folder.target.mode_label(l),
                folder.target.summary_label()
            );

            let mut card_col = column![
                row![
                    icon(ICON_FOLDER, 18.0),
                    column![
                        row![
                            text(&folder.id).size(15),
                            text(target_badge).size(11).color(p.accent_teal),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                        text(folder.path.display().to_string())
                            .size(12)
                            .color(p.text_muted),
                        text(&folder.status).size(12).color(p.accent_teal),
                    ]
                    .spacing(2)
                    .width(Fill),
                    pick_list(dir_opts, Some(DirChoice(folder.direction, l)), move |c| {
                        Message::ChangeFolderDirection(i, c.0)
                    })
                    .width(165),
                    checkbox(auto_on)
                        .label(tr(l, "Авто", "Auto"))
                        .on_toggle(move |v| Message::ToggleFolderAuto(i, v)),
                    button(
                        row![
                            icon(ICON_FOLDER, 14.0),
                            text(tr(l, "Открыть", "Open")).size(12)
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center)
                    )
                    .on_press(Message::OpenPath(folder.path.clone()))
                    .style(secondary_btn_style),
                    button(
                        row![
                            icon(ICON_SEARCH, 14.0),
                            text(tr(l, "Сравнить", "Compare")).size(12)
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center)
                    )
                    .on_press(Message::CompareFolder(i))
                    .style(secondary_btn_style),
                    button(
                        row![
                            icon(ICON_SYNC, 14.0),
                            text(tr(l, "Синхр.", "Sync")).size(12)
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center)
                    )
                    .on_press(Message::SyncFolder(i))
                    .style(teal_btn_style),
                    button(icon(ICON_TRASH, 14.0))
                        .on_press(Message::RemoveFolder(i))
                        .style(crimson_btn_style),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                row![
                    text(tr(l, "Конфликты:", "Conflicts:"))
                        .size(12)
                        .color(p.text_muted),
                    pick_list(
                        conf_opts,
                        Some(ConflictChoice(folder.conflict_policy, l)),
                        move |c| Message::ChangeFolderConflictPolicy(i, c.0),
                    )
                    .width(170),
                    text(tr(l, "Старые файлы:", "Old/extra files:"))
                        .size(12)
                        .color(p.text_muted),
                    pick_list(
                        legacy_opts,
                        Some(LegacyChoice(folder.legacy_policy, l)),
                        move |c| Message::ChangeFolderLegacyPolicy(i, c.0),
                    )
                    .width(175),
                    button(text(ignore_btn_label).size(11))
                        .on_press(Message::OpenOrCreateIgnoreFile(i))
                        .style(secondary_btn_style),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(6);

            if folder.direction != SyncDirection::Bidirectional {
                card_col = card_col.push(
                    text(folder.legacy_policy.description(l))
                        .size(11)
                        .color(p.text_muted),
                );
            }

            if let Some(prev) = &folder.last_preview {
                let conflict_color =
                    if prev.conflicts.is_empty() && folder.legacy_preview_count == 0 {
                        p.text_muted
                    } else {
                        p.warning
                    };
                let legacy_hint = if folder.legacy_preview_count > 0 {
                    format!(
                        " | {} {}",
                        tr(l, "старые/лишние", "extra/old"),
                        folder.legacy_preview_count
                    )
                } else {
                    String::new()
                };
                card_col = card_col.push(
                    text(format!(
                        "{}: {} {} | {} {} | {} {}{legacy_hint}",
                        tr(l, "Сравнение", "Diff"),
                        tr(l, "скачать", "download"),
                        prev.to_download.len(),
                        tr(l, "отдать", "upload"),
                        prev.to_upload.len(),
                        tr(l, "конфликты", "conflicts"),
                        prev.conflicts.len()
                    ))
                    .size(12)
                    .color(conflict_color),
                );
            }

            list_col = list_col.push(
                container(card_col)
                    .padding(12)
                    .width(Fill)
                    .style(surface_card_style),
            );
        }
    }

    column![add_bar, scrollable(list_col).height(Fill)]
        .spacing(10)
        .height(Fill)
        .into()
}

fn button_choose_folder<'a>(l: lier_sync_core::AppLanguage) -> Element<'a, Message> {
    button(
        row![
            icon(ICON_PLUS, 14.0),
            text(tr(l, "Выбрать папку", "Choose folder")).size(12)
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .on_press(Message::PickSyncFolder)
    .style(teal_btn_style)
    .into()
}
