// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::assets::LOGO_PNG;
use crate::i18n::tr;
use crate::state::UiUpdate;
use lier_sync_core::AppLanguage;
use tokio::sync::mpsc;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub struct TrayState {
    pub tray: TrayIcon,
    pub id_open: MenuId,
    pub id_push_clip: MenuId,
    pub id_pull_clip: MenuId,
    pub id_open_downloads: MenuId,
    pub id_exit: MenuId,
    item_open: MenuItem,
    item_push_clip: MenuItem,
    item_pull_clip: MenuItem,
    item_open_dl: MenuItem,
    item_exit: MenuItem,
}

impl TrayState {
    pub fn apply_language(&self, lang: AppLanguage) {
        self.item_open
            .set_text(tr(lang, "Открыть LierSync", "Open LierSync"));
        self.item_push_clip
            .set_text(tr(lang, "Отправить буфер", "Send clipboard"));
        self.item_pull_clip
            .set_text(tr(lang, "Получить буфер", "Pull clipboard"));
        self.item_open_dl.set_text(tr(
            lang,
            "Открыть Загрузки\\LierSync",
            "Open Downloads\\LierSync",
        ));
        self.item_exit.set_text(tr(lang, "Выход", "Exit"));
        let _ = self.tray.set_tooltip(Some(tr(
            lang,
            "LierSync — работает в фоне",
            "LierSync — running in background",
        )));
    }
}

pub fn create_tray_icon(lang: AppLanguage) -> Option<TrayState> {
    let img = image::load_from_memory(LOGO_PNG).ok()?;
    let small = img.resize_exact(32, 32, image::imageops::FilterType::Lanczos3);
    let rgba = small.to_rgba8();
    let (w, h) = rgba.dimensions();
    let icon = tray_icon::Icon::from_rgba(rgba.into_raw(), w, h).ok()?;

    let item_open = MenuItem::new(tr(lang, "Открыть LierSync", "Open LierSync"), true, None);
    let item_push_clip = MenuItem::new(tr(lang, "Отправить буфер", "Send clipboard"), true, None);
    let item_pull_clip = MenuItem::new(tr(lang, "Получить буфер", "Pull clipboard"), true, None);
    let item_open_dl = MenuItem::new(
        tr(
            lang,
            "Открыть Загрузки\\LierSync",
            "Open Downloads\\LierSync",
        ),
        true,
        None,
    );
    let item_exit = MenuItem::new(tr(lang, "Выход", "Exit"), true, None);

    let id_open = item_open.id().clone();
    let id_push_clip = item_push_clip.id().clone();
    let id_pull_clip = item_pull_clip.id().clone();
    let id_open_downloads = item_open_dl.id().clone();
    let id_exit = item_exit.id().clone();

    let menu = Menu::new();
    let _ = menu.append(&item_open);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_push_clip);
    let _ = menu.append(&item_pull_clip);
    let _ = menu.append(&item_open_dl);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_exit);

    let tray = TrayIconBuilder::new()
        .with_tooltip(tr(
            lang,
            "LierSync — работает в фоне",
            "LierSync — running in background",
        ))
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .ok()?;

    Some(TrayState {
        tray,
        id_open,
        id_push_clip,
        id_pull_clip,
        id_open_downloads,
        id_exit,
        item_open,
        item_push_clip,
        item_pull_clip,
        item_open_dl,
        item_exit,
    })
}

/// Spawns blocking event bridges for OS tray clicks & menu items (zero polling).
pub fn spawn_tray_event_bridge(tray: &TrayState, ui_tx: mpsc::Sender<UiUpdate>) {
    let tx_click = ui_tx.clone();
    std::thread::spawn(move || {
        let rx = TrayIconEvent::receiver();
        while let Ok(ev) = rx.recv() {
            match ev {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    let _ = tx_click.blocking_send(UiUpdate::TrayOpenWindow);
                }
                _ => {}
            }
        }
    });

    let id_open = tray.id_open.clone();
    let id_push_clip = tray.id_push_clip.clone();
    let id_pull_clip = tray.id_pull_clip.clone();
    let id_open_downloads = tray.id_open_downloads.clone();
    let id_exit = tray.id_exit.clone();
    std::thread::spawn(move || {
        let rx = MenuEvent::receiver();
        while let Ok(ev) = rx.recv() {
            let upd = if ev.id == id_open {
                Some(UiUpdate::TrayOpenWindow)
            } else if ev.id == id_push_clip {
                Some(UiUpdate::TrayPushClipboard)
            } else if ev.id == id_pull_clip {
                Some(UiUpdate::TrayPullClipboard)
            } else if ev.id == id_open_downloads {
                Some(UiUpdate::TrayOpenDownloads)
            } else if ev.id == id_exit {
                Some(UiUpdate::TrayExit)
            } else {
                None
            };
            if let Some(u) = upd {
                let _ = ui_tx.blocking_send(u);
            }
        }
    });
}
