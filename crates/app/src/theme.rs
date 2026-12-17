//! SteamOS-native dark design system for `flat3d-app` (`iced` 0.14).
//!
//! Pure palette constants, custom [`iced::Theme`] constructor, container/button style helpers,
//! and panic-free hex colour parsing. Zero I/O or external dependencies.

use iced::border::Radius;
use iced::theme::Palette;
use iced::widget::{button, container};
use iced::{color, Background, Border, Color, Shadow, Theme, Vector};

/// Deepest canvas background (`#0E1117`).
pub const BG_BASE: Color = color!(0x0E1117);
/// Primary card and panel surface (`#161B22`).
pub const BG_SURFACE: Color = color!(0x161B22);
/// Raised interactive surface (`#1E2633`).
pub const BG_ELEVATED: Color = color!(0x1E2633);
/// Hairline divider and card outline (`#2D3748`).
pub const BORDER_SUBTLE: Color = color!(0x2D3748);
/// SteamOS-inspired electric blue accent (`#1A9FFF`).
pub const ACCENT_BLUE: Color = color!(0x1A9FFF);
/// Positive / 3D-ready status indicator (`#3FB950`).
pub const STATUS_READY: Color = color!(0x3FB950);
/// Warning / attention status indicator (`#D29922`).
pub const STATUS_WARN: Color = color!(0xD29922);
/// Error / destructive action indicator (`#F85149`).
pub const STATUS_ERROR: Color = color!(0xF85149);
/// High-contrast primary foreground text (`#F0F6FC`).
pub const TEXT_PRIMARY: Color = color!(0xF0F6FC);
/// Secondary caption and metadata text (`#8B949E`).
pub const TEXT_MUTED: Color = color!(0x8B949E);

/// Builds the custom dark [`Theme`] used as the application root theme.
pub fn app_theme() -> Theme {
    Theme::custom(
        flat3d_inject::face::desktop::THEME_NAME.to_string(),
        Palette {
            background: BG_BASE,
            text: TEXT_PRIMARY,
            primary: ACCENT_BLUE,
            success: STATUS_READY,
            warning: STATUS_WARN,
            danger: STATUS_ERROR,
        },
    )
}

/// Parses a CSS `#RRGGBB` (or `RRGGBB`) hex string into a [`Color`], falling back to
/// [`TEXT_MUTED`] on any invalid input without panicking.
pub fn status_color(hex: &str) -> Color {
    let trimmed = hex.trim();
    let raw = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if raw.len() != 6 || !raw.is_ascii() {
        return TEXT_MUTED;
    }
    let Ok(r) = u8::from_str_radix(&raw[0..2], 16) else {
        return TEXT_MUTED;
    };
    let Ok(g) = u8::from_str_radix(&raw[2..4], 16) else {
        return TEXT_MUTED;
    };
    let Ok(b) = u8::from_str_radix(&raw[4..6], 16) else {
        return TEXT_MUTED;
    };
    Color::from_rgb8(r, g, b)
}

/// Root window shell background container style.
pub fn shell_bg(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_BASE)),
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

/// Left navigation sidebar container style.
pub fn sidebar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SURFACE)),
        text_color: Some(TEXT_PRIMARY),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: Radius::from(0.0),
        },
        ..Default::default()
    }
}

/// Top status header bar container style.
pub fn header_bar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SURFACE)),
        text_color: Some(TEXT_PRIMARY),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: Radius::from(10.0),
        },
        ..Default::default()
    }
}

/// Elevated content card style with an accent focus ring when `focused` is `true`.
pub fn card_style(focused: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(if focused {
            BG_ELEVATED
        } else {
            BG_SURFACE
        })),
        text_color: Some(TEXT_PRIMARY),
        border: Border {
            color: if focused { ACCENT_BLUE } else { BORDER_SUBTLE },
            width: if focused { 2.0 } else { 1.0 },
            radius: Radius::from(12.0),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.25),
            offset: Vector::new(0.0, 2.0),
            blur_radius: 8.0,
        },
        ..Default::default()
    }
}

/// Compact rounded status pill tinted with `color`.
pub fn pill_style(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(with_alpha(color, 0.16))),
        text_color: Some(color),
        border: Border {
            color: with_alpha(color, 0.55),
            width: 1.0,
            radius: Radius::from(999.0),
        },
        ..Default::default()
    }
}

/// Warning notice banner style used for mid-game glasses mode-change reminders.
pub fn notice_banner_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(with_alpha(STATUS_WARN, 0.14))),
        text_color: Some(TEXT_PRIMARY),
        border: Border {
            color: with_alpha(STATUS_WARN, 0.6),
            width: 1.0,
            radius: Radius::from(10.0),
        },
        ..Default::default()
    }
}

/// Styled cover-art placeholder tile accented with `accent`.
pub fn cover_art_tile_style(accent: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(with_alpha(accent, 0.22))),
        text_color: Some(TEXT_PRIMARY),
        border: Border {
            color: with_alpha(accent, 0.65),
            width: 1.0,
            radius: Radius::from(10.0),
        },
        ..Default::default()
    }
}

/// Side-by-side stereo calibration eye viewport style (`is_left` chooses left/right accent tint).
pub fn eye_pane_style(is_left: bool) -> impl Fn(&Theme) -> container::Style {
    let accent = if is_left { ACCENT_BLUE } else { STATUS_READY };
    move |_theme| container::Style {
        background: Some(Background::Color(BG_BASE)),
        text_color: Some(TEXT_PRIMARY),
        border: Border {
            color: with_alpha(accent, 0.7),
            width: 1.5,
            radius: Radius::from(10.0),
        },
        ..Default::default()
    }
}

/// Sidebar navigation button style supporting active tab and gamepad/keyboard focus states.
pub fn nav_button_style(
    active: bool,
    focused: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let base_bg = if active {
            with_alpha(ACCENT_BLUE, 0.20)
        } else {
            Color::TRANSPARENT
        };
        let background = match status {
            button::Status::Active => base_bg,
            button::Status::Hovered => with_alpha(ACCENT_BLUE, if active { 0.28 } else { 0.12 }),
            button::Status::Pressed => with_alpha(ACCENT_BLUE, 0.34),
            button::Status::Disabled => with_alpha(BG_ELEVATED, 0.4),
        };
        let border_color = if focused {
            ACCENT_BLUE
        } else if active {
            with_alpha(ACCENT_BLUE, 0.55)
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: if active || focused {
                TEXT_PRIMARY
            } else {
                TEXT_MUTED
            },
            border: Border {
                color: border_color,
                width: if focused { 2.0 } else { 1.0 },
                radius: Radius::from(8.0),
            },
            ..Default::default()
        }
    }
}

/// High-emphasis primary action button style.
pub fn primary_button_style() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (background, text_color) = match status {
            button::Status::Active => (ACCENT_BLUE, BG_BASE),
            button::Status::Hovered => (lighten(ACCENT_BLUE, 0.08), BG_BASE),
            button::Status::Pressed => (darken(ACCENT_BLUE, 0.10), BG_BASE),
            button::Status::Disabled => (with_alpha(ACCENT_BLUE, 0.35), TEXT_MUTED),
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: Radius::from(8.0),
            },
            ..Default::default()
        }
    }
}

/// Neutral secondary action button style.
pub fn secondary_button_style() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let background = match status {
            button::Status::Active => BG_ELEVATED,
            button::Status::Hovered => lighten(BG_ELEVATED, 0.06),
            button::Status::Pressed => darken(BG_ELEVATED, 0.06),
            button::Status::Disabled => with_alpha(BG_ELEVATED, 0.45),
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: if status == button::Status::Disabled {
                TEXT_MUTED
            } else {
                TEXT_PRIMARY
            },
            border: Border {
                color: BORDER_SUBTLE,
                width: 1.0,
                radius: Radius::from(8.0),
            },
            ..Default::default()
        }
    }
}

/// Destructive / undo action button style.
pub fn danger_button_style() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let background = match status {
            button::Status::Active => with_alpha(STATUS_ERROR, 0.16),
            button::Status::Hovered => with_alpha(STATUS_ERROR, 0.28),
            button::Status::Pressed => with_alpha(STATUS_ERROR, 0.38),
            button::Status::Disabled => with_alpha(STATUS_ERROR, 0.08),
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: if status == button::Status::Disabled {
                TEXT_MUTED
            } else {
                STATUS_ERROR
            },
            border: Border {
                color: with_alpha(STATUS_ERROR, 0.55),
                width: 1.0,
                radius: Radius::from(8.0),
            },
            ..Default::default()
        }
    }
}

/// Selectable filter or display-mode chip button style.
pub fn chip_button_style(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let background = match (selected, status) {
            (true, button::Status::Active) => with_alpha(ACCENT_BLUE, 0.24),
            (true, button::Status::Hovered) => with_alpha(ACCENT_BLUE, 0.32),
            (true, button::Status::Pressed) => with_alpha(ACCENT_BLUE, 0.40),
            (false, button::Status::Active) => BG_ELEVATED,
            (false, button::Status::Hovered) => lighten(BG_ELEVATED, 0.06),
            (false, button::Status::Pressed) => darken(BG_ELEVATED, 0.05),
            (_, button::Status::Disabled) => with_alpha(BG_ELEVATED, 0.4),
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: if selected { TEXT_PRIMARY } else { TEXT_MUTED },
            border: Border {
                color: if selected { ACCENT_BLUE } else { BORDER_SUBTLE },
                width: 1.0,
                radius: Radius::from(999.0),
            },
            ..Default::default()
        }
    }
}

fn with_alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

fn lighten(c: Color, delta: f32) -> Color {
    Color {
        r: (c.r + delta).min(1.0),
        g: (c.g + delta).min(1.0),
        b: (c.b + delta).min(1.0),
        a: c.a,
    }
}

fn darken(c: Color, delta: f32) -> Color {
    Color {
        r: (c.r - delta).max(0.0),
        g: (c.g - delta).max(0.0),
        b: (c.b - delta).max(0.0),
        a: c.a,
    }
}
