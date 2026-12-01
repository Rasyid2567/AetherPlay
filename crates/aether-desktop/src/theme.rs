use aether_core::AccentPalette;
use iced::font::{Family, Weight};
use iced::gradient::Linear;
use iced::theme::Palette;
use iced::widget::{button, container, scrollable, slider, text, text_input, toggler};
use iced::{Background, Border, Color, Degrees, Font, Gradient, Shadow, Theme, Vector};

pub const UI_FONT_FAMILY: Family = Family::Name("Noto Sans");

pub const fn font_regular() -> Font {
    Font {
        family: UI_FONT_FAMILY,
        weight: Weight::Normal,
        ..Font::DEFAULT
    }
}

pub fn has_non_latin_script(s: &str) -> bool {
    s.chars().any(|c| {
        let u = c as u32;
        matches!(
            u,
            0x0590..=0x06FF
                | 0x0900..=0x0EFF
                | 0x1000..=0x17FF
                | 0x3040..=0x30FF
                | 0x3130..=0x318F
                | 0x3400..=0x4DBF
                | 0x4E00..=0x9FFF
                | 0xAC00..=0xD7AF
                | 0xF900..=0xFAFF
        )
    })
}

/// Strips astral emoji and variation selectors so `cosmic-text` never falls through to
/// scanning every installed system font when rendering `Shaping::Advanced` runs.
pub fn strip_astral_emoji(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            let u = c as u32;
            !(u >= 0x1F000
                || (0x2600..=0x27BF).contains(&u)
                || (0xFE00..=0xFE0F).contains(&u)
                || u == 0x200D)
        })
        .collect()
}

/// Uses `Shaping::Basic` for Latin/Greek/Cyrillic/punctuation (all covered natively
/// by Noto Sans with zero fontdb fallback scanning). Enables `Shaping::Advanced` only
/// for real non-Latin human scripts while stripping astral emoji/variation selectors
/// so cosmic-text never falls through to scanning every installed Nerd Font.
pub fn safe_text(s: &str) -> (String, text::Shaping) {
    if has_non_latin_script(s) {
        (strip_astral_emoji(s), text::Shaping::Advanced)
    } else {
        (s.to_string(), text::Shaping::Basic)
    }
}

pub const fn font_medium() -> Font {
    Font {
        family: UI_FONT_FAMILY,
        weight: Weight::Medium,
        ..Font::DEFAULT
    }
}

pub const fn font_semibold() -> Font {
    Font {
        family: UI_FONT_FAMILY,
        weight: Weight::Bold,
        ..Font::DEFAULT
    }
}

pub const fn font_bold() -> Font {
    Font {
        family: UI_FONT_FAMILY,
        weight: Weight::Bold,
        ..Font::DEFAULT
    }
}

/// Liner-inspired translucent glass dark palette with cover-art atmosphere.
#[derive(Debug, Clone, Copy)]
pub struct AetherPalette {
    pub bg: Color,
    pub elevated: Color,
    pub border: Color,
    pub border_strong: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_soft: Color,
}

impl AetherPalette {
    /// Builds a Liner-inspired obsidian & glass palette from extracted cover-art colors.
    pub fn build(extracted: &AccentPalette, dynamic_accent: bool) -> Self {
        let accent = if dynamic_accent {
            Color::from_rgb(extracted.accent[0], extracted.accent[1], extracted.accent[2])
        } else {
            Color::from_rgb8(0xE8, 0xE8, 0xEF)
        };
        let accent_soft = Color { a: 0.16, ..accent };

        Self {
            bg: Color::from_rgb8(0x08, 0x08, 0x0B),
            elevated: Color::from_rgba(0.095, 0.095, 0.130, 0.84),
            border: Color::from_rgba(1.0, 1.0, 1.0, 0.07),
            border_strong: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
            text: Color::from_rgb8(0xF6, 0xF6, 0xF9),
            text_secondary: Color::from_rgba(0.94, 0.94, 0.97, 0.64),
            text_muted: Color::from_rgba(0.92, 0.92, 0.96, 0.38),
            accent,
            accent_soft,
        }
    }

    pub fn iced_theme(&self) -> Theme {
        Theme::custom(
            "AetherPlay Glass",
            Palette {
                background: self.bg,
                text: self.text,
                primary: self.accent,
                success: Color::from_rgb8(0x4A, 0xDE, 0x80),
                warning: Color::from_rgb8(0xFB, 0xBF, 0x24),
                danger: Color::from_rgb8(0xF8, 0x71, 0x71),
            },
        )
    }
}

pub fn transparent_container(pal: AetherPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: None,
        text_color: Some(pal.text),
        ..Default::default()
    }
}

pub fn glass_sidebar(pal: AetherPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.042, 0.042, 0.058, 0.62))),
        text_color: Some(pal.text),
        ..Default::default()
    }
}

pub fn floating_player_dock(pal: AetherPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.068, 0.068, 0.095, 0.88))),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.10),
            width: 1.0,
            radius: 18.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.55),
            offset: Vector::new(0.0, 10.0),
            blur_radius: 32.0,
        },
        text_color: Some(pal.text),
        snap: true,
    }
}

pub fn floating_glass_panel(pal: AetherPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.060, 0.060, 0.086, 0.82))),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.085),
            width: 1.0,
            radius: 16.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.42),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 24.0,
        },
        text_color: Some(pal.text),
        snap: true,
    }
}

pub fn hero_card(pal: AetherPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| {
        let grad = Linear::new(Degrees(132.0))
            .add_stop(0.0, Color { a: 0.22, ..pal.accent })
            .add_stop(0.55, Color::from_rgba(0.08, 0.08, 0.12, 0.78))
            .add_stop(1.0, Color::from_rgba(0.05, 0.05, 0.075, 0.88));
        container::Style {
            background: Some(Background::Gradient(Gradient::Linear(grad))),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.10),
                width: 1.0,
                radius: 20.0.into(),
            },
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
                offset: Vector::new(0.0, 12.0),
                blur_radius: 30.0,
            },
            text_color: Some(pal.text),
            snap: true,
        }
    }
}

pub fn card_container(pal: AetherPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.038))),
        border: Border {
            color: pal.border,
            width: 1.0,
            radius: 16.0.into(),
        },
        text_color: Some(pal.text),
        ..Default::default()
    }
}

pub fn modal_container(pal: AetherPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.075, 0.075, 0.105, 0.94))),
        border: Border {
            color: pal.border_strong,
            width: 1.0,
            radius: 18.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.72),
            offset: Vector::new(0.0, 20.0),
            blur_radius: 48.0,
        },
        text_color: Some(pal.text),
        snap: true,
    }
}

pub fn toast_pill(pal: AetherPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.08))),
        border: Border {
            color: Color { a: 0.35, ..pal.accent },
            width: 1.0,
            radius: 999.0.into(),
        },
        text_color: Some(pal.text),
        ..Default::default()
    }
}

pub fn hairline_rule(pal: AetherPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(pal.border)),
        ..Default::default()
    }
}

pub fn nav_button(pal: AetherPalette, active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = if active {
            Color::from_rgba(1.0, 1.0, 1.0, 0.09)
        } else if matches!(status, button::Status::Hovered | button::Status::Pressed) {
            Color::from_rgba(1.0, 1.0, 1.0, 0.045)
        } else {
            Color::TRANSPARENT
        };
        let fg = if active { pal.text } else { pal.text_secondary };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: Border {
                color: if active {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.08)
                } else {
                    Color::TRANSPARENT
                },
                width: if active { 1.0 } else { 0.0 },
                radius: 10.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn subtle_button(pal: AetherPalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = match status {
            button::Status::Hovered => Color::from_rgba(1.0, 1.0, 1.0, 0.08),
            button::Status::Pressed => Color::from_rgba(1.0, 1.0, 1.0, 0.12),
            _ => Color::TRANSPARENT,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: pal.text,
            border: Border {
                radius: 999.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn glass_icon_button(pal: AetherPalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = match status {
            button::Status::Hovered => Color::from_rgba(1.0, 1.0, 1.0, 0.11),
            button::Status::Pressed => Color::from_rgba(1.0, 1.0, 1.0, 0.15),
            _ => Color::from_rgba(1.0, 1.0, 1.0, 0.05),
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: pal.text,
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.07),
                width: 1.0,
                radius: 999.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn row_button(pal: AetherPalette, active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = if active {
            Color::from_rgba(1.0, 1.0, 1.0, 0.085)
        } else {
            match status {
                button::Status::Hovered => Color::from_rgba(1.0, 1.0, 1.0, 0.055),
                button::Status::Pressed => Color::from_rgba(1.0, 1.0, 1.0, 0.09),
                _ => Color::TRANSPARENT,
            }
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active { pal.accent } else { pal.text },
            border: Border {
                color: if active {
                    Color { a: 0.25, ..pal.accent }
                } else {
                    Color::TRANSPARENT
                },
                width: if active { 1.0 } else { 0.0 },
                radius: 10.0.into(),
            },
            ..Default::default()
        }
    }
}

/// Liner "Glass, not boxes" shelf card: completely frameless at rest, soft glass on hover.
pub fn frameless_card_button(pal: AetherPalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let (bg, border_color) = match status {
            button::Status::Hovered => (
                Color::from_rgba(1.0, 1.0, 1.0, 0.055),
                Color::from_rgba(1.0, 1.0, 1.0, 0.09),
            ),
            button::Status::Pressed => (
                Color::from_rgba(1.0, 1.0, 1.0, 0.085),
                Color::from_rgba(1.0, 1.0, 1.0, 0.12),
            ),
            _ => (Color::TRANSPARENT, Color::TRANSPARENT),
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: pal.text,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 14.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn white_circle_button() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = match status {
            button::Status::Hovered => Color::from_rgb8(0xE8, 0xE8, 0xEF),
            button::Status::Pressed => Color::from_rgb8(0xD4, 0xD4, 0xDF),
            _ => Color::WHITE,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::from_rgb8(0x08, 0x08, 0x0B),
            border: Border {
                radius: 999.0.into(),
                ..Default::default()
            },
            shadow: Shadow {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
                offset: Vector::new(0.0, 4.0),
                blur_radius: 14.0,
            },
            ..Default::default()
        }
    }
}

pub fn white_pill_button() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = match status {
            button::Status::Hovered => Color::from_rgb8(0xEC, 0xEC, 0xF3),
            button::Status::Pressed => Color::from_rgb8(0xD6, 0xD6, 0xE2),
            _ => Color::WHITE,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::from_rgb8(0x08, 0x08, 0x0B),
            border: Border {
                radius: 999.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn pill_button(pal: AetherPalette, active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = if active {
            Color::WHITE
        } else if matches!(status, button::Status::Hovered) {
            Color::from_rgba(1.0, 1.0, 1.0, 0.11)
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, 0.055)
        };
        let fg = if active {
            Color::from_rgb8(0x08, 0x08, 0x0B)
        } else {
            pal.text_secondary
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: Border {
                color: if active { Color::TRANSPARENT } else { pal.border },
                width: 1.0,
                radius: 999.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn lyric_line_button_focused(
    pal: AetherPalette,
    focus: f32,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let f = focus.clamp(0.0, 1.0);
    let rest_bg_alpha = 0.065 * f;
    let rest_border_alpha = 0.11 * f;
    let accent = pal.accent;
    move |_, status| {
        let (bg, border_color) = match status {
            button::Status::Hovered => (
                Color::from_rgba(1.0, 1.0, 1.0, 0.09_f32.max(rest_bg_alpha + 0.025)),
                Color::from_rgba(1.0, 1.0, 1.0, 0.14_f32.max(rest_border_alpha)),
            ),
            button::Status::Pressed => (
                Color::from_rgba(1.0, 1.0, 1.0, 0.13),
                Color::from_rgba(accent.r, accent.g, accent.b, 0.28),
            ),
            _ => (
                Color::from_rgba(1.0, 1.0, 1.0, rest_bg_alpha),
                Color::from_rgba(1.0, 1.0, 1.0, rest_border_alpha),
            ),
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::WHITE,
            border: Border {
                color: border_color,
                width: if f > 0.05 || matches!(status, button::Status::Hovered | button::Status::Pressed) {
                    1.0
                } else {
                    0.0
                },
                radius: 16.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn slim_slider(pal: AetherPalette) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |_, status| {
        let active = matches!(status, slider::Status::Hovered | slider::Status::Dragged);
        let radius = if active { 5.0 } else { 0.0 };
        slider::Style {
            rail: slider::Rail {
                backgrounds: (
                    Background::Color(if active { pal.accent } else { Color::WHITE }),
                    Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.15)),
                ),
                width: if active { 4.0 } else { 3.0 },
                border: Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle { radius },
                background: Background::Color(Color::WHITE),
                border_width: 0.0,
                border_color: Color::TRANSPARENT,
            },
        }
    }
}

pub fn liner_input(pal: AetherPalette) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        text_input::Style {
            background: Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.055)),
            border: Border {
                color: if focused {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.24)
                } else {
                    pal.border
                },
                width: 1.0,
                radius: 12.0.into(),
            },
            icon: pal.text_muted,
            placeholder: pal.text_muted,
            value: pal.text,
            selection: pal.accent_soft,
        }
    }
}

pub fn liner_scrollable(pal: AetherPalette) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |_, status| {
        let scroller_color = match status {
            scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. } => {
                Color::from_rgba(1.0, 1.0, 1.0, 0.24)
            }
            _ => Color::from_rgba(1.0, 1.0, 1.0, 0.08),
        };
        let rail = scrollable::Rail {
            background: None,
            border: Border::default(),
            scroller: scrollable::Scroller {
                background: Background::Color(scroller_color),
                border: Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
            },
        };
        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: rail,
            horizontal_rail: rail,
            gap: None,
            auto_scroll: scrollable::AutoScroll {
                background: Background::Color(pal.elevated),
                border: Border {
                    color: pal.border,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                shadow: Shadow::default(),
                icon: pal.text,
            },
        }
    }
}

pub fn liner_toggler(pal: AetherPalette) -> impl Fn(&Theme, toggler::Status) -> toggler::Style {
    move |_, status| {
        let is_toggled = match status {
            toggler::Status::Active { is_toggled }
            | toggler::Status::Hovered { is_toggled }
            | toggler::Status::Disabled { is_toggled } => is_toggled,
        };
        toggler::Style {
            background: Background::Color(if is_toggled {
                Color::WHITE
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.14)
            }),
            background_border_width: 1.0,
            background_border_color: Color::TRANSPARENT,
            foreground: Background::Color(if is_toggled {
                Color::from_rgb8(0x08, 0x08, 0x0B)
            } else {
                pal.text
            }),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
            text_color: Some(pal.text),
            border_radius: Some(999.0.into()),
            padding_ratio: 0.16,
        }
    }
}
