//! Dialog Opsi / Pengaturan CDM.

use crate::theme;
use iced::widget::{button, checkbox, column, container, horizontal_rule, row, text, text_input};
use iced::widget::text::LineHeight;
use iced::{Alignment, Element, Length};

#[derive(Debug, Clone)]
pub struct OptionsState {
    pub open: bool,
    pub max_concurrent: String,
    pub speed_limit: String,
    pub torrent_port: String,
    pub confirm_delete: bool,
    pub clipboard_watch: bool,
    pub category_dirs: Vec<(String, String)>,
    /// (host, user_agent, referrer, connections)
    pub site_rules: Vec<(String, String, String, String)>,
}

impl Default for OptionsState {
    fn default() -> Self {
        Self {
            open: false,
            max_concurrent: "3".into(),
            speed_limit: "0".into(),
            torrent_port: "0".into(),
            confirm_delete: true,
            clipboard_watch: true,
            category_dirs: Vec::new(),
            site_rules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum OptionsMessage {
    Open,
    Close,
    MaxConcurrentChanged(String),
    SpeedLimitChanged(String),
    TorrentPortChanged(String),
    ConfirmDeleteToggled(bool),
    ClipboardWatched(bool),
    CategoryDirChanged(String, String),
    SiteRuleChanged(usize, usize, String),
    SiteRuleAdd,
    SiteRuleRemove(usize),
    Save,
}

impl OptionsState {
    pub fn view(&self) -> Element<'_, OptionsMessage> {
        let label = |s: &'static str| text(s).size(11).color(theme::TEXT_DIM());

        let mut body = column![
            row![
                text("\u{f013}").size(18.0).color(theme::ACCENT_BLUE()),
                text("Options").size(14),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            label("Max concurrent downloads"),
            text_input("3", &self.max_concurrent)
                .on_input(OptionsMessage::MaxConcurrentChanged)
                .padding([6, 8])
                .size(12)
            .style(theme::text_input_style),
            label("Speed limit (KB/s, 0 = unlimited)"),
            text_input("0", &self.speed_limit)
                .on_input(OptionsMessage::SpeedLimitChanged)
                .padding([6, 8])
                .size(12)
            .style(theme::text_input_style),
            label("Torrent listen port (0 = random)"),
            text_input("0", &self.torrent_port)
                .on_input(OptionsMessage::TorrentPortChanged)
                .padding([6, 8])
                .size(12)
            .style(theme::text_input_style),
            checkbox("Konfirmasi saat menghapus", self.confirm_delete)
                .on_toggle(OptionsMessage::ConfirmDeleteToggled)
                .size(14)
                .text_size(12)
            .style(theme::checkbox_style),
            checkbox("Pantau URL di clipboard", self.clipboard_watch)
                .on_toggle(OptionsMessage::ClipboardWatched)
                .size(14)
                .text_size(12)
            .style(theme::checkbox_style),
        ]
        .spacing(8)
        .width(Length::Fill);

        if !self.category_dirs.is_empty() {
            body = body.push(horizontal_rule(1));
            body = body.push(label("Folder per kategori"));
            for (cat, dir) in &self.category_dirs {
                body = body.push(
                    row![
                        text(cat.clone()).size(12).width(Length::Fixed(110.0)),
                        text_input("Folder", dir)
                            .on_input(move |v| OptionsMessage::CategoryDirChanged(cat.clone(), v))
                            .padding([5, 8])
                            .size(12)
                        .style(theme::text_input_style),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
        }

        if !self.site_rules.is_empty() {
            body = body.push(horizontal_rule(1));
            body = body.push(label("Aturan per-host (User-Agent / Referer / koneksi)"));
            for (i, (host, ua, referrer, conn)) in self.site_rules.iter().enumerate() {
                body = body.push(
                    column![
                        row![
                            text_input("host (contoh.com)", host)
                                .on_input(move |v| OptionsMessage::SiteRuleChanged(i, 0, v))
                                .padding([4, 6])
                                .size(11)
                                .width(Length::Fill)
                                .style(theme::text_input_style),
                            text_input("koneksi", conn)
                                .on_input(move |v| OptionsMessage::SiteRuleChanged(i, 3, v))
                                .padding([4, 6])
                                .size(11)
                                .width(Length::Fixed(64.0))
                                .style(theme::text_input_style),
                            button(text("X").size(11))
                                .padding([4, 8])
                                .on_press(OptionsMessage::SiteRuleRemove(i)),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        row![
                            text_input("User-Agent (opsional)", ua)
                                .on_input(move |v| OptionsMessage::SiteRuleChanged(i, 1, v))
                                .padding([4, 6])
                                .size(11)
                                .width(Length::Fill)
                                .style(theme::text_input_style),
                            text_input("Referer (opsional)", referrer)
                                .on_input(move |v| OptionsMessage::SiteRuleChanged(i, 2, v))
                                .padding([4, 6])
                                .size(11)
                                .width(Length::Fill)
                                .style(theme::text_input_style),
                        ]
                        .spacing(6),
                    ]
                    .spacing(4),
                );
            }
        }
        body = body.push(
            button(text("+ Tambah aturan host").size(11))
                .padding([5, 10])
                .on_press(OptionsMessage::SiteRuleAdd),
        );

        body = body.push(
            row![
                iced::widget::horizontal_space(),
                button(text("Simpan").size(12))
                    .padding([6, 16])
                    .on_press(OptionsMessage::Save),
                button(text("Tutup").size(12))
                    .padding([6, 14])
                    .on_press(OptionsMessage::Close),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );

        let card: Element<'_, OptionsMessage> = container(body)
            .padding(16)
            .width(Length::Fixed(480.0))
            .style(theme::modal_style())
            .into();

        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::dim_backdrop())
            .into()
    }
}

/// Baris teks seragam untuk dialog.
pub fn info_row(label: &'static str, value: String) -> Element<'static, OptionsMessage> {
    row![
        text(label).size(11).color(theme::TEXT_DIM()).width(Length::Fixed(110.0)),
        text(value).size(12).line_height(LineHeight::Relative(1.2)),
    ]
    .spacing(8)
    .into()
}
