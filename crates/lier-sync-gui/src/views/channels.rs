// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::assets::{ICON_CHANNELS, ICON_COPY, ICON_SEARCH, icon};
use crate::i18n::{PolicyChoice, policy_choices, tr};
use crate::state::{LierSyncApp, Message};
use crate::theme::{LierPalette, secondary_btn_style, surface_card_style, teal_btn_style};
use iced::widget::{
    Space, button, column, container, image as iced_image, pick_list, row, scrollable, text,
    text_input,
};
use iced::{Alignment, Element, Fill};

pub fn view<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let l = app.language;
    let policy_opts = policy_choices(l);
    let sec_pin = app.security.pairing_pin();

    let my_info_card = container(
        row![
            column![
                text(tr(
                    l,
                    "Подключение, QR и проверка связи",
                    "Connection, QR & Diagnostics"
                ))
                .size(15),
                row![
                    text(format!(
                        "{}: {}",
                        tr(l, "Мой адрес", "My address"),
                        app.local_addr_label
                    ))
                    .size(13)
                    .color(p.accent_teal),
                    button(
                        row![
                            icon(ICON_COPY, 14.0),
                            text(tr(l, "Копировать", "Copy")).size(12)
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center)
                    )
                    .on_press(Message::CopyMyAddress)
                    .style(secondary_btn_style),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                text(format!(
                    "PIN: {sec_pin} · ADB: adb reverse tcp:{} tcp:{} -> 127.0.0.1:{}",
                    app.p2p_port, app.p2p_port, app.p2p_port
                ))
                .size(12)
                .color(p.text_muted),
                row![
                    text(tr(l, "Проверить пир:", "Ping peer:"))
                        .size(13)
                        .color(p.text_muted),
                    text_input("192.168.43.1:47789", &app.manual_addr)
                        .on_input(Message::ManualAddrChanged)
                        .width(200),
                    button(
                        row![
                            icon(ICON_SEARCH, 14.0),
                            text(tr(l, "Проверить связь", "Ping peer")).size(12)
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center)
                    )
                    .on_press(Message::PingTarget)
                    .style(teal_btn_style),
                    text(&app.ping_status).size(12).color(p.text_muted),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(8)
            .width(Fill),
            column![
                iced_image(app.qr_handle.clone()).width(116).height(116),
                text(tr(l, "Сканируйте с телефона", "Scan from phone"))
                    .size(11)
                    .color(p.text_muted),
            ]
            .spacing(4)
            .align_x(Alignment::Center),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding(12)
    .width(Fill)
    .style(surface_card_style);

    let policy_card = container(
        column![
            row![
                text(tr(l, "Приоритет маршрутизации:", "Routing policy:"))
                    .size(13)
                    .color(p.text_muted),
                pick_list(
                    policy_opts,
                    Some(PolicyChoice(app.channel_policy, l)),
                    |c| Message::SelectChannelPolicy(c.0),
                )
                .width(340),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            row![
                text(tr(l, "Relay / Внешний IP:", "Relay / External IP:"))
                    .size(13)
                    .color(p.text_muted),
                text_input("relay.larevole.org:47790", &app.relay_endpoint)
                    .on_input(Message::RelayEndpointChanged)
                    .width(280),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(8),
    )
    .padding(12)
    .width(Fill)
    .style(surface_card_style);

    let mut cards = column![].spacing(8);
    for ch in &app.channels {
        let badge_color = if ch.available {
            p.accent_teal
        } else {
            p.text_muted
        };
        let badge = if ch.available {
            tr(l, "● Активен", "● Active")
        } else {
            tr(l, "○ Ожидание", "○ Standby")
        };
        cards = cards.push(
            container(
                column![
                    row![
                        icon(ICON_CHANNELS, 15.0),
                        text(ch.medium.to_string()).size(14).width(Fill),
                        text(badge).size(12).color(badge_color),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text(&ch.endpoint_hint).size(12).color(p.text_muted),
                    text(ch.bandwidth_note).size(12).color(p.text_muted),
                ]
                .spacing(3),
            )
            .padding(10)
            .width(Fill)
            .style(surface_card_style),
        );
    }

    let mut bt_rows = column![
        row![
            text("Bluetooth RFCOMM SPP").size(15),
            Space::new().width(Fill),
            button(text(tr(l, "Обновить", "Refresh")).size(12))
                .on_press(Message::RefreshBtDevices)
                .style(secondary_btn_style),
            button(text(tr(l, "Буфер по BT", "Clipboard BT")).size(12))
                .on_press(Message::SendClipboardBluetooth)
                .style(teal_btn_style),
            button(text(tr(l, "Очередь по BT", "Files BT")).size(12))
                .on_press(Message::SendQueueBluetooth)
                .style(secondary_btn_style),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(6);
    if app.bt_devices.is_empty() {
        bt_rows = bt_rows.push(
            text(tr(
                l,
                "Сопряжённых Bluetooth-устройств не найдено (выполните сопряжение в Windows).",
                "No paired Bluetooth devices found (pair in Windows settings first).",
            ))
            .size(12)
            .color(p.text_muted),
        );
    } else {
        for dev in &app.bt_devices {
            let selected = dev.mac == app.selected_bt_mac;
            bt_rows = bt_rows.push(
                button(text(format!("{} — {}", dev.name, dev.mac)).size(12))
                    .on_press(Message::SelectBtDevice(dev.mac.clone()))
                    .style(if selected {
                        teal_btn_style
                    } else {
                        secondary_btn_style
                    }),
            );
        }
    }
    let bt_card = container(bt_rows)
        .padding(12)
        .width(Fill)
        .style(surface_card_style);

    column![
        my_info_card,
        policy_card,
        bt_card,
        scrollable(cards).height(Fill)
    ]
    .spacing(10)
    .height(Fill)
    .into()
}
