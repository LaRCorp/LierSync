// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::assets::{
    ICON_ARROW_DOWN, ICON_ARROW_UP, ICON_CLOSE, ICON_COPY, ICON_FOLDER, ICON_SEARCH, ICON_SYNC,
    ICON_TRASH, icon,
};
use crate::format::format_bytes;
use crate::i18n::tr;
use crate::state::{
    FolderSyncBatchOp, FolderSyncCategory, FolderSyncFilter, FolderSyncTargetMode, LierSyncApp,
    Message, extract_folder_and_ext_options, filtered_folder_sync_items, item_matches_category,
};
use crate::theme::{
    LierPalette, crimson_btn_style, elevated_card_style, secondary_btn_style, surface_card_style,
    teal_btn_style,
};
use chrono::{DateTime, Local};
use iced::widget::{
    Space, button, checkbox, column, container, pick_list, progress_bar, row, scrollable, text,
    text_input,
};
use iced::{Alignment, Background, Border, Color, Element, Fill, FillPortion, Theme};
use lier_sync_core::{
    AppLanguage, ComparisonItem, DiffStatus, FolderFileInfo, SyncAction, SyncPreset,
};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FilterChoice(FolderSyncFilter, AppLanguage);

impl fmt::Display for FilterChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.label(self.1))
    }
}

fn filter_choices(lang: AppLanguage) -> [FilterChoice; 14] {
    [
        FilterChoice(FolderSyncFilter::All, lang),
        FilterChoice(FolderSyncFilter::Actionable, lang),
        FilterChoice(FolderSyncFilter::PushRight, lang),
        FilterChoice(FolderSyncFilter::PullLeft, lang),
        FilterChoice(FolderSyncFilter::Moved, lang),
        FilterChoice(FolderSyncFilter::OnlyLeft, lang),
        FilterChoice(FolderSyncFilter::OnlyRight, lang),
        FilterChoice(FolderSyncFilter::Different, lang),
        FilterChoice(FolderSyncFilter::NewerLeft, lang),
        FilterChoice(FolderSyncFilter::NewerRight, lang),
        FilterChoice(FolderSyncFilter::Conflicts, lang),
        FilterChoice(FolderSyncFilter::Deletes, lang),
        FilterChoice(FolderSyncFilter::Skipped, lang),
        FilterChoice(FolderSyncFilter::Identical, lang),
    ]
}

fn selected_row_card_style(theme: &Theme) -> container::Style {
    let p = LierPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(p.bg_hover)),
        border: Border {
            color: p.accent_teal,
            width: 1.5,
            radius: 7.0.into(),
        },
        ..container::Style::default()
    }
}

fn row_select_btn_style(theme: &Theme, status: button::Status) -> button::Style {
    let p = LierPalette::from_theme(theme);
    let bg = match status {
        button::Status::Hovered => p.bg_hover,
        _ => Color::TRANSPARENT,
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: p.text_main,
        border: Border::default(),
        ..button::Style::default()
    }
}

fn format_mtime(epoch_secs: i64) -> String {
    DateTime::from_timestamp(epoch_secs, 0)
        .map(|dt| {
            dt.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "-".to_string())
}

fn status_accent(status: DiffStatus, action: SyncAction, p: LierPalette) -> Color {
    if action == SyncAction::Skip
        && status != DiffStatus::Identical
        && status != DiffStatus::Conflict
    {
        return p.text_muted;
    }
    match status {
        DiffStatus::Identical => {
            if p.is_dark {
                Color::from_rgb(0.32, 0.80, 0.50)
            } else {
                Color::from_rgb(0.08, 0.55, 0.28)
            }
        }
        DiffStatus::OnlyLeft => {
            if p.is_dark {
                Color::from_rgb(0.38, 0.68, 0.98)
            } else {
                Color::from_rgb(0.10, 0.44, 0.82)
            }
        }
        DiffStatus::OnlyRight | DiffStatus::Different => p.warning,
        DiffStatus::Conflict => {
            if p.is_dark {
                Color::from_rgb(0.95, 0.36, 0.36)
            } else {
                Color::from_rgb(0.76, 0.14, 0.14)
            }
        }
        DiffStatus::Moved => p.accent_teal,
    }
}

fn action_badge_text(item: &ComparisonItem, lang: AppLanguage) -> String {
    match (item.status, item.action) {
        (_, SyncAction::CopyLeftToRight) => format!("-> {}", tr(lang, "Вправо", "To Right")),
        (_, SyncAction::CopyRightToLeft) => format!("<- {}", tr(lang, "Влево", "To Left")),
        (_, SyncAction::DeleteLeft) => format!("X {}", tr(lang, "Удал. Л", "Del L")),
        (_, SyncAction::DeleteRight) => format!("X {}", tr(lang, "Удал. П", "Del R")),
        (_, SyncAction::MoveRight) => format!("=> {}", tr(lang, "Перенести", "Move R")),
        (_, SyncAction::KeepBoth) => format!("!= {}", tr(lang, "Оба", "Both")),
        (DiffStatus::Identical, SyncAction::Skip) => format!("= {}", tr(lang, "Равны", "Equal")),
        (DiffStatus::Conflict, SyncAction::Skip) => {
            format!("! {}", tr(lang, "Конфликт", "Conflict"))
        }
        (_, SyncAction::Skip) => format!("— {}", tr(lang, "Пропуск", "Skip")),
        (_, SyncAction::KeepNewer) => format!("<> {}", tr(lang, "Новее", "Newer")),
    }
}

fn action_badge_btn_style(accent: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let p = LierPalette::from_theme(theme);
        let bg = match status {
            button::Status::Hovered => p.bg_hover,
            _ => p.bg_elevated,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: accent,
            border: Border {
                width: 1.0,
                color: accent,
                radius: 5.0.into(),
            },
            ..button::Style::default()
        }
    }
}

fn render_side_cell<'a>(
    info: Option<&'a FolderFileInfo>,
    rel_path: &'a str,
    side_accent: Color,
    p: LierPalette,
    lang: AppLanguage,
) -> Element<'a, Message> {
    match info {
        Some(file) => column![
            text(rel_path).size(12).color(side_accent),
            text(format!(
                "{}  •  {}",
                format_bytes(file.size, lang),
                format_mtime(file.mtime)
            ))
            .size(11)
            .color(p.text_muted),
        ]
        .spacing(2)
        .width(FillPortion(5))
        .into(),
        None => column![
            text("—").size(12).color(p.text_muted),
            text(tr(lang, "Отсутствует", "Missing"))
                .size(11)
                .color(p.text_muted),
        ]
        .spacing(2)
        .width(FillPortion(5))
        .into(),
    }
}

pub fn view<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let l = app.language;
    let busy = app.folder_sync_comparing || app.folder_sync_running;

    // 1. Folder selection & mode card
    let left_row = row![
        text(tr(l, "Левая папка:", "Left folder:"))
            .size(12)
            .color(p.text_muted)
            .width(105),
        text_input(
            tr(
                l,
                "Выберите или вставьте путь...",
                "Select or paste path..."
            ),
            &app.folder_sync_left,
        )
        .on_input(Message::FolderSyncLeftChanged)
        .width(Fill),
        button(
            row![
                icon(ICON_FOLDER, 14.0),
                text(tr(l, "Обзор", "Browse")).size(12)
            ]
            .spacing(5)
            .align_y(Alignment::Center)
        )
        .on_press_maybe((!busy).then_some(Message::PickFolderSyncLeft))
        .style(secondary_btn_style),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let local_mode_btn = button(text(tr(l, "Локальная папка", "Local Folder")).size(12))
        .on_press_maybe((!busy).then_some(Message::FolderSyncTargetModeChanged(
            FolderSyncTargetMode::Local,
        )))
        .style(
            if app.folder_sync_target_mode == FolderSyncTargetMode::Local {
                teal_btn_style
            } else {
                secondary_btn_style
            },
        );

    let remote_mode_btn = button(text(tr(l, "Пир (P2P)", "Peer (P2P)")).size(12))
        .on_press_maybe((!busy).then_some(Message::FolderSyncTargetModeChanged(
            FolderSyncTargetMode::Remote,
        )))
        .style(
            if app.folder_sync_target_mode == FolderSyncTargetMode::Remote {
                teal_btn_style
            } else {
                secondary_btn_style
            },
        );

    let ftp_mode_btn = button(text("FTP").size(12))
        .on_press_maybe((!busy).then_some(Message::FolderSyncTargetModeChanged(
            FolderSyncTargetMode::Ftp,
        )))
        .style(
            if app.folder_sync_target_mode == FolderSyncTargetMode::Ftp {
                teal_btn_style
            } else {
                secondary_btn_style
            },
        );

    let mtp_mode_btn = button(text(tr(l, "Телефон USB (MTP)", "USB Phone (MTP)")).size(12))
        .on_press_maybe((!busy).then_some(Message::FolderSyncTargetModeChanged(
            FolderSyncTargetMode::Mtp,
        )))
        .style(
            if app.folder_sync_target_mode == FolderSyncTargetMode::Mtp {
                teal_btn_style
            } else {
                secondary_btn_style
            },
        );

    let right_row: Element<'a, Message> = match app.folder_sync_target_mode {
        FolderSyncTargetMode::Local => row![
            text(tr(l, "Правая папка:", "Right folder:"))
                .size(12)
                .color(p.text_muted)
                .width(105),
            text_input(
                tr(
                    l,
                    "Выберите или вставьте путь...",
                    "Select or paste path..."
                ),
                &app.folder_sync_right_local,
            )
            .on_input(Message::FolderSyncRightLocalChanged)
            .width(Fill),
            button(
                row![
                    icon(ICON_FOLDER, 14.0),
                    text(tr(l, "Обзор", "Browse")).size(12)
                ]
                .spacing(5)
                .align_y(Alignment::Center)
            )
            .on_press_maybe((!busy).then_some(Message::PickFolderSyncRightLocal))
            .style(secondary_btn_style),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into(),
        FolderSyncTargetMode::Remote => {
            let target_hint = if !app.manual_addr.trim().is_empty() {
                app.manual_addr.trim().to_string()
            } else if let Some(idx) = app.selected_peer_idx {
                app.peers
                    .get(idx)
                    .map(|peer| format!("{} ({})", peer.device_name, peer.addr))
                    .unwrap_or_else(|| tr(l, "Пир не выбран", "No peer selected").to_string())
            } else {
                tr(
                    l,
                    "Выберите пир или введите адрес вверху",
                    "Select a peer or enter address above",
                )
                .to_string()
            };

            row![
                text(tr(l, "Путь на пире:", "Remote folder:"))
                    .size(12)
                    .color(p.text_muted)
                    .width(105),
                text_input(
                    tr(
                        l,
                        "ID общей папки или абсолютный путь на пире...",
                        "Shared folder ID or remote path...",
                    ),
                    &app.folder_sync_remote_path,
                )
                .on_input(Message::FolderSyncRemotePathChanged)
                .width(Fill),
                container(text(target_hint).size(11).color(p.accent_teal),)
                    .padding([5, 10])
                    .style(elevated_card_style),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        }
        FolderSyncTargetMode::Ftp => {
            let ftp_running = app.ftp_server_handle.is_some();
            column![
                row![
                    text("FTP:").size(12).color(p.text_muted).width(105),
                    text_input("192.168.43.1", &app.folder_sync_ftp_host)
                        .on_input(Message::FolderSyncFtpHostChanged)
                        .width(170),
                    text_input("2121", &app.folder_sync_ftp_port)
                        .on_input(Message::FolderSyncFtpPortChanged)
                        .width(68),
                    text_input(tr(l, "Логин", "User"), &app.folder_sync_ftp_user)
                        .on_input(Message::FolderSyncFtpUserChanged)
                        .width(115),
                    text_input(tr(l, "Пароль", "Password"), &app.folder_sync_ftp_pass)
                        .secure(true)
                        .on_input(Message::FolderSyncFtpPassChanged)
                        .width(115),
                    text_input(
                        tr(l, "Путь (/Download)", "Path (/Download)"),
                        &app.folder_sync_ftp_path
                    )
                    .on_input(Message::FolderSyncFtpPathChanged)
                    .width(Fill),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                row![
                    text(tr(l, "Свой FTP на этом ПК:", "This PC FTP server:",))
                        .size(11)
                        .color(p.text_muted)
                        .width(135),
                    button(
                        text(if ftp_running {
                            tr(l, "Остановить FTP-сервер", "Stop FTP server")
                        } else {
                            tr(l, "Запустить FTP-сервер", "Start FTP server")
                        })
                        .size(11)
                    )
                    .on_press_maybe((!busy).then_some(Message::FtpServerToggleStart))
                    .style(if ftp_running {
                        crimson_btn_style
                    } else {
                        secondary_btn_style
                    }),
                    if ftp_running && !app.ftp_server_url.is_empty() {
                        Element::from(
                            row![
                                text(&app.ftp_server_url).size(11).color(p.accent_teal),
                                button(icon(ICON_COPY, 12.0))
                                    .on_press(Message::CopyFtpServerUrl)
                                    .style(secondary_btn_style),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        )
                    } else {
                        Element::from(
                            text(tr(
                                l,
                                "Настройки папки и пароля сервера — во вкладке Настройки",
                                "Configure server root & auth in Settings",
                            ))
                            .size(11)
                            .color(p.text_muted),
                        )
                    },
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(6)
            .into()
        }
        FolderSyncTargetMode::Mtp => {
            #[derive(Debug, Clone, PartialEq, Eq)]
            struct MtpChoice {
                idx: usize,
                label: String,
            }
            impl fmt::Display for MtpChoice {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str(&self.label)
                }
            }
            let mtp_opts: Vec<MtpChoice> = app
                .folder_sync_mtp_devices
                .iter()
                .enumerate()
                .map(|(idx, d)| MtpChoice {
                    idx,
                    label: d.display_label(),
                })
                .collect();
            let selected_mtp = app
                .folder_sync_mtp_selected_idx
                .and_then(|idx| mtp_opts.get(idx).cloned());

            row![
                text(tr(l, "Устройство MTP:", "MTP Device:"))
                    .size(12)
                    .color(p.text_muted)
                    .width(105),
                pick_list(mtp_opts, selected_mtp, |c| {
                    Message::FolderSyncMtpSelectDevice(c.idx)
                })
                .placeholder(tr(
                    l,
                    "Подключите телефон по USB...",
                    "Connect USB phone..."
                ))
                .width(230),
                button(
                    row![
                        icon(ICON_SYNC, 13.0),
                        text(tr(l, "Обновить USB", "Refresh USB")).size(12)
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center)
                )
                .on_press_maybe((!busy).then_some(Message::FolderSyncMtpRefresh))
                .style(secondary_btn_style),
                text_input(
                    tr(
                        l,
                        "Путь на устройстве (напр. Download/Sync)...",
                        "Device subpath (e.g. Internal shared storage/Download)...",
                    ),
                    &app.folder_sync_mtp_path,
                )
                .on_input(Message::FolderSyncMtpPathChanged)
                .width(Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        }
    };

    let options_row = row![
        text(tr(l, "Режим цели:", "Target mode:"))
            .size(12)
            .color(p.text_muted),
        local_mode_btn,
        remote_mode_btn,
        ftp_mode_btn,
        mtp_mode_btn,
        Space::new().width(10),
        checkbox(app.folder_sync_compute_hash)
            .label(tr(l, "Точное сравнение (SHA-256)", "Exact SHA-256"))
            .on_toggle(Message::FolderSyncToggleHash),
        Space::new().width(Fill),
        button(
            row![
                icon(ICON_SEARCH, 14.0),
                text(if app.folder_sync_comparing {
                    tr(l, "Сканирование...", "Comparing...")
                } else {
                    tr(l, "Сравнить", "Compare")
                })
                .size(13)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        )
        .on_press_maybe((!busy).then_some(Message::FolderSyncCompare))
        .style(teal_btn_style),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let config_card = container(column![left_row, right_row, options_row].spacing(8))
        .padding(12)
        .width(Fill)
        .style(surface_card_style);

    // 2. Presets, Conflict resolution button, Filter & Search toolbar
    let preset_two_way = button(text(tr(l, "Двусторонняя", "Two-way")).size(12))
        .on_press_maybe((!busy).then_some(Message::FolderSyncApplyPreset(SyncPreset::TwoWay)))
        .style(if app.folder_sync_preset == SyncPreset::TwoWay {
            teal_btn_style
        } else {
            secondary_btn_style
        });

    let preset_mirror_r = button(
        row![
            icon(ICON_ARROW_UP, 12.0),
            text(tr(l, "Только вправо (Зеркало)", "Mirror L -> R")).size(12)
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .on_press_maybe((!busy).then_some(Message::FolderSyncApplyPreset(
        SyncPreset::MirrorLeftToRight,
    )))
    .style(if app.folder_sync_preset == SyncPreset::MirrorLeftToRight {
        teal_btn_style
    } else {
        secondary_btn_style
    });

    let preset_mirror_l = button(
        row![
            icon(ICON_ARROW_DOWN, 12.0),
            text(tr(l, "Только влево (Зеркало)", "Mirror R -> L")).size(12)
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .on_press_maybe((!busy).then_some(Message::FolderSyncApplyPreset(
        SyncPreset::MirrorRightToLeft,
    )))
    .style(if app.folder_sync_preset == SyncPreset::MirrorRightToLeft {
        teal_btn_style
    } else {
        secondary_btn_style
    });

    let counts = app
        .folder_sync_result
        .as_ref()
        .map(|r| r.counts())
        .unwrap_or_default();

    let mut preset_row = row![preset_two_way, preset_mirror_r, preset_mirror_l]
        .spacing(6)
        .align_y(Alignment::Center);

    if counts.conflicts > 0 {
        preset_row = preset_row.push(
            button(
                text(format!(
                    "{} ({})",
                    tr(l, "Разрешить конфликты", "Resolve Conflicts"),
                    counts.conflicts
                ))
                .size(12),
            )
            .on_press_maybe((!busy).then_some(Message::FolderSyncOpenConflictsModal))
            .style(crimson_btn_style),
        );
    }

    let has_any_filter = app.folder_sync_filter != FolderSyncFilter::All
        || !app.folder_sync_dir_filter.is_empty()
        || !app.folder_sync_ext_filter.is_empty()
        || !app.folder_sync_search.is_empty();
    preset_row = preset_row.push(Space::new().width(Fill));
    if has_any_filter {
        preset_row = preset_row.push(
            button(text(tr(l, "Сбросить фильтры", "Reset filters")).size(11))
                .on_press(Message::FolderSyncClearFilters)
                .style(secondary_btn_style),
        );
    }

    let (dir_opts_raw, ext_opts_raw) = app
        .folder_sync_result
        .as_ref()
        .map(|r| extract_folder_and_ext_options(&r.items))
        .unwrap_or_default();

    let all_dirs_label = tr(l, "Все папки", "All folders").to_string();
    let mut dir_choices = Vec::with_capacity(dir_opts_raw.len() + 1);
    dir_choices.push(all_dirs_label.clone());
    dir_choices.extend(dir_opts_raw);
    let selected_dir_label = if app.folder_sync_dir_filter.is_empty() {
        all_dirs_label.clone()
    } else {
        app.folder_sync_dir_filter.clone()
    };

    let all_exts_label = tr(l, "Все форматы", "All types").to_string();
    let mut ext_choices = Vec::with_capacity(ext_opts_raw.len() + 1);
    ext_choices.push(all_exts_label.clone());
    ext_choices.extend(ext_opts_raw);
    let selected_ext_label = if app.folder_sync_ext_filter.is_empty() {
        all_exts_label.clone()
    } else {
        app.folder_sync_ext_filter.clone()
    };

    let filter_opts = filter_choices(l);
    let filter_row = row![
        pick_list(
            filter_opts,
            Some(FilterChoice(app.folder_sync_filter, l)),
            |c| Message::FolderSyncFilterChanged(c.0),
        )
        .width(175),
        pick_list(dir_choices, Some(selected_dir_label), move |s| {
            if s == all_dirs_label {
                Message::FolderSyncDirFilterChanged(String::new())
            } else {
                Message::FolderSyncDirFilterChanged(s)
            }
        })
        .width(165),
        pick_list(ext_choices, Some(selected_ext_label), move |s| {
            if s == all_exts_label {
                Message::FolderSyncExtFilterChanged(String::new())
            } else {
                Message::FolderSyncExtFilterChanged(s)
            }
        })
        .width(120),
        text_input(
            tr(
                l,
                "Поиск (!слово исключить)...",
                "Search (!word exclude)..."
            ),
            &app.folder_sync_search,
        )
        .on_input(Message::FolderSyncSearchChanged)
        .width(Fill),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let toolbar_card = container(column![preset_row, filter_row].spacing(6))
        .padding([8, 12])
        .width(Fill)
        .style(surface_card_style);

    // 3. Diff summary + Category checkboxes + Batch bar + Comparison grid
    let list_section: Element<'a, Message> = if let Some(ref res) = app.folder_sync_result {
        let filtered = filtered_folder_sync_items(
            &res.items,
            app.folder_sync_filter,
            &app.folder_sync_dir_filter,
            &app.folder_sync_ext_filter,
            &app.folder_sync_search,
        );

        let stats_bar = row![
            text(format!("{}: {}", tr(l, "Всего", "Total"), res.items.len()))
                .size(12)
                .color(p.text_main),
            text(format!(
                "{}: {}",
                tr(l, "Показано", "Shown"),
                filtered.len()
            ))
            .size(12)
            .color(p.accent_teal),
            text(format!(
                "{}: {}",
                tr(l, "Равных", "Identical"),
                counts.identical
            ))
            .size(12)
            .color(status_accent(DiffStatus::Identical, SyncAction::Skip, p)),
            text(format!(
                "{}: {}",
                tr(l, "Конфл.", "Conflicts"),
                counts.conflicts
            ))
            .size(12)
            .color(status_accent(DiffStatus::Conflict, SyncAction::Skip, p)),
            Space::new().width(Fill),
            text(format!(
                "{}: {}",
                tr(l, "К отправке/выполнению", "Active actions"),
                counts.actionable
            ))
            .size(12)
            .color(p.accent_teal),
            if counts.pending_deletes > 0 {
                text(format!(
                    "  •  {}: {}",
                    tr(l, "Удалений", "Deletes"),
                    counts.pending_deletes
                ))
                .size(12)
                .color(status_accent(DiffStatus::Conflict, SyncAction::Skip, p))
            } else {
                text("").size(1)
            }
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        // Quick Category Checkboxes: uncheck a category to pause its transfers while other categories keep syncing!
        let mut cat_checks = row![
            text(tr(l, "Галочки групп:", "Group toggles:"))
                .size(11)
                .color(p.text_muted),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let categories = [
            (
                FolderSyncCategory::OnlyLeft,
                tr(l, "Новые слева →", "Only L →"),
            ),
            (
                FolderSyncCategory::OnlyRight,
                tr(l, "Новые справа ←", "Only R ←"),
            ),
            (
                FolderSyncCategory::NewerLeft,
                tr(l, "Новее слева →", "Newer L →"),
            ),
            (
                FolderSyncCategory::NewerRight,
                tr(l, "Новее справа ←", "Newer R ←"),
            ),
            (FolderSyncCategory::Moved, tr(l, "Перенос =>", "Moved =>")),
            (
                FolderSyncCategory::Conflicts,
                tr(l, "Конфликты", "Conflicts"),
            ),
            (FolderSyncCategory::Deletes, tr(l, "Удаления", "Deletes")),
        ];
        for (cat, label) in categories {
            let total_in_cat = res
                .items
                .iter()
                .filter(|it| item_matches_category(it, cat))
                .count();
            if total_in_cat > 0 {
                let active_in_cat = res
                    .items
                    .iter()
                    .filter(|it| item_matches_category(it, cat) && it.action != SyncAction::Skip)
                    .count();
                let checked = active_in_cat > 0;
                cat_checks = cat_checks.push(
                    checkbox(checked)
                        .label(format!("{label} ({active_in_cat}/{total_in_cat})"))
                        .size(14.0)
                        .text_size(11.0)
                        .on_toggle_maybe(
                            (!busy).then_some(move |v| Message::FolderSyncToggleCategory(cat, v)),
                        ),
                );
            }
        }

        // Batch bar: Master filtered toggle checkbox + multi-select + mass action buttons
        let filtered_total = filtered.len();
        let filtered_active = filtered
            .iter()
            .filter(|i| i.action != SyncAction::Skip)
            .count();
        let filtered_master_checked = filtered_total > 0 && filtered_active > 0;
        let sel_count = app.folder_sync_selected.len();
        let target_count = if sel_count > 0 {
            sel_count
        } else {
            filtered_total
        };
        let target_tag = if sel_count > 0 {
            format!("{} ({sel_count})", tr(l, "выделен.", "selected"))
        } else {
            format!("{} ({filtered_total})", tr(l, "показан.", "filtered"))
        };

        let mut batch_bar = row![
            checkbox(filtered_master_checked)
                .label(format!(
                    "{} ({filtered_active}/{filtered_total})",
                    tr(l, "Передавать по фильтру", "Include filtered")
                ))
                .size(14.0)
                .text_size(11.0)
                .on_toggle_maybe(
                    (!busy && filtered_total > 0)
                        .then_some(|v| { Message::FolderSyncToggleFilteredEnabled(v) })
                ),
            button(
                text(if sel_count > 0 {
                    format!("{} ({sel_count})", tr(l, "Снять выд.", "Clear sel."))
                } else {
                    tr(l, "Выделить фильтр", "Select filtered").to_string()
                })
                .size(11),
            )
            .on_press_maybe(
                (!busy && filtered_total > 0)
                    .then_some(Message::FolderSyncSelectAllFiltered(sel_count == 0))
            )
            .padding([3, 7])
            .style(secondary_btn_style),
            Space::new().width(Fill),
            text(format!("{}:", target_tag))
                .size(11)
                .color(p.text_muted),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let batch_can_run = !busy && target_count > 0;
        batch_bar = batch_bar
            .push(
                button(text(tr(l, "→ Вправо", "→ Right")).size(11))
                    .on_press_maybe(batch_can_run.then_some(Message::FolderSyncBatchAction(
                        FolderSyncBatchOp::CopyLeftToRight,
                    )))
                    .padding([3, 7])
                    .style(secondary_btn_style),
            )
            .push(
                button(text(tr(l, "← Влево", "← Left")).size(11))
                    .on_press_maybe(batch_can_run.then_some(Message::FolderSyncBatchAction(
                        FolderSyncBatchOp::CopyRightToLeft,
                    )))
                    .padding([3, 7])
                    .style(secondary_btn_style),
            )
            .push(
                button(text(tr(l, "=> Перенос", "=> Move")).size(11))
                    .on_press_maybe(
                        batch_can_run.then_some(Message::FolderSyncBatchAction(
                            FolderSyncBatchOp::MoveRight,
                        )),
                    )
                    .padding([3, 7])
                    .style(secondary_btn_style),
            )
            .push(
                button(text(tr(l, "!= Оба", "!= Both")).size(11))
                    .on_press_maybe(
                        batch_can_run
                            .then_some(Message::FolderSyncBatchAction(FolderSyncBatchOp::KeepBoth)),
                    )
                    .padding([3, 7])
                    .style(secondary_btn_style),
            )
            .push(
                button(text(tr(l, "× Пропуск", "× Skip")).size(11))
                    .on_press_maybe(
                        batch_can_run
                            .then_some(Message::FolderSyncBatchAction(FolderSyncBatchOp::Skip)),
                    )
                    .padding([3, 7])
                    .style(secondary_btn_style),
            )
            .push(
                button(text(tr(l, "🗑 Удал. Л", "🗑 Del L")).size(11))
                    .on_press_maybe(batch_can_run.then_some(Message::FolderSyncBatchAction(
                        FolderSyncBatchOp::DeleteLeft,
                    )))
                    .padding([3, 7])
                    .style(crimson_btn_style),
            )
            .push(
                button(text(tr(l, "🗑 Удал. П", "🗑 Del R")).size(11))
                    .on_press_maybe(batch_can_run.then_some(Message::FolderSyncBatchAction(
                        FolderSyncBatchOp::DeleteRight,
                    )))
                    .padding([3, 7])
                    .style(crimson_btn_style),
            )
            .push(
                button(text(tr(l, "↺ Пресет", "↺ Preset")).size(11))
                    .on_press_maybe(batch_can_run.then_some(Message::FolderSyncBatchAction(
                        FolderSyncBatchOp::RestorePreset,
                    )))
                    .padding([3, 7])
                    .style(secondary_btn_style),
            );

        let header_row = container(
            row![
                text("✓").size(11).color(p.text_muted).width(22),
                text(format!("{} ({})", tr(l, "Левая", "Left"), res.left_root))
                    .size(12)
                    .color(p.text_muted)
                    .width(FillPortion(5)),
                container(
                    text(tr(l, "Действие (клик)", "Action (click)"))
                        .size(11)
                        .color(p.text_muted),
                )
                .width(130)
                .center_x(130),
                text(format!("{} ({})", tr(l, "Правая", "Right"), res.right_root))
                    .size(12)
                    .color(p.text_muted)
                    .width(FillPortion(5)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([6, 10])
        .width(Fill)
        .style(elevated_card_style);

        let mut rows_col = column![].spacing(4);
        if filtered.is_empty() {
            rows_col = rows_col.push(
                container(
                    text(tr(
                        l,
                        "Нет файлов по выбранному фильтру.",
                        "No files match the current filter.",
                    ))
                    .size(12)
                    .color(p.text_muted),
                )
                .padding(16)
                .width(Fill),
            );
        } else {
            let shown_slice = &filtered[..filtered.len().min(app.folder_sync_visible_limit)];
            for item in shown_slice {
                let accent = status_accent(item.status, item.action, p);
                let left_accent = if matches!(
                    item.status,
                    DiffStatus::OnlyLeft | DiffStatus::Conflict | DiffStatus::Moved
                ) {
                    accent
                } else {
                    p.text_main
                };
                let right_accent = if item.status == DiffStatus::OnlyRight
                    || item.status == DiffStatus::Different
                {
                    p.warning
                } else if item.status == DiffStatus::Conflict {
                    accent
                } else if item.status == DiffStatus::Moved {
                    p.accent_teal
                } else {
                    p.text_main
                };

                let right_display_path = item
                    .legacy_right_path
                    .as_deref()
                    .unwrap_or(item.rel_path.as_str());

                let rel_for_check = item.rel_path.clone();
                let rel_for_select = item.rel_path.clone();
                let rel_for_action = item.rel_path.clone();
                let is_selected = app.folder_sync_selected.contains(&item.rel_path);
                let is_enabled = item.action != SyncAction::Skip;
                let badge_label = action_badge_text(item, l);

                let row_check = checkbox(is_enabled).size(15.0).on_toggle_maybe(
                    (!busy && item.status != DiffStatus::Identical).then_some(move |v| {
                        Message::FolderSyncToggleItemEnabled(rel_for_check.clone(), v)
                    }),
                );

                let sides_btn = button(
                    row![
                        render_side_cell(item.left.as_ref(), &item.rel_path, left_accent, p, l),
                        render_side_cell(
                            item.right.as_ref(),
                            right_display_path,
                            right_accent,
                            p,
                            l
                        ),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .on_press_maybe(
                    (!busy).then_some(Message::FolderSyncToggleRowSelect(rel_for_select)),
                )
                .padding([2, 4])
                .width(Fill)
                .style(row_select_btn_style);

                let action_btn = button(
                    container(text(badge_label).size(11))
                        .center_x(Fill)
                        .width(Fill),
                )
                .on_press_maybe(
                    (!busy).then_some(Message::FolderSyncCycleItemAction(rel_for_action)),
                )
                .width(130)
                .padding([4, 6])
                .style(action_badge_btn_style(accent));

                let item_row = container(
                    row![row_check, sides_btn, action_btn]
                        .spacing(8)
                        .align_y(Alignment::Center),
                )
                .padding([5, 10])
                .width(Fill)
                .style(if is_selected {
                    selected_row_card_style
                } else {
                    elevated_card_style
                });

                rows_col = rows_col.push(item_row);
            }

            if filtered.len() > shown_slice.len() {
                let remaining = filtered.len() - shown_slice.len();
                rows_col = rows_col.push(
                    container(
                        row![
                            text(format!(
                                "{}: {} / {} ({}: {remaining})",
                                tr(l, "Показано", "Shown"),
                                shown_slice.len(),
                                filtered.len(),
                                tr(l, "скрыто для скорости", "hidden for speed")
                            ))
                            .size(11)
                            .color(p.text_muted),
                            Space::new().width(Fill),
                            button(text(tr(l, "Показать +250", "Show +250")).size(11))
                                .on_press(Message::FolderSyncShowMoreRows)
                                .style(secondary_btn_style),
                            button(
                                text(format!(
                                    "{} ({})",
                                    tr(l, "Показать все", "Show all"),
                                    filtered.len()
                                ))
                                .size(11),
                            )
                            .on_press(Message::FolderSyncShowAllRows)
                            .style(secondary_btn_style),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .padding([6, 10])
                    .width(Fill)
                    .style(elevated_card_style),
                );
            }
        }

        container(
            column![
                stats_bar,
                container(cat_checks)
                    .padding([5, 8])
                    .width(Fill)
                    .style(elevated_card_style),
                container(batch_bar)
                    .padding([5, 8])
                    .width(Fill)
                    .style(elevated_card_style),
                header_row,
                scrollable(rows_col).height(Fill).width(Fill),
            ]
            .spacing(6)
            .height(Fill),
        )
        .padding(10)
        .width(Fill)
        .height(Fill)
        .style(surface_card_style)
        .into()
    } else {
        container(
            column![
                icon(ICON_SYNC, 28.0),
                text(tr(
                    l,
                    "Разовая синхронизация папок",
                    "One-Time Folder Sync"
                ))
                .size(15)
                .color(p.accent_teal),
                text(tr(
                    l,
                    "Выберите левую папку и правую цель (локально, P2P, FTP или USB MTP), нажмите «Сравнить», настройте действия и запустите синхронизацию.",
                    "Pick a left folder and right target (local, P2P, FTP, or USB MTP), click Compare, review per-file actions, and click Sync Now."
                ))
                .size(12)
                .color(p.text_muted),
            ]
            .spacing(8)
            .align_x(Alignment::Center),
        )
        .center_x(Fill)
        .center_y(Fill)
        .width(Fill)
        .height(Fill)
        .style(surface_card_style)
        .into()
    };

    // 4. Bottom progress & execute bar
    let (progress_val, progress_detail) = if let Some(ref prog) = app.folder_sync_progress {
        let ratio = if prog.total_bytes > 0 {
            prog.bytes_done as f32 / prog.total_bytes as f32
        } else if prog.total_items > 0 {
            prog.done_items as f32 / prog.total_items as f32
        } else {
            0.0
        };
        let speed_part = app
            .folder_sync_started_at
            .and_then(|t| {
                let s = t.elapsed().as_secs_f64();
                if s > 0.25 && prog.bytes_done > 0 {
                    Some(format!(
                        "{}/s",
                        format_bytes((prog.bytes_done as f64 / s) as u64, l)
                    ))
                } else {
                    None
                }
            })
            .unwrap_or_default();
        let state_label = if app.folder_sync_paused {
            format!("[{}] ", tr(l, "ПАУЗА", "PAUSED"))
        } else if let Some(rest) = prog.current_path.strip_prefix("WAITING_NET:") {
            format!(
                "[{} {}] ",
                tr(l, "Ожидание сети", "Waiting for network"),
                rest
            )
        } else {
            String::new()
        };
        let detail = if prog.current_path.starts_with("WAITING_NET:") {
            format!(
                "{state_label}{}/{} ({}/{})",
                prog.done_items,
                prog.total_items,
                format_bytes(prog.bytes_done, l),
                format_bytes(prog.total_bytes, l),
            )
        } else {
            format!(
                "{state_label}{}/{} ({}/{}{})  •  {}",
                prog.done_items,
                prog.total_items,
                format_bytes(prog.bytes_done, l),
                format_bytes(prog.total_bytes, l),
                if speed_part.is_empty() {
                    String::new()
                } else {
                    format!(", {speed_part}")
                },
                prog.current_path
            )
        };
        (ratio, detail)
    } else {
        (0.0, app.folder_sync_status.clone())
    };

    let sync_btn_label = if counts.pending_deletes > 0 {
        format!(
            "{} ({}, {}!)",
            tr(l, "Синхронизировать", "Sync Now"),
            counts.actionable,
            counts.pending_deletes
        )
    } else {
        format!(
            "{} ({})",
            tr(l, "Синхронизировать", "Sync Now"),
            counts.actionable
        )
    };

    let mut bottom_row = row![
        column![
            progress_bar(0.0..=1.0, progress_val).girth(8.0),
            text(if progress_detail.is_empty() {
                tr(l, "Готово к сравнению", "Ready to compare").to_string()
            } else {
                progress_detail
            })
            .size(11)
            .color(p.text_muted),
        ]
        .spacing(4)
        .width(Fill),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    if busy {
        if app.folder_sync_running {
            bottom_row = bottom_row.push(
                button(
                    text(if app.folder_sync_paused {
                        tr(l, "Продолжить", "Resume")
                    } else {
                        tr(l, "Пауза", "Pause")
                    })
                    .size(12),
                )
                .on_press(Message::FolderSyncTogglePause)
                .style(if app.folder_sync_paused {
                    teal_btn_style
                } else {
                    secondary_btn_style
                }),
            );
        }
        bottom_row = bottom_row.push(
            button(
                row![
                    icon(ICON_CLOSE, 13.0),
                    text(tr(l, "Отмена", "Cancel")).size(12)
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .on_press(Message::FolderSyncCancel)
            .style(crimson_btn_style),
        );
    }

    let can_sync = !busy && counts.actionable > 0;
    bottom_row = bottom_row.push(
        button(
            row![
                if counts.pending_deletes > 0 {
                    icon(ICON_TRASH, 14.0)
                } else {
                    icon(ICON_SYNC, 14.0)
                },
                text(sync_btn_label).size(13),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .on_press_maybe(can_sync.then_some(Message::FolderSyncRequestExecute))
        .style(if counts.pending_deletes > 0 {
            crimson_btn_style
        } else {
            teal_btn_style
        }),
    );

    let bottom_card = container(bottom_row)
        .padding([10, 12])
        .width(Fill)
        .style(surface_card_style);

    let mut page = column![config_card, toolbar_card, list_section];
    if !busy && let Some(ref cp) = app.folder_sync_saved_checkpoint {
        let rem = cp.remaining_count();
        if rem > 0 {
            page = page.push(
                container(
                    row![
                        icon(ICON_SYNC, 14.0),
                        text(format!(
                            "{}: {} ({} {})",
                            tr(
                                l,
                                "Незавершённая синхронизация",
                                "Interrupted sync available"
                            ),
                            cp.left_dir,
                            rem,
                            tr(l, "ост.", "left")
                        ))
                        .size(12)
                        .color(p.text_main)
                        .width(Fill),
                        button(text(tr(l, "Продолжить", "Resume")).size(12))
                            .on_press(Message::FolderSyncResumeSaved)
                            .style(teal_btn_style),
                        button(text(tr(l, "Сбросить", "Discard")).size(12))
                            .on_press(Message::FolderSyncDiscardSaved)
                            .style(secondary_btn_style),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([8, 12])
                .width(Fill)
                .style(elevated_card_style),
            );
        }
    }
    if let Some(ref banner) = app.remote_activity_banner {
        page = page.push(
            container(
                row![
                    icon(ICON_SYNC, 13.0),
                    text(banner.as_str()).size(11).color(p.accent_teal),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 12])
            .width(Fill)
            .style(elevated_card_style),
        );
    }
    page.push(bottom_card).spacing(10).height(Fill).into()
}
