//! Dialog Opsi / Pengaturan CDM.

use crate::theme;
use iced::widget::{button, checkbox, column, container, horizontal_rule, row, text, text_input};
use iced::{Alignment, Element, Length};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProxyChoice {
    #[default]
    System,
    Direct,
    Manual,
}

impl ProxyChoice {
    pub const ALL: [Self; 3] = [Self::System, Self::Direct, Self::Manual];
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Use system settings",
            Self::Direct => "No proxy",
            Self::Manual => "Manual proxy",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Direct => "direct",
            Self::Manual => "manual",
        }
    }
    pub fn from_key(s: Option<&str>) -> Self {
        match s.map(str::trim).unwrap_or("").to_ascii_lowercase().as_str() {
            "direct" => Self::Direct,
            "manual" => Self::Manual,
            _ => Self::System,
        }
    }
}

impl std::fmt::Display for ProxyChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone)]
pub struct OptionsState {
    pub open: bool,
    pub max_concurrent: String,
    pub speed_limit: String,
    pub torrent_port: String,
    pub confirm_delete: bool,
    pub clipboard_watch: bool,
    pub proxy: ProxyChoice,
    pub proxy_url: String,
    pub proxy_bypass: String,
    /// Info proxy sistem yang terbaca saat dialog dibuka ("Get System").
    pub system_proxy_info: String,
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
            proxy: ProxyChoice::System,
            proxy_url: String::new(),
            proxy_bypass: String::new(),
            system_proxy_info: String::new(),
            category_dirs: Vec::new(),
            site_rules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum OptionsMessage {
    Close,
    MaxConcurrentChanged(String),
    SpeedLimitChanged(String),
    TorrentPortChanged(String),
    ConfirmDeleteToggled(bool),
    ClipboardWatched(bool),
    ProxyChanged(ProxyChoice),
    ProxyUrlChanged(String),
    ProxyBypassChanged(String),
    ProxyGetSystem,
    CategoryDirChanged(String, String),
    SiteRuleChanged(usize, usize, String),
    SiteRuleAdd,
    SiteRuleRemove(usize),
    Save,
}

impl OptionsState {
    pub fn view(&self) -> Element<'_, OptionsMessage> {
        let label = |s: &'static str| text(s).size(11).color(theme::text_dim());

        let mut body = column![
            row![
                text("\u{f013}").size(18.0).color(theme::accent_blue()),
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
            horizontal_rule(1),
            label("Proxy"),
            row![
                iced::widget::pick_list(
                    &ProxyChoice::ALL[..],
                    Some(self.proxy),
                    OptionsMessage::ProxyChanged,
                )
                .text_size(12)
                .padding([4, 8])
                .width(Length::Fill)
                .style(theme::pick_list_style)
                .menu_style(theme::menu_style),
                button(text("Get System").size(11))
                    .padding([5, 10])
                    .on_press(OptionsMessage::ProxyGetSystem),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(8)
        .width(Length::Fill);

        if !self.system_proxy_info.is_empty() {
            body = body.push(
                text(format!("Proxy sistem: {}", self.system_proxy_info))
                    .size(11)
                    .color(theme::text_dim()),
            );
        }

        if self.proxy == ProxyChoice::Manual {
            body = body.push(label("Proxy URL (mis. http://127.0.0.1:8080, socks5://host:1080)"));
            body = body.push(
                text_input("http://host:port", &self.proxy_url)
                    .on_input(OptionsMessage::ProxyUrlChanged)
                    .padding([6, 8])
                    .size(12)
                    .style(theme::text_input_style),
            );
            body = body.push(label("Bypass (host dipisah koma/titik-koma, mis. localhost,*.local)"));
            body = body.push(
                text_input("localhost,127.0.0.1", &self.proxy_bypass)
                    .on_input(OptionsMessage::ProxyBypassChanged)
                    .padding([6, 8])
                    .size(12)
                    .style(theme::text_input_style),
            );
        }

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

