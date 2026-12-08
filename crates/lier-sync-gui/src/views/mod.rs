// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

pub mod about;
pub mod channels;
pub mod clipboard;
pub mod folder_sync;
pub mod logs_drawer;
pub mod overlays;
pub mod quick_send;
pub mod settings;
pub mod sync_folders;
pub mod target_picker;

use crate::assets::icon;
use crate::state::{ActiveTab, Message};
use crate::theme::{secondary_btn_style, teal_btn_style};
use iced::widget::{button, row, text};
use iced::{Alignment, Element};

pub fn tab_button<'a>(
    label: &'a str,
    icon_bytes: &'static [u8],
    tab: ActiveTab,
    current: ActiveTab,
) -> Element<'a, Message> {
    button(
        row![icon(icon_bytes, 15.0), text(label).size(13)]
            .spacing(6)
            .align_y(Alignment::Center),
    )
    .on_press(Message::SelectTab(tab))
    .style(if tab == current {
        teal_btn_style
    } else {
        secondary_btn_style
    })
    .into()
}
