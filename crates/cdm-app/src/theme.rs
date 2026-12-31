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
            background: bg_row(),
            text: text(),
            primary: accent_blue(),
            success: accent_green(),
            danger: accent_red(),
        },
    )
}

// ─── Warna ───────────────────────────────────────────────────────────────────

pub fn bg_menubar() -> Color { Color::from_rgb(0.082, 0.094, 0.106) }
pub fn bg_toolbar() -> Color { Color::from_rgb(0.137, 0.153, 0.165) }
pub fn bg_sidebar() -> Color { Color::from_rgb(0.149, 0.161, 0.173) }
pub fn bg_row() -> Color { Color::from_rgb(0.165, 0.176, 0.188) }
pub fn bg_row_alt() -> Color { Color::from_rgb(0.157, 0.169, 0.180) }
pub fn bg_row_selected() -> Color { Color::from_rgb(0.180, 0.290, 0.420) }
pub fn bg_header() -> Color { Color::from_rgb(0.204, 0.220, 0.231) }
pub fn border_subtle() -> Color { Color::from_rgb(0.353, 0.369, 0.384) }
pub fn text() -> Color { Color::from_rgb(0.839, 0.851, 0.863) }
pub fn text_dim() -> Color { Color::from_rgb(0.431, 0.451, 0.467) }
pub fn bg_panel() -> Color { Color::from_rgb(0.106, 0.118, 0.129) }
pub fn bg_field() -> Color { Color::from_rgb(0.086, 0.094, 0.102) }
pub fn bg_track() -> Color { Color::from_rgb(0.196, 0.208, 0.220) }

pub fn accent_blue() -> Color { Color::from_rgb(0.290, 0.561, 0.831) }
pub fn accent_green() -> Color { Color::from_rgb(0.310, 0.765, 0.631) }
pub fn accent_amber() -> Color { Color::from_rgb(0.878, 0.627, 0.290) }
pub fn accent_red() -> Color { Color::from_rgb(0.878, 0.337, 0.608) }
pub fn badge_web() -> Color { Color::from_rgb(0.180, 0.545, 0.341) }
pub fn badge_torrent() -> Color { Color::from_rgb(0.447, 0.337, 0.686) }

/// Garis grid tabel (vertikal antar kolom + horizontal antar baris).
pub fn grid_line() -> Color { Color::from_rgb(0.235, 0.251, 0.263) }

/// Warna ikon toolbar: teal, ungu, pink, biru.
pub fn icon_teal() -> Color { Color::from_rgb(0.310, 0.765, 0.631) }
pub fn icon_purple() -> Color { Color::from_rgb(0.663, 0.561, 0.878) }
pub fn icon_pink() -> Color { Color::from_rgb(0.878, 0.337, 0.608) }
pub fn icon_blue() -> Color { Color::from_rgb(0.290, 0.561, 0.831) }

// ─── Style helpers ───────────────────────────────────────────────────────────

pub fn menubar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg_menubar())),
        ..Default::default()
    }
}

pub fn toolbar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg_toolbar())),
        ..Default::default()
    }
}

pub fn sidebar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg_sidebar())),
        ..Default::default()
    }
}

pub fn header_row_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg_header())),
        ..Default::default()
    }
}

pub fn row_style(alt: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(if alt { bg_row_alt() } else { bg_row() })),
        ..Default::default()
    }
}

pub fn row_button_style(selected: bool, alt: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let bg = if selected {
            bg_row_selected()
        } else if hovered {
            Color::from_rgba(1.0, 1.0, 1.0, 0.04)
        } else if alt {
            bg_row_alt()
        } else {
            bg_row()
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if selected { Color::WHITE } else { text() },
            border: Border { color: grid_line(), width: 0.0, radius: 0.0.into() },
            ..Default::default()
        }
    }
}

pub fn statusbar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg_toolbar())),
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
            Color { a: 0.22, ..accent_blue() }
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
            bg_row_selected()
        } else if hovered {
            Color::from_rgba(1.0, 1.0, 1.0, 0.07)
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active { Color::WHITE } else { text() },
            border: Border { radius: 0.0.into(), ..Default::default() },
            ..Default::default()
        }
    }
}

pub fn progress_bar_style(color: Color) -> impl Fn(&Theme) -> progress_bar::Style {
    move |_theme: &Theme| progress_bar::Style {
        background: Background::Color(bg_track()),
        bar: Background::Color(color),
        border: Border { radius: 2.0.into(), ..Default::default() },
    }
}

pub fn error_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color { a: 0.18, ..accent_red() })),
        text_color: Some(accent_red()),
        border: Border { color: accent_red(), width: 1.0, radius: 0.0.into() },
        ..Default::default()
    }
}

pub fn danger_btn_style() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let bg = match status {
            button::Status::Hovered => accent_red(),
            button::Status::Pressed => Color { a: 0.75, ..accent_red() },
            _ => Color { a: 0.22, ..accent_red() },
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if hovered { Color::WHITE } else { accent_red() },
            border: Border { color: accent_red(), width: 1.0, radius: 4.0.into() },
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
                Color { a: 0.35, ..accent_blue() }
            } else {
                Color::TRANSPARENT
            })),
            text_color: if hovered { Color::WHITE } else { text() },
            border: Border { radius: 0.0.into(), ..Default::default() },
            ..Default::default()
        }
    }
}

pub fn menu_panel_style() -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(bg_panel())),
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
        background: Some(Background::Color(bg_panel())),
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
        background: Background::Color(bg_field()),
        border: Border {
            color: if focused { accent_blue() } else { border_subtle() },
            width: 1.0,
            radius: 0.0.into(),
        },
        icon: text_dim(),
        placeholder: Color { a: 0.75, ..text_dim() },
        value: text(),
        selection: Color { a: 0.35, ..accent_blue() },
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
            Background::Color(accent_blue())
        } else {
            Background::Color(bg_field())
        },
        icon_color: Color::WHITE,
        text_color: Some(text()),
        border: Border {
            color: if checked || hovered { accent_blue() } else { border_subtle() },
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
        text_color: text(),
        placeholder_color: text_dim(),
        handle_color: text_dim(),
        background: Background::Color(bg_field()),
        border: Border {
            color: if hovered { accent_blue() } else { border_subtle() },
            width: 1.0,
            radius: 0.0.into(),
        },
    }
}

pub fn menu_style(_theme: &Theme) -> iced::widget::overlay::menu::Style {
    iced::widget::overlay::menu::Style {
        text_color: text(),
        background: Background::Color(bg_panel()),
        border: Border {
            color: Color::from_rgb(0.220, 0.235, 0.247),
            width: 1.0,
            radius: 0.0.into(),
        },
        selected_text_color: Color::WHITE,
        selected_background: Background::Color(accent_blue()),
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
