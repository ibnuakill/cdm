//! Dialog Preview: tampilkan info file / isi torrent sebelum diunduh.

use crate::theme;
use crate::format::format_bytes;
use iced::widget::{button, column, container, horizontal_rule, row, scrollable, text};
use iced::{Alignment, Element, Length};

#[derive(Debug, Clone)]
pub struct PreviewItem {
    pub name: String,
    pub size: Option<u64>,
    pub kind: String,
}

#[derive(Debug, Clone, Default)]
pub struct PreviewState {
    pub open: bool,
    pub title: String,
    pub subtitle: String,
    pub items: Vec<PreviewItem>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum PreviewMessage {
    Close,
}

impl PreviewState {
    pub fn view(&self) -> Element<'_, PreviewMessage> {
        let mut body = column![
            row![
                text("\u{e24d}").size(18.0).color(theme::ACCENT_BLUE()),
                text(self.title.clone()).size(14),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            text(self.subtitle.clone()).size(11).color(theme::TEXT_DIM()),
        ]
        .spacing(8)
        .width(Length::Fill);

        if let Some(err) = &self.error {
            body = body.push(text(err.clone()).size(12).color(theme::ACCENT_RED()));
        }

        if self.items.is_empty() {
            body = body.push(
                text("Tidak ada detail untuk ditampilkan.")
                    .size(12)
                    .color(theme::TEXT_DIM()),
            );
        } else {
            let mut list = column![].spacing(4).width(Length::Fill);
            for it in &self.items {
                list = list.push(
                    row![
                        text(it.kind.clone())
                            .size(10)
                            .color(theme::TEXT_DIM())
                            .width(Length::Fixed(64.0)),
                        text(it.name.clone()).size(12).width(Length::Fill),
                        text(it.size.map(format_bytes).unwrap_or_else(|| "--".into()))
                            .size(12)
                            .color(theme::TEXT_DIM())
                            .width(Length::Fixed(90.0)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
            body = body.push(scrollable(list).height(Length::Fixed(220.0)).style(theme::scrollbar_style));
        }

        body = body.push(
            row![
                iced::widget::horizontal_space(),
                button(text("Tutup").size(12))
                    .padding([6, 16])
                    .on_press(PreviewMessage::Close),
            ]
            .align_y(Alignment::Center),
        );

        let card: Element<'_, PreviewMessage> = container(body)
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
