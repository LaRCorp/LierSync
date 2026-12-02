// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::assets::{ICON_FOLDER, ICON_PLUS, ICON_SEARCH, ICON_SYNC, ICON_TRASH, icon};
use crate::i18n::{ConflictChoice, DirChoice, conflict_choices, dir_choices, tr};
use crate::state::{LierSyncApp, Message};
use crate::theme::{
    LierPalette, crimson_btn_style, secondary_btn_style, surface_card_style, teal_btn_style,
};
use iced::widget::{checkbox, column, container, pick_list, row, scrollable, text, text_input};
use iced::{Alignment, Element, Fill};
use lier_sync_core::IGNORE_FILE_NAME;
use std::sync::atomic::Ordering;

pub fn view<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let l = app.language;
    let dir_opts = dir_choices(l);
    let conf_opts = conflict_choices(l);

    let add_bar = container(
        row![
            text("ID:").size(13).color(p.text_muted),
            text_input("default", &app.new_folder_id)
                .on_input(Message::NewFolderIdChanged)
                .width(95),
            text(tr(l, "Пир:", "Peer:")).size(13).color(p.text_muted),
            text_input("192.168.43.1:47789", &app.new_folder_remote)
                .on_input(Message::NewFolderRemoteChanged)
                .width(155),
            pick_list(
                dir_opts,
                Some(DirChoice(app.new_folder_direction, l)),
                |c| Message::NewFolderDirectionSelected(c.0),
            )
            .width(195),
            button_choose_folder(l),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(12)
    .width(Fill)
    .style(surface_card_style);

    let mut list_col = column![].spacing(8);
    if app.shared_folders.is_empty() {
        list_col = list_col.push(
            container(
                text(tr(
                    l,
                    "Общих папок пока нет. Укажите одинаковый ID папки, выберите направление и папку на диске.",
                    "No shared folders yet. Enter matching folder ID, pick direction, and choose a folder.",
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
                tr(l, "+ .liersyncignore", "+ .liersyncignore")
            };

            let mut card_col = column![
                row![
                    icon(ICON_FOLDER, 18.0),
                    column![
                        text(&folder.id).size(15),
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
                    iced::widget::button(
                        row![
                            icon(ICON_FOLDER, 14.0),
                            text(tr(l, "Открыть", "Open")).size(12)
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center)
                    )
                    .on_press(Message::OpenPath(folder.path.clone()))
                    .style(secondary_btn_style),
                    iced::widget::button(
                        row![
                            icon(ICON_SEARCH, 14.0),
                            text(tr(l, "Сравнить", "Compare")).size(12)
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center)
                    )
                    .on_press(Message::CompareFolder(i))
                    .style(secondary_btn_style),
                    iced::widget::button(
                        row![
                            icon(ICON_SYNC, 14.0),
                            text(tr(l, "Синхр.", "Sync")).size(12)
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center)
                    )
                    .on_press(Message::SyncFolder(i))
                    .style(teal_btn_style),
                    iced::widget::button(icon(ICON_TRASH, 14.0))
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
                    .width(180),
                    iced::widget::button(text(ignore_btn_label).size(11))
                        .on_press(Message::OpenOrCreateIgnoreFile(i))
                        .style(secondary_btn_style),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(6);

            if let Some(prev) = &folder.last_preview {
                let conflict_color = if prev.conflicts.is_empty() {
                    p.text_muted
                } else {
                    p.warning
                };
                card_col = card_col.push(
                    text(format!(
                        "{}: {} {} | {} {} | {} {}",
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
    iced::widget::button(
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
