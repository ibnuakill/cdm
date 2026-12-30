//! Tema CDM — mode gelap charcoal (ala Mister Download Manager).
//!
//! Flat: tanpa border kotak, sudut 0px, grid tabel tipis, ikon toolbar berwarna
//! per grup (teal / ungu / pink / biru).

use iced::widget::{button, container, progress_bar};
use iced::{Background, Border, Color, Theme};

/// Tema iced untuk widget bawaan (text_input, checkbox, pick_list, scrollbar).
pub fn app_theme() -> Theme {
    Theme::custom(
        "CDM Dark".into(),
        iced::theme::Palette {
            background: BG_ROW(),
            text: TEXT(),
            primary: ACCENT_BLUE(),
            success: ACCENT_GREEN(),
            danger: ACCENT_RED(),
        },
    )
}

// ─── Warna ───────────────────────────────────────────────────────────────────

pub fn BG_MENUBAR() -> Color { Color::from_rgb(0.082, 0.094, 0.106) }
pub fn BG_TOOLBAR() -> Color { Color::from_rgb(0.137, 0.153, 0.165) }
pub fn BG_SIDEBAR() -> Color { Color::from_rgb(0.149, 0.161, 0.173) }
pub fn BG_ROW() -> Color { Color::from_rgb(0.165, 0.176, 0.188) }
pub fn BG_ROW_ALT() -> Color { Color::from_rgb(0.157, 0.169, 0.180) }
pub fn BG_ROW_SELECTED() -> Color { Color::from_rgb(0.180, 0.290, 0.420) }
pub fn BG_HEADER() -> Color { Color::from_rgb(0.204, 0.220, 0.231) }
pub fn BORDER_SUBTLE() -> Color { Color::from_rgb(0.353, 0.369, 0.384) }
pub fn TEXT() -> Color { Color::from_rgb(0.839, 0.851, 0.863) }
pub fn TEXT_DIM() -> Color { Color::from_rgb(0.431, 0.451, 0.467) }
pub fn BG_PANEL() -> Color { Color::from_rgb(0.106, 0.118, 0.129) }
pub fn BG_FIELD() -> Color { Color::from_rgb(0.086, 0.094, 0.102) }
pub fn BG_TRACK() -> Color { Color::from_rgb(0.196, 0.208, 0.220) }

pub fn ACCENT_BLUE() -> Color { Color::from_rgb(0.290, 0.561, 0.831) }
pub fn ACCENT_GREEN() -> Color { Color::from_rgb(0.310, 0.765, 0.631) }
pub fn ACCENT_AMBER() -> Color { Color::from_rgb(0.878, 0.627, 0.290) }
pub fn ACCENT_RED() -> Color { Color::from_rgb(0.878, 0.337, 0.608) }
pub fn BADGE_WEB() -> Color { Color::from_rgb(0.180, 0.545, 0.341) }
pub fn BADGE_TORRENT() -> Color { Color::from_rgb(0.447, 0.337, 0.686) }

/// Garis grid tabel (vertikal antar kolom + horizontal antar baris).
pub fn GRID_LINE() -> Color { Color::from_rgb(0.235, 0.251, 0.263) }

/// Warna ikon toolbar: teal, ungu, pink, biru.
pub fn ICON_TEAL() -> Color { Color::from_rgb(0.310, 0.765, 0.631) }
pub fn ICON_PURPLE() -> Color { Color::from_rgb(0.663, 0.561, 0.878) }
pub fn ICON_PINK() -> Color { Color::from_rgb(0.878, 0.337, 0.608) }
pub fn ICON_BLUE() -> Color { Color::from_rgb(0.290, 0.561, 0.831) }

// ─── Style helpers ───────────────────────────────────────────────────────────

pub fn menubar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_MENUBAR())),
        ..Default::default()
    }
}

pub fn toolbar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_TOOLBAR())),
        ..Default::default()
    }
}

pub fn sidebar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SIDEBAR())),
        ..Default::default()
    }
}

pub fn header_row_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_HEADER())),
        ..Default::default()
    }
}

pub fn row_style(alt: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(if alt { BG_ROW_ALT() } else { BG_ROW() })),
        ..Default::default()
    }
}

pub fn row_selected_style() -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(BG_ROW_SELECTED())),
        ..Default::default()
    }
}

pub fn row_button_style(selected: bool, alt: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let bg = if selected {
            BG_ROW_SELECTED()
        } else if hovered {
            Color::from_rgba(1.0, 1.0, 1.0, 0.04)
        } else if alt {
            BG_ROW_ALT()
        } else {
            BG_ROW()
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if selected { Color::WHITE } else { TEXT() },
            border: Border { color: GRID_LINE(), width: 0.0, radius: 0.0.into() },
            ..Default::default()
        }
    }
}

pub fn statusbar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_TOOLBAR())),
        ..Default::default()
    }
}

pub fn badge_style(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(color)),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 999.0.into() },
        ..Default::default()
    }
}

pub fn toolbar_btn_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let pressed = matches!(status, button::Status::Pressed);
        let hovered = matches!(status, button::Status::Hovered);
        let bg = if active {
            Color { a: 0.22, ..ACCENT_BLUE() }
        } else if pressed {
            Color::from_rgba(1.0, 1.0, 1.0, 0.06)
        } else if hovered {
            Color::from_rgba(1.0, 1.0, 1.0, 0.035)
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::WHITE,
            border: Border { radius: 4.0.into(), ..Default::default() },
            ..Default::default()
        }
    }
}

pub fn sidebar_item_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let bg = if active {
            BG_ROW_SELECTED()
        } else if hovered {
            Color::from_rgba(1.0, 1.0, 1.0, 0.07)
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active { Color::WHITE } else { TEXT() },
            border: Border { radius: 0.0.into(), ..Default::default() },
            ..Default::default()
        }
    }
}

pub fn progress_bar_style(color: Color) -> impl Fn(&Theme) -> progress_bar::Style {
    move |_theme: &Theme| progress_bar::Style {
        background: Background::Color(BG_TRACK()),
        bar: Background::Color(color),
        border: Border { radius: 2.0.into(), ..Default::default() },
    }
}

pub fn error_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color { a: 0.18, ..ACCENT_RED() })),
        text_color: Some(ACCENT_RED()),
        border: Border { color: ACCENT_RED(), width: 1.0, radius: 0.0.into() },
        ..Default::default()
    }
}

pub fn danger_btn_style() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let bg = match status {
            button::Status::Hovered => ACCENT_RED(),
            button::Status::Pressed => Color { a: 0.75, ..ACCENT_RED() },
            _ => Color { a: 0.22, ..ACCENT_RED() },
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if hovered { Color::WHITE } else { ACCENT_RED() },
            border: Border { color: ACCENT_RED(), width: 1.0, radius: 4.0.into() },
            ..Default::default()
        }
    }
}

pub fn menubar_btn_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let bg = if active {
            Color::from_rgba(1.0, 1.0, 1.0, 0.14)
        } else if hovered {
            Color::from_rgba(1.0, 1.0, 1.0, 0.08)
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::WHITE,
            border: Border { radius: 0.0.into(), ..Default::default() },
            ..Default::default()
        }
    }
}

pub fn menu_item_style() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        button::Style {
            background: Some(Background::Color(if hovered {
                Color { a: 0.35, ..ACCENT_BLUE() }
            } else {
                Color::TRANSPARENT
            })),
            text_color: if hovered { Color::WHITE } else { TEXT() },
            border: Border { radius: 0.0.into(), ..Default::default() },
            ..Default::default()
        }
    }
}

pub fn menu_panel_style() -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(BG_PANEL())),
        border: Border {
            color: Color::from_rgb(0.220, 0.235, 0.247),
            width: 1.0,
            radius: 0.0.into(),
        },
        ..Default::default()
    }
}

pub fn modal_style() -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(BG_PANEL())),
        border: Border {
            color: Color::from_rgb(0.220, 0.235, 0.247),
            width: 1.0,
            radius: 0.0.into(),
        },
        ..Default::default()
    }
}

pub fn dim_backdrop() -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.45))),
        ..Default::default()
    }
}

// ─── Widget iced (text_input, checkbox, pick_list, scrollbar) ────────────────

pub fn text_input_style(_theme: &Theme, status: iced::widget::text_input::Status) -> iced::widget::text_input::Style {
    let focused = matches!(status, iced::widget::text_input::Status::Focused { .. });
    iced::widget::text_input::Style {
        background: Background::Color(BG_FIELD()),
        border: Border {
            color: if focused { ACCENT_BLUE() } else { BORDER_SUBTLE() },
            width: 1.0,
            radius: 0.0.into(),
        },
        icon: TEXT_DIM(),
        placeholder: Color { a: 0.75, ..TEXT_DIM() },
        value: TEXT(),
        selection: Color { a: 0.35, ..ACCENT_BLUE() },
    }
}

pub fn checkbox_style(_theme: &Theme, status: iced::widget::checkbox::Status) -> iced::widget::checkbox::Style {
    let (checked, hovered) = match status {
        iced::widget::checkbox::Status::Active { is_checked } => (is_checked, false),
        iced::widget::checkbox::Status::Hovered { is_checked } => (is_checked, true),
        iced::widget::checkbox::Status::Disabled { is_checked } => (is_checked, false),
    };
    iced::widget::checkbox::Style {
        background: if checked {
            Background::Color(ACCENT_BLUE())
        } else {
            Background::Color(BG_FIELD())
        },
        icon_color: Color::WHITE,
        text_color: Some(TEXT()),
        border: Border {
            color: if checked || hovered { ACCENT_BLUE() } else { BORDER_SUBTLE() },
            width: 1.0,
            radius: 0.0.into(),
        },
    }
}

pub fn pick_list_style(_theme: &Theme, status: iced::widget::pick_list::Status) -> iced::widget::pick_list::Style {
    let hovered = matches!(
        status,
        iced::widget::pick_list::Status::Hovered | iced::widget::pick_list::Status::Opened { .. }
    );
    iced::widget::pick_list::Style {
        text_color: TEXT(),
        placeholder_color: TEXT_DIM(),
        handle_color: TEXT_DIM(),
        background: Background::Color(BG_FIELD()),
        border: Border {
            color: if hovered { ACCENT_BLUE() } else { BORDER_SUBTLE() },
            width: 1.0,
            radius: 0.0.into(),
        },
    }
}

pub fn menu_style(_theme: &Theme) -> iced::widget::overlay::menu::Style {
    iced::widget::overlay::menu::Style {
        text_color: TEXT(),
        background: Background::Color(BG_PANEL()),
        border: Border {
            color: Color::from_rgb(0.220, 0.235, 0.247),
            width: 1.0,
            radius: 0.0.into(),
        },
        selected_text_color: Color::WHITE,
        selected_background: Background::Color(ACCENT_BLUE()),
    }
}

pub fn scrollbar_style(
    _theme: &Theme,
    status: iced::widget::scrollable::Status,
) -> iced::widget::scrollable::Style {
    let hovered = matches!(
        status,
        iced::widget::scrollable::Status::Hovered { .. }
            | iced::widget::scrollable::Status::Dragged { .. }
    );
    let rail = iced::widget::scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: iced::widget::scrollable::Scroller {
            color: if hovered {
                Color::from_rgba(1.0, 1.0, 1.0, 0.30)
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.18)
            },
            border: Border::default(),
        },
    };
    iced::widget::scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
    }
}
