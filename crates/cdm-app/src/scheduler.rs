//! Scheduler: jadwal mulai/berhenti antrean.

use crate::theme;
use iced::widget::{button, column, container, horizontal_rule, row, text, text_input};
use iced::{Alignment, Element, Length};

#[derive(Debug, Clone)]
pub struct Schedule {
    pub id: u32,
    pub start_time: String, // "HH:MM"
    pub stop_time: String,  // "HH:MM" atau kosong
    pub enabled: bool,
    pub action: String, // "start" | "stop"
    pub last_triggered: String,
}

#[derive(Debug, Clone)]
pub struct SchedulerState {
    pub open: bool,
    pub schedules: Vec<Schedule>,
    pub new_start: String,
    pub new_stop: String,
    pub new_action: String,
    pub next_id: u32,
}

impl Default for SchedulerState {
    fn default() -> Self {
        Self {
            open: false,
            schedules: Vec::new(),
            new_start: "01:00".into(),
            new_stop: String::new(),
            new_action: "start".into(),
            next_id: 1,
        }
    }
}

#[derive(Debug, Clone)]
pub enum SchedulerMessage {
    Open,
    Close,
    NewStartChanged(String),
    NewStopChanged(String),
    NewActionChanged(String),
    Add,
    Toggle(u32),
    Remove(u32),
}

impl SchedulerState {
    pub fn view(&self) -> Element<'_, SchedulerMessage> {
        let label = |s: &'static str| text(s).size(11).color(theme::TEXT_DIM());

        let mut list = column![].spacing(4).width(Length::Fill);
        if self.schedules.is_empty() {
            list = list.push(
                text("Belum ada jadwal. Tambahkan di bawah.")
                    .size(12)
                    .color(theme::TEXT_DIM()),
            );
        }
        for s in &self.schedules {
            let status = if s.enabled { "Aktif" } else { "Nonaktif" };
            list = list.push(
                row![
                    text(format!("{}  \u{2192}  {}", s.start_time, if s.stop_time.is_empty() { "-" } else { &s.stop_time }))
                        .size(12)
                        .width(Length::Fill),
                    text(format!("{}  {}", s.action, status))
                        .size(11)
                        .color(if s.enabled { theme::ACCENT_GREEN() } else { theme::TEXT_DIM() })
                        .width(Length::Fixed(120.0)),
                    button(text(if s.enabled { "Matikan" } else { "Nyalakan" }).size(11))
                        .padding([3, 8])
                        .on_press(SchedulerMessage::Toggle(s.id)),
                    button(text("Hapus").size(11))
                        .padding([3, 8])
                        .style(theme::danger_btn_style())
                        .on_press(SchedulerMessage::Remove(s.id)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }

        let body = column![
            row![
                text("\u{e8b5}").size(18.0).color(theme::ACCENT_BLUE()),
                text("Scheduler").size(14),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            list,
            horizontal_rule(1),
            label("Jadwal baru (format HH:MM)"),
            row![
                text_input("Mulai", &self.new_start)
                    .on_input(SchedulerMessage::NewStartChanged)
                    .padding([6, 8])
                    .size(12)
                    .width(Length::FillPortion(1))
                .style(theme::text_input_style),
                text_input("Berhenti (opsional)", &self.new_stop)
                    .on_input(SchedulerMessage::NewStopChanged)
                    .padding([6, 8])
                    .size(12)
                    .width(Length::FillPortion(1))
                .style(theme::text_input_style),
                iced::widget::pick_list(
                    &["start", "stop"][..],
                    Some(self.new_action.as_str()),
                    |v: &str| SchedulerMessage::NewActionChanged(v.to_string()),
                )
                .style(theme::pick_list_style)
                .menu_style(theme::menu_style)
                .text_size(12)
                .padding([4, 8]),
            ]
            .spacing(8),
            row![
                iced::widget::horizontal_space(),
                button(text("Tambah Jadwal").size(12))
                    .padding([6, 14])
                    .on_press(SchedulerMessage::Add),
                button(text("Tutup").size(12))
                    .padding([6, 14])
                    .on_press(SchedulerMessage::Close),
            ]
            .spacing(8),
        ]
        .spacing(8)
        .width(Length::Fill);

        let card: Element<'_, SchedulerMessage> = container(body)
            .padding(16)
            .width(Length::Fixed(520.0))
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

/// Cek apakah "HH:MM" sekarang cocok dengan jadwal.
pub fn time_matches(hhmm: &str, now_hhmm: &str) -> bool {
    let a = hhmm.trim();
    !a.is_empty() && a == now_hhmm
}

/// Format detik ke "HH:MM".
pub fn fmt_hhmm(secs_since_midnight: u64) -> String {
    let h = (secs_since_midnight / 3600) % 24;
    let m = (secs_since_midnight % 3600) / 60;
    format!("{h:02}:{m:02}")
}
