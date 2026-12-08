// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::assets::{ICON_COPY, ICON_FOLDER, ICON_TRASH, icon};
use crate::i18n::{
    IncomingPolicyChoice, PolicyChoice, ThemeChoice, incoming_policy_choices, policy_choices,
    theme_choices, tr,
};
use crate::state::{LierSyncApp, Message};
use crate::theme::{
    LierPalette, crimson_btn_style, secondary_btn_style, surface_card_style, teal_btn_style,
};
use iced::widget::{
    button, checkbox, column, container, pick_list, row, rule, scrollable, text, text_input,
};
use iced::{Alignment, Element, Fill};
use lier_sync_core::AppLanguage;

pub fn view<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let l = app.language;
    let policy_opts = policy_choices(l);
    let theme_opts = theme_choices(l);
    let incoming_opts = incoming_policy_choices(l);

    let lang_card = container(
        column![
            text(tr(l, "Язык и тема оформления", "Language & Appearance")).size(15),
            text(tr(
                l,
                "Переключение применяется мгновенно и сохраняется между запусками.",
                "Switches immediately across tabs and tray menu, saved automatically.",
            ))
            .size(12)
            .color(p.text_muted),
            row![
                button(text("Русский").size(13))
                    .on_press(Message::SelectLanguage(AppLanguage::Ru))
                    .style(if l == AppLanguage::Ru {
                        teal_btn_style
                    } else {
                        secondary_btn_style
                    }),
                button(text("English").size(13))
                    .on_press(Message::SelectLanguage(AppLanguage::En))
                    .style(if l == AppLanguage::En {
                        teal_btn_style
                    } else {
                        secondary_btn_style
                    }),
                text(tr(l, "Тема:", "Theme:")).size(13).color(p.text_muted),
                pick_list(theme_opts, Some(ThemeChoice(app.theme_pref, l)), |c| {
                    Message::SelectTheme(c.0)
                })
                .width(190),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(8),
    )
    .padding(14)
    .width(Fill)
    .style(surface_card_style);

    let behavior_card = container(
        column![
            text(tr(l, "Поведение и фоновый режим", "Behavior & Background")).size(15),
            checkbox(app.auto_clipboard)
                .label(tr(
                    l,
                    "Автосинхронизация буфера обмена (в фоне, анти-эхо)",
                    "Auto-sync clipboard (background, anti-echo)",
                ))
                .on_toggle(Message::ToggleAutoClipboard),
            checkbox(app.minimize_to_tray_on_close)
                .label(tr(
                    l,
                    "Сворачивать в системный трей при закрытии окна",
                    "Minimize to system tray when closing the window",
                ))
                .on_toggle(Message::ToggleMinimizeToTray),
            row![
                text(tr(l, "Приём входящих файлов:", "Incoming files consent:",))
                    .size(13)
                    .color(p.text_muted),
                pick_list(
                    incoming_opts,
                    Some(IncomingPolicyChoice(app.incoming_policy, l)),
                    |c| Message::SelectIncomingPolicy(c.0),
                )
                .width(230),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            checkbox(app.confirm_outgoing_send)
                .label(tr(
                    l,
                    "Спрашивать подтверждение перед отправкой файлов (Quick Send)",
                    "Ask for confirmation before sending files (Quick Send)",
                ))
                .on_toggle(Message::ToggleConfirmOutgoing),
            checkbox(app.notify_on_receive)
                .label(tr(
                    l,
                    "Показывать системные уведомления при получении файлов",
                    "Show OS notifications when files are received",
                ))
                .on_toggle(Message::ToggleNotifyOnReceive),
            checkbox(app.autostart)
                .label(tr(
                    l,
                    "Запускать LierSync при старте системы (в фоне)",
                    "Start LierSync automatically with OS (minimized)",
                ))
                .on_toggle(Message::ToggleAutostart),
            row![
                text(format!(
                    "{}: {}",
                    tr(l, "Папка приёма файлов", "Receive directory"),
                    app.receive_dir.display()
                ))
                .size(12)
                .color(p.text_muted)
                .width(Fill),
                button(
                    row![
                        icon(ICON_FOLDER, 14.0),
                        text(tr(l, "Открыть папку", "Open folder")).size(12)
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center)
                )
                .on_press(Message::OpenDownloadsFolder)
                .style(secondary_btn_style),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                column![
                    text(tr(
                        l,
                        "Контекстное меню проводника: ПКМ -> Отправить -> LierSync.",
                        "Windows Explorer context menu: Right-click -> Send to -> LierSync.",
                    ))
                    .size(12)
                    .color(p.text_muted),
                    text(if app.sendto_installed {
                        tr(
                            l,
                            "✓ Добавлено в меню «Отправить»",
                            "✓ Installed in SendTo menu",
                        )
                    } else {
                        tr(l, "Пока не добавлено", "Not added yet")
                    })
                    .size(11)
                    .color(if app.sendto_installed {
                        p.accent_teal
                    } else {
                        p.text_muted
                    }),
                ]
                .spacing(2)
                .width(Fill),
                button(
                    text(if app.sendto_installed {
                        tr(l, "Обновить ярлык", "Update shortcut")
                    } else {
                        tr(l, "Добавить в «Отправить»", "Add to SendTo")
                    })
                    .size(12)
                )
                .on_press(Message::InstallSendToShortcut)
                .style(if app.sendto_installed {
                    secondary_btn_style
                } else {
                    teal_btn_style
                }),
                if app.sendto_installed {
                    Element::from(
                        button(text(tr(l, "Удалить", "Remove")).size(12))
                            .on_press(Message::RemoveSendToShortcut)
                            .style(crimson_btn_style),
                    )
                } else {
                    Element::from(text("").size(1))
                },
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(10),
    )
    .padding(14)
    .width(Fill)
    .style(surface_card_style);

    let network_card = container(
        column![
            text(tr(
                l,
                "Сеть и каналы по умолчанию",
                "Default Network & Routing"
            ))
            .size(15),
            row![
                text(tr(l, "Адрес пира по умолчанию:", "Default peer address:"))
                    .size(13)
                    .color(p.text_muted),
                text_input("192.168.43.1:47789", &app.manual_addr)
                    .on_input(Message::ManualAddrChanged)
                    .width(220),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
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
        .spacing(10),
    )
    .padding(14)
    .width(Fill)
    .style(surface_card_style);

    let sec = app.security.snapshot();
    let mut trusted_col = column![].spacing(6);
    if sec.trusted_peers.is_empty() {
        trusted_col = trusted_col.push(
            text(tr(
                l,
                "Доверенных устройств пока нет. Выполните сопряжение по PIN или QR.",
                "No trusted devices yet. Pair using PIN or QR.",
            ))
            .size(12)
            .color(p.text_muted),
        );
    } else {
        for tp in &sec.trusted_peers {
            let key = tp.device_id.clone();
            trusted_col = trusted_col.push(
                row![
                    text(format!(
                        "{} · {} ({})",
                        tp.device_name, tp.fingerprint, tp.added_at
                    ))
                    .size(12)
                    .width(Fill),
                    button(icon(ICON_TRASH, 13.0))
                        .on_press(Message::RemoveTrustedPeer(key))
                        .style(crimson_btn_style),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
    }

    let security_card = container(
        column![
            text(tr(l, "Безопасность и сопряжение", "Security & Pairing")).size(15),
            checkbox(sec.encrypt_transport)
                .label(tr(
                    l,
                    "Шифровать соединения (X25519 + ChaCha20-Poly1305)",
                    "Encrypt connections (X25519 + ChaCha20-Poly1305)",
                ))
                .on_toggle(Message::ToggleEncryptTransport),
            checkbox(sec.whitelist_only)
                .label(tr(
                    l,
                    "Только доверенные устройства (белый список)",
                    "Trusted devices only (whitelist)",
                ))
                .on_toggle(Message::ToggleWhitelistOnly),
            row![
                text(format!(
                    "{}: {}",
                    tr(l, "PIN этого ПК", "This PC pairing PIN"),
                    sec.pairing_pin
                ))
                .size(13)
                .color(p.accent_teal),
                button(text(tr(l, "Новый PIN", "Rotate PIN")).size(12))
                    .on_press(Message::RotatePairingPin)
                    .style(secondary_btn_style),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            row![
                text(tr(
                    l,
                    "Сопрячь с пиром (IP выше):",
                    "Pair target peer (PIN):"
                ))
                .size(12)
                .color(p.text_muted),
                text_input("PIN", &app.pair_pin_input)
                    .on_input(Message::PairPinInputChanged)
                    .width(100),
                button(text(tr(l, "Сопрячь", "Pair")).size(12))
                    .on_press(Message::PairTargetPeer)
                    .style(teal_btn_style),
                text(&app.pair_status).size(12).color(p.accent_teal),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            rule::horizontal(1),
            text(tr(l, "Доверенные устройства:", "Trusted devices:")).size(13),
            trusted_col,
        ]
        .spacing(8),
    )
    .padding(14)
    .width(Fill)
    .style(surface_card_style);

    let ftp_running = app.ftp_server_handle.is_some();
    let ftp_card = container(
        column![
            row![
                text(tr(
                    l,
                    "Встроенный FTP-сервер (для синхронизации с телефонами/ПК)",
                    "Built-in FTP Server (sync with phones/PCs)",
                ))
                .size(15)
                .width(Fill),
                button(
                    text(if ftp_running {
                        tr(l, "Остановить FTP", "Stop FTP")
                    } else {
                        tr(l, "Запустить FTP", "Start FTP")
                    })
                    .size(12)
                )
                .on_press(Message::FtpServerToggleStart)
                .style(if ftp_running {
                    crimson_btn_style
                } else {
                    teal_btn_style
                }),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text(tr(l, "Папка:", "Root:")).size(12).color(p.text_muted),
                text_input("D:\\Shares", &app.ftp_server_root)
                    .on_input(Message::FtpServerRootChanged)
                    .width(Fill),
                button(
                    row![
                        icon(ICON_FOLDER, 13.0),
                        text(tr(l, "Обзор", "Browse")).size(12)
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center)
                )
                .on_press_maybe((!ftp_running).then_some(Message::PickFtpServerRoot))
                .style(secondary_btn_style),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text(tr(l, "Порт:", "Port:")).size(12).color(p.text_muted),
                text_input("2121", &app.ftp_server_port)
                    .on_input(Message::FtpServerPortChanged)
                    .width(70),
                text(tr(l, "Логин:", "User:")).size(12).color(p.text_muted),
                text_input(tr(l, "опц.", "optional"), &app.ftp_server_user)
                    .on_input(Message::FtpServerUserChanged)
                    .width(110),
                text(tr(l, "Пароль:", "Pass:")).size(12).color(p.text_muted),
                text_input(tr(l, "опц.", "optional"), &app.ftp_server_pass)
                    .secure(true)
                    .on_input(Message::FtpServerPassChanged)
                    .width(110),
                checkbox(app.ftp_server_read_only)
                    .label(tr(l, "Только чтение", "Read-only"))
                    .on_toggle(Message::FtpServerToggleReadOnly),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            if ftp_running && !app.ftp_server_url.is_empty() {
                Element::from(
                    row![
                        text(format!(
                            "{}: {}",
                            tr(l, "Активен на", "Listening on"),
                            app.ftp_server_url
                        ))
                        .size(12)
                        .color(p.accent_teal)
                        .width(Fill),
                        button(
                            row![
                                icon(ICON_COPY, 12.0),
                                text(tr(l, "Копировать URL", "Copy URL")).size(11)
                            ]
                            .spacing(4)
                            .align_y(Alignment::Center)
                        )
                        .on_press(Message::CopyFtpServerUrl)
                        .style(secondary_btn_style),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
            } else {
                Element::from(
                    text(tr(
                        l,
                        "Пустой логин разрешает анонимное подключение в локальной сети.",
                        "Empty username allows anonymous LAN login.",
                    ))
                    .size(11)
                    .color(p.text_muted),
                )
            }
        ]
        .spacing(8),
    )
    .padding(14)
    .width(Fill)
    .style(surface_card_style);

    scrollable(
        column![
            lang_card,
            security_card,
            ftp_card,
            behavior_card,
            network_card
        ]
        .spacing(10),
    )
    .height(Fill)
    .into()
}
