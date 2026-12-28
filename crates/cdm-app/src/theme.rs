use iced::{Background, Border, Color, Theme};
use iced::widget::{button, container, progress_bar};

pub const BG_TOOLBAR: Color = Color::from_rgb(0.137, 0.149, 0.173);
pub const BG_SIDEBAR: Color = Color::from_rgb(0.118, 0.129, 0.149);
pub const BG_ROW: Color = Color::from_rgb(0.133, 0.145, 0.165);
pub const BG_ROW_ALT: Color = Color::from_rgb(0.118, 0.129, 0.149);
pub const BG_ROW_SELECTED: Color = Color::from_rgb(0.169, 0.247, 0.361);
pub const BG_HEADER: Color = Color::from_rgb(0.106, 0.118, 0.137);
pub const BORDER_SUBTLE: Color = Color::from_rgb(0.2, 0.22, 0.26);
pub const TEXT_DIM: Color = Color::from_rgb(0.65, 0.68, 0.73);

pub const ACCENT_BLUE: Color = Color::from_rgb(0.26, 0.55, 0.96);
pub const ACCENT_GREEN: Color = Color::from_rgb(0.22, 0.78, 0.50);
pub const ACCENT_AMBER: Color = Color::from_rgb(0.95, 0.68, 0.22);
pub const ACCENT_RED: Color = Color::from_rgb(0.88, 0.32, 0.34);
pub const BADGE_WEB: Color = Color::from_rgb(0.22, 0.65, 0.35);
pub const BADGE_TORRENT: Color = Color::from_rgb(0.55, 0.35, 0.85);

pub const BG_MENUBAR: Color = Color::from_rgb(0.098, 0.110, 0.129);

pub fn menubar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_MENUBAR)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 0.0.into(),
        },
        ..Default::default()
    }
}

pub fn toolbar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_TOOLBAR)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 0.0,
            radius: 0.0.into(),
        },
        ..Default::default()
    }
}

pub fn sidebar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SIDEBAR)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 0.0.into(),
        },
        ..Default::default()
    }
}

pub fn header_row_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_HEADER)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 0.0,
            radius: 0.0.into(),
        },
        ..Default::default()
    }
}

pub fn row_style(alt: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(if alt { BG_ROW_ALT } else { BG_ROW })),
        ..Default::default()
    }
}

pub fn row_selected_style() -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(BG_ROW_SELECTED)),
        ..Default::default()
    }
}

pub fn statusbar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_TOOLBAR)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 0.0,
            radius: 0.0.into(),
        },
        ..Default::default()
    }
}

pub fn badge_style(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 3.0.into(),
        },
        ..Default::default()
    }
}

pub fn toolbar_btn_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let bg = if active {
            Color { a: 0.25, ..ACCENT_BLUE }
        } else if matches!(status, button::Status::Hovered) {
            Color::from_rgba(1.0, 1.0, 1.0, 0.08)
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::WHITE,
            border: Border {
                radius: 6.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn sidebar_item_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let bg = if active {
            BG_ROW_SELECTED
        } else if matches!(status, button::Status::Hovered) {
            Color::from_rgba(1.0, 1.0, 1.0, 0.07)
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

pub fn progress_bar_style(color: Color) -> impl Fn(&Theme) -> progress_bar::Style {
    move |_theme: &Theme| progress_bar::Style {
        background: Background::Color(Color::from_rgb(0.18, 0.20, 0.25)),
        bar: Background::Color(color),
        border: Border {
            radius: 2.0.into(),
            ..Default::default()
        },
    }
}

pub fn error_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color { a: 0.18, ..ACCENT_RED })),
        text_color: Some(ACCENT_RED),
        border: Border { color: ACCENT_RED, width: 1.0, radius: 4.0.into() },
        ..Default::default()
    }
}

pub fn danger_btn_style() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let bg = match status {
            button::Status::Hovered => ACCENT_RED,
            button::Status::Pressed => Color { a: 0.75, ..ACCENT_RED },
            _ => Color { a: 0.22, ..ACCENT_RED },
        };
        let fg = match status {
            button::Status::Hovered => Color::WHITE,
            _ => ACCENT_RED,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: Border { color: ACCENT_RED, width: 1.0, radius: 4.0.into() },
            ..Default::default()
        }
    }
}

pub fn menubar_btn_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let bg = if active {
            Color::from_rgba(1.0, 1.0, 1.0, 0.14)
        } else if matches!(status, button::Status::Hovered) {
            Color::from_rgba(1.0, 1.0, 1.0, 0.08)
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::WHITE,
            border: Border { radius: 3.0.into(), ..Default::default() },
            ..Default::default()
        }
    }
}

pub fn menu_item_style() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status| {
        let bg = if matches!(status, button::Status::Hovered) {
            Color { a: 0.35, ..ACCENT_BLUE }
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

pub fn menu_panel_style() -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(Color::from_rgb(0.16, 0.175, 0.205))),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 4.0.into(),
        },
        shadow: iced::Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
            offset: iced::Vector::new(0.0, 3.0),
            blur_radius: 8.0,
        },
        ..Default::default()
    }
}

pub fn modal_style() -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        background: Some(Background::Color(Color::from_rgb(0.16, 0.175, 0.205))),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 6.0.into(),
        },
        shadow: iced::Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.5),
            offset: iced::Vector::new(0.0, 4.0),
            blur_radius: 14.0,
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
