// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::assets::{ICON_CHANNELS, ICON_COPY, ICON_FOLDER, ICON_SEARCH, icon};
use crate::i18n::tr;
use crate::state::{EndpointDraft, LierSyncApp, Message, TargetContext};
use crate::theme::{LierPalette, crimson_btn_style, secondary_btn_style, teal_btn_style};
use iced::widget::{Space, button, column, pick_list, row, scrollable, text, text_input};
use iced::{Alignment, Element, Fill};
use std::fmt;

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

/// Render the discovered P2P peers row + manual `IP:port` input + optional Ping button.
pub fn peer_endpoint_view<'a>(
    app: &'a LierSyncApp,
    p: LierPalette,
    ctx: TargetContext,
    draft: &'a EndpointDraft,
    show_remote_folder_input: bool,
    show_ping: bool,
) -> Element<'a, Message> {
    let l = app.language;
    let trusted = app.security.snapshot().trusted_peers;
    let mut col = column![].spacing(6);

    if app.peers.is_empty() {
        col = col.push(
            text(tr(
                l,
                "Устройства в сети появятся автоматически. Либо введите адрес вручную («Мой адрес»).",
                "Devices on your network appear automatically, or enter the address manually.",
            ))
            .size(12)
            .color(p.text_muted),
        );
    } else {
        let mut peer_row = row![].spacing(8).align_y(Alignment::Center);
        for (i, peer) in app.peers.iter().enumerate() {
            let selected = draft.peer_idx == Some(i)
                || (ctx == TargetContext::QuickSend && app.selected_peer_idx == Some(i));
            let is_trusted = trusted
                .iter()
                .any(|tp| tp.device_id == peer.device_id || tp.device_name == peer.device_name);
            let trust_badge = if is_trusted {
                tr(l, " · Доверенный", " · Trusted")
            } else {
                ""
            };
            let ping_badge = app
                .peer_latencies
                .get(&peer.addr)
                .map(|ms| format!(" · {ms} {}", tr(l, "мс", "ms")))
                .unwrap_or_default();
            let label = format!(
                "● {} ({}) — {}{trust_badge}{ping_badge}",
                peer.device_name, peer.os, peer.addr
            );
            peer_row = peer_row.push(
                button(text(label).size(12))
                    .on_press(Message::DraftPeerSelected(ctx, i))
                    .style(if selected {
                        teal_btn_style
                    } else {
                        secondary_btn_style
                    }),
            );
        }
        col = col.push(
            scrollable(peer_row).direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::default(),
            )),
        );
    }

    let mut addr_row = row![
        text(tr(l, "IP:порт:", "IP:port:"))
            .size(12)
            .color(p.text_muted),
        text_input("192.168.43.1:47789", &draft.peer_addr)
            .on_input(move |s| Message::DraftPeerAddrChanged(ctx, s))
            .width(190),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if show_remote_folder_input {
        addr_row = addr_row
            .push(
                text(tr(l, "Путь на пире (опц.):", "Remote path (opt.):"))
                    .size(12)
                    .color(p.text_muted),
            )
            .push(
                text_input(
                    tr(l, "Пусто = общий ID папки", "Empty = matching folder ID"),
                    &draft.peer_remote_folder,
                )
                .on_input(move |s| Message::DraftPeerRemoteChanged(ctx, s))
                .width(Fill),
            );
    }

    if show_ping {
        addr_row = addr_row
            .push(
                button(
                    row![
                        icon(ICON_SEARCH, 14.0),
                        text(tr(l, "Проверить", "Ping")).size(12)
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .on_press(Message::PingTarget)
                .style(secondary_btn_style),
            )
            .push(text(&app.ping_status).size(12).color(p.text_muted));
    }

    col = col.push(addr_row);
    col.into()
}

/// Render paired Bluetooth device selector.
pub fn bluetooth_endpoint_view<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let l = app.language;
    let mut col = column![
        row![
            icon(ICON_CHANNELS, 15.0),
            text("Bluetooth RFCOMM SPP").size(13),
            Space::new().width(Fill),
            button(text(tr(l, "Обновить список", "Refresh list")).size(12))
                .on_press(Message::RefreshBtDevices)
                .style(secondary_btn_style),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(6);

    if app.bt_devices.is_empty() {
        col = col.push(
            text(tr(
                l,
                "Сопряжённых Bluetooth-устройств не найдено (выполните сопряжение в параметрах Windows).",
                "No paired Bluetooth devices found (pair in Windows Settings first).",
            ))
            .size(12)
            .color(p.text_muted),
        );
    } else {
        let mut dev_row = row![].spacing(8).align_y(Alignment::Center);
        for dev in &app.bt_devices {
            let selected = dev.mac == app.selected_bt_mac;
            dev_row = dev_row.push(
                button(text(format!("{} ({})", dev.name, dev.mac)).size(12))
                    .on_press(Message::SelectBtDevice(dev.mac.clone()))
                    .style(if selected {
                        teal_btn_style
                    } else {
                        secondary_btn_style
                    }),
            );
        }
        col = col.push(
            scrollable(dev_row).direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::default(),
            )),
        );
    }

    col.into()
}

/// Render local folder endpoint picker.
pub fn local_endpoint_view<'a>(
    app: &'a LierSyncApp,
    p: LierPalette,
    ctx: TargetContext,
    draft: &'a EndpointDraft,
    label_ru: &'static str,
    label_en: &'static str,
) -> Element<'a, Message> {
    let l = app.language;
    row![
        text(tr(l, label_ru, label_en)).size(12).color(p.text_muted),
        text_input(
            tr(
                l,
                "Выберите папку на диске, флешке или сетевом пути...",
                "Select a folder on local disk, USB drive, or network share..."
            ),
            &draft.local_path
        )
        .on_input(move |s| Message::DraftLocalChanged(ctx, s))
        .width(Fill),
        button(
            row![
                icon(ICON_FOLDER, 14.0),
                text(tr(l, "Обзор", "Browse")).size(12)
            ]
            .spacing(5)
            .align_y(Alignment::Center)
        )
        .on_press(Message::DraftPickLocal(ctx))
        .style(secondary_btn_style),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

/// Render FTP client fields + optional built-in FTP server quick toggle.
pub fn ftp_endpoint_view<'a>(
    app: &'a LierSyncApp,
    p: LierPalette,
    ctx: TargetContext,
    draft: &'a EndpointDraft,
) -> Element<'a, Message> {
    let l = app.language;
    let ftp_running = app.ftp_server_handle.is_some();
    column![
        row![
            text("FTP:").size(12).color(p.text_muted),
            text_input("192.168.43.1", &draft.ftp_host)
                .on_input(move |s| Message::DraftFtpHostChanged(ctx, s))
                .width(155),
            text_input("2121", &draft.ftp_port)
                .on_input(move |s| Message::DraftFtpPortChanged(ctx, s))
                .width(64),
            text_input(tr(l, "Логин", "User"), &draft.ftp_user)
                .on_input(move |s| Message::DraftFtpUserChanged(ctx, s))
                .width(105),
            text_input(tr(l, "Пароль", "Password"), &draft.ftp_pass)
                .secure(true)
                .on_input(move |s| Message::DraftFtpPassChanged(ctx, s))
                .width(105),
            text_input(
                tr(l, "Путь (/Download)", "Path (/Download)"),
                &draft.ftp_path
            )
            .on_input(move |s| Message::DraftFtpPathChanged(ctx, s))
            .width(Fill),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        row![
            text(tr(l, "FTP-сервер на этом ПК:", "This PC FTP server:"))
                .size(11)
                .color(p.text_muted),
            button(
                text(if ftp_running {
                    tr(l, "Остановить FTP-сервер", "Stop FTP server")
                } else {
                    tr(l, "Запустить FTP-сервер", "Start FTP server")
                })
                .size(11)
            )
            .on_press(Message::FtpServerToggleStart)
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
                        "Папка и пароль сервера — во вкладке Настройки",
                        "Server root & auth in Settings",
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

/// Render USB MTP device picker + subpath input.
pub fn mtp_endpoint_view<'a>(
    app: &'a LierSyncApp,
    p: LierPalette,
    ctx: TargetContext,
    draft: &'a EndpointDraft,
) -> Element<'a, Message> {
    let l = app.language;
    let mtp_opts: Vec<MtpChoice> = app
        .folder_sync_mtp_devices
        .iter()
        .enumerate()
        .map(|(idx, d)| MtpChoice {
            idx,
            label: d.display_label(),
        })
        .collect();
    let selected_mtp = draft
        .mtp_selected_idx
        .and_then(|idx| mtp_opts.get(idx).cloned());

    row![
        text(tr(l, "Устройство MTP:", "MTP Device:"))
            .size(12)
            .color(p.text_muted),
        if mtp_opts.is_empty() {
            Element::from(
                text(tr(
                    l,
                    "USB MTP-устройства не найдены (подключите телефон по USB в режиме передачи файлов)",
                    "No USB MTP devices found (connect phone via USB in File Transfer mode)",
                ))
                .size(12)
                .color(p.warning)
                .width(Fill),
            )
        } else {
            Element::from(
                pick_list(mtp_opts, selected_mtp, move |c| {
                    Message::DraftMtpSelect(ctx, c.idx)
                })
                .width(240),
            )
        },
        button(text(tr(l, "Обновить", "Refresh")).size(12))
            .on_press(Message::FolderSyncMtpRefresh)
            .style(secondary_btn_style),
        text_input(
            tr(
                l,
                "Папка на телефоне (Internal shared storage/Download/LierSync)",
                "Phone subpath (Internal shared storage/Download/LierSync)"
            ),
            &draft.mtp_path
        )
        .on_input(move |s| Message::DraftMtpPathChanged(ctx, s))
        .width(Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}
