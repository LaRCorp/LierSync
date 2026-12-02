// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use iced::theme::Palette;
use iced::widget::{button, container};
use iced::{Background, Border, Color, Theme};
use lier_sync_core::AppTheme;

#[derive(Debug, Clone, Copy)]
pub struct LierPalette {
    pub bg_base: Color,
    pub bg_surface: Color,
    pub bg_elevated: Color,
    pub bg_hover: Color,
    pub border: Color,
    pub accent_teal: Color,
    pub accent_teal_hover: Color,
    pub accent_red: Color,
    pub accent_red_hover: Color,
    pub text_main: Color,
    pub text_muted: Color,
    pub warning: Color,
    pub is_dark: bool,
}

impl LierPalette {
    pub const fn dark() -> Self {
        Self {
            bg_base: Color::from_rgb(
                0x12 as f32 / 255.0,
                0x13 as f32 / 255.0,
                0x16 as f32 / 255.0,
            ),
            bg_surface: Color::from_rgb(
                0x1A as f32 / 255.0,
                0x1B as f32 / 255.0,
                0x20 as f32 / 255.0,
            ),
            bg_elevated: Color::from_rgb(
                0x24 as f32 / 255.0,
                0x26 as f32 / 255.0,
                0x2E as f32 / 255.0,
            ),
            bg_hover: Color::from_rgb(
                0x2E as f32 / 255.0,
                0x30 as f32 / 255.0,
                0x3A as f32 / 255.0,
            ),
            border: Color::from_rgb(
                0x33 as f32 / 255.0,
                0x36 as f32 / 255.0,
                0x42 as f32 / 255.0,
            ),
            accent_teal: Color::from_rgb(
                0x39 as f32 / 255.0,
                0xC5 as f32 / 255.0,
                0xBB as f32 / 255.0,
            ),
            accent_teal_hover: Color::from_rgb(
                0x48 as f32 / 255.0,
                0xD8 as f32 / 255.0,
                0xCE as f32 / 255.0,
            ),
            accent_red: Color::from_rgb(
                0x8B as f32 / 255.0,
                0x00 as f32 / 255.0,
                0x00 as f32 / 255.0,
            ),
            accent_red_hover: Color::from_rgb(
                0xA8 as f32 / 255.0,
                0x13 as f32 / 255.0,
                0x13 as f32 / 255.0,
            ),
            text_main: Color::from_rgb(
                0xE0 as f32 / 255.0,
                0xE2 as f32 / 255.0,
                0xEC as f32 / 255.0,
            ),
            text_muted: Color::from_rgb(
                0x9E as f32 / 255.0,
                0xA2 as f32 / 255.0,
                0xB0 as f32 / 255.0,
            ),
            warning: Color::from_rgb(0.92, 0.68, 0.22),
            is_dark: true,
        }
    }

    pub const fn light() -> Self {
        Self {
            bg_base: Color::from_rgb(
                0xF4 as f32 / 255.0,
                0xF6 as f32 / 255.0,
                0xF9 as f32 / 255.0,
            ),
            bg_surface: Color::from_rgb(
                0xFF as f32 / 255.0,
                0xFF as f32 / 255.0,
                0xFF as f32 / 255.0,
            ),
            bg_elevated: Color::from_rgb(
                0xEA as f32 / 255.0,
                0xEE as f32 / 255.0,
                0xF4 as f32 / 255.0,
            ),
            bg_hover: Color::from_rgb(
                0xDD as f32 / 255.0,
                0xE3 as f32 / 255.0,
                0xEC as f32 / 255.0,
            ),
            border: Color::from_rgb(
                0xD0 as f32 / 255.0,
                0xD7 as f32 / 255.0,
                0xE2 as f32 / 255.0,
            ),
            accent_teal: Color::from_rgb(
                0x0D as f32 / 255.0,
                0x94 as f32 / 255.0,
                0x88 as f32 / 255.0,
            ),
            accent_teal_hover: Color::from_rgb(
                0x0F as f32 / 255.0,
                0xA9 as f32 / 255.0,
                0x9B as f32 / 255.0,
            ),
            accent_red: Color::from_rgb(
                0xB9 as f32 / 255.0,
                0x1C as f32 / 255.0,
                0x1C as f32 / 255.0,
            ),
            accent_red_hover: Color::from_rgb(
                0xDC as f32 / 255.0,
                0x26 as f32 / 255.0,
                0x26 as f32 / 255.0,
            ),
            text_main: Color::from_rgb(
                0x1E as f32 / 255.0,
                0x23 as f32 / 255.0,
                0x2C as f32 / 255.0,
            ),
            text_muted: Color::from_rgb(
                0x5B as f32 / 255.0,
                0x64 as f32 / 255.0,
                0x74 as f32 / 255.0,
            ),
            warning: Color::from_rgb(0.80, 0.52, 0.08),
            is_dark: false,
        }
    }

    pub fn from_theme(theme: &Theme) -> Self {
        if theme.extended_palette().is_dark {
            Self::dark()
        } else {
            Self::light()
        }
    }
}

pub fn resolve_palette(pref: AppTheme, system_is_dark: bool) -> LierPalette {
    match pref {
        AppTheme::Dark => LierPalette::dark(),
        AppTheme::Light => LierPalette::light(),
        AppTheme::System => {
            if system_is_dark {
                LierPalette::dark()
            } else {
                LierPalette::light()
            }
        }
    }
}

pub fn build_iced_theme(pref: AppTheme, system_is_dark: bool) -> Theme {
    let p = resolve_palette(pref, system_is_dark);
    let name = if p.is_dark {
        "LierSyncDark"
    } else {
        "LierSyncLight"
    };
    Theme::custom(
        name.to_string(),
        Palette {
            background: p.bg_base,
            text: p.text_main,
            primary: p.accent_teal,
            success: p.accent_teal,
            warning: p.warning,
            danger: p.accent_red,
        },
    )
}

pub fn surface_card_style(theme: &Theme) -> container::Style {
    let p = LierPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(p.bg_surface)),
        border: Border {
            width: 1.0,
            color: p.border,
            radius: 8.0.into(),
        },
        text_color: Some(p.text_main),
        ..container::Style::default()
    }
}

pub fn elevated_card_style(theme: &Theme) -> container::Style {
    let p = LierPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(p.bg_elevated)),
        border: Border {
            width: 1.0,
            color: p.border,
            radius: 6.0.into(),
        },
        text_color: Some(p.text_main),
        ..container::Style::default()
    }
}

pub fn drop_overlay_backdrop_style(theme: &Theme) -> container::Style {
    let p = LierPalette::from_theme(theme);
    let bg = Color {
        a: 0.78,
        ..p.bg_base
    };
    container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            width: 2.0,
            color: p.accent_teal,
            radius: 12.0.into(),
        },
        text_color: Some(p.text_main),
        ..container::Style::default()
    }
}

pub fn modal_backdrop_style(theme: &Theme) -> container::Style {
    let p = LierPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(Color {
            a: 0.65,
            ..p.bg_base
        })),
        ..container::Style::default()
    }
}

pub fn toast_card_style(theme: &Theme, accent: Color) -> container::Style {
    let p = LierPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(p.bg_elevated)),
        border: Border {
            width: 1.5,
            color: accent,
            radius: 8.0.into(),
        },
        text_color: Some(p.text_main),
        ..container::Style::default()
    }
}

pub fn teal_btn_style(theme: &Theme, status: button::Status) -> button::Style {
    let p = LierPalette::from_theme(theme);
    let bg = match status {
        button::Status::Hovered => p.accent_teal_hover,
        button::Status::Disabled => p.bg_elevated,
        _ => p.accent_teal,
    };
    let fg = match status {
        button::Status::Disabled => p.text_muted,
        _ => {
            if p.is_dark {
                p.bg_base
            } else {
                Color::WHITE
            }
        }
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: fg,
        border: Border {
            radius: 6.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

pub fn crimson_btn_style(theme: &Theme, status: button::Status) -> button::Style {
    let p = LierPalette::from_theme(theme);
    let bg = match status {
        button::Status::Hovered => p.accent_red_hover,
        button::Status::Disabled => p.bg_elevated,
        _ => p.accent_red,
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: Color::WHITE,
        border: Border {
            radius: 6.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

pub fn secondary_btn_style(theme: &Theme, status: button::Status) -> button::Style {
    let p = LierPalette::from_theme(theme);
    let bg = match status {
        button::Status::Hovered => p.bg_hover,
        _ => p.bg_elevated,
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: p.text_main,
        border: Border {
            width: 1.0,
            color: p.border,
            radius: 6.0.into(),
        },
        ..button::Style::default()
    }
}
