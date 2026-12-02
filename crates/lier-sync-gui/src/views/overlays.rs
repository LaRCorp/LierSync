// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::assets::{ICON_CLOSE, ICON_FILE, ICON_SEND, icon};
use crate::format::format_bytes;
use crate::i18n::tr;
use crate::state::{LierSyncApp, Message, ToastKind};
use crate::theme::{
    LierPalette, crimson_btn_style, drop_overlay_backdrop_style, modal_backdrop_style,
    surface_card_style, teal_btn_style, toast_card_style,
};
use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Element, Fill};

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
    let display_name = offer
        .rel_path
        .as_deref()
        .unwrap_or(offer.file_name.as_str());

    let dialog = container(
        column![
            row![
                icon(ICON_FILE, 20.0),
                text(tr(l, "Входящий файл", "Incoming file")).size(17),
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
                Space::new().width(Fill),
                button(text(tr(l, "Отклонить", "Reject")).size(13))
                    .on_press(Message::RespondIncomingTransfer(tid_reject, false))
                    .style(crimson_btn_style),
                button(text(tr(l, "Принять", "Accept")).size(13))
                    .on_press(Message::RespondIncomingTransfer(tid, true))
                    .style(teal_btn_style),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(10),
    )
    .padding(20)
    .width(440)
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
