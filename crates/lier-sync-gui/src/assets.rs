// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use iced::widget::svg;

pub const LOGO_PNG: &[u8] = include_bytes!("../assets/logo_128.png");
pub const ICON_SEND: &[u8] = include_bytes!("../assets/icons/send.svg");
pub const ICON_SYNC: &[u8] = include_bytes!("../assets/icons/sync.svg");
pub const ICON_CLIPBOARD: &[u8] = include_bytes!("../assets/icons/clipboard.svg");
pub const ICON_CHANNELS: &[u8] = include_bytes!("../assets/icons/channels.svg");
pub const ICON_FILE: &[u8] = include_bytes!("../assets/icons/file.svg");
pub const ICON_FOLDER: &[u8] = include_bytes!("../assets/icons/folder.svg");
pub const ICON_TRASH: &[u8] = include_bytes!("../assets/icons/trash.svg");
pub const ICON_SEARCH: &[u8] = include_bytes!("../assets/icons/search.svg");
pub const ICON_PLUS: &[u8] = include_bytes!("../assets/icons/plus.svg");
pub const ICON_CLOSE: &[u8] = include_bytes!("../assets/icons/close.svg");
pub const ICON_COPY: &[u8] = include_bytes!("../assets/icons/copy.svg");
pub const ICON_INFO: &[u8] = include_bytes!("../assets/icons/info.svg");
pub const ICON_ARROW_UP: &[u8] = include_bytes!("../assets/icons/arrow_up.svg");
pub const ICON_ARROW_DOWN: &[u8] = include_bytes!("../assets/icons/arrow_down.svg");
pub const ICON_SETTINGS: &[u8] = include_bytes!("../assets/icons/settings.svg");

pub fn icon<'a>(bytes: &'static [u8], size: f32) -> svg::Svg<'a> {
    svg(svg::Handle::from_memory(bytes))
        .width(size)
        .height(size)
}
