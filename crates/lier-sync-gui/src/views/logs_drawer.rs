// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::i18n::tr;
use crate::state::{LierSyncApp, Message};
use crate::theme::{LierPalette, secondary_btn_style, surface_card_style};
use iced::widget::{Space, button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Fill};

pub fn view<'a>(app: &'a LierSyncApp, p: LierPalette) -> Element<'a, Message> {
    let l = app.language;
    let mut log_col = column![].spacing(3);
    if app.logs.is_empty() {
        log_col = log_col.push(
            text(tr(l, "Журнал пуст", "Log is empty"))
                .size(12)
                .color(p.text_muted),
        );
    } else {
        for line in &app.logs {
            log_col = log_col.push(text(line).size(12).color(p.text_muted));
        }
    }

    container(
        column![
            row![
                text(format!(
                    "{} ({})",
                    tr(l, "Журнал событий", "Event log"),
                    app.logs.len()
                ))
                .size(13),
                Space::new().width(Fill),
                button(text(tr(l, "Очистить", "Clear")).size(11))
                    .on_press(Message::ClearLogs)
                    .style(secondary_btn_style),
                button(text(tr(l, "Свернуть", "Hide")).size(11))
                    .on_press(Message::ToggleLogsDrawer)
                    .style(secondary_btn_style),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            scrollable(log_col).height(115),
        ]
        .spacing(6),
    )
    .padding(10)
    .width(Fill)
    .style(surface_card_style)
    .into()
}
