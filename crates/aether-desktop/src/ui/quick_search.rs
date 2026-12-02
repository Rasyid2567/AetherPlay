use aether_core::SearchResults;
use iced::widget::{button, column, container, mouse_area, row, scrollable, space, text, text_input, Id};
use iced::{Alignment, Background, Color, Element, Length};

use crate::message::Message;
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::ThumbCache;
use crate::ui::{icon, track_row, Icon};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    query: &str,
    results: &SearchResults,
    selected_idx: usize,
    loading: bool,
    input_id: Id,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let search_input = text_input("Jump to song, artist, or album...", query)
        .id(input_id)
        .on_input(Message::QuickSearchInput)
        .on_submit(Message::QuickSearchConfirm)
        .padding([12, 14])
        .size(15)
        .style(theme::liner_input(pal))
        .width(Length::Fill);

    let header = row![
        icon(Icon::Search, 16.0, pal.accent),
        search_input,
        button(icon(Icon::Close, 15.0, pal.text_secondary))
            .padding(8)
            .style(theme::subtle_button(pal))
            .on_press(Message::CloseQuickSearch),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let mut list = column![].spacing(4);
    if loading {
        list = list.push(
            container(
                text("Searching YouTube Music...")
                    .size(13)
                    .color(pal.text_muted),
            )
            .padding([18, 8]),
        );
    } else if results.tracks.is_empty() {
        let hint = if query.trim().is_empty() {
            "Type to search · ↑/↓ select · Enter play · Esc close"
        } else {
            "No tracks found."
        };
        list = list.push(
            container(text(hint).size(13).color(pal.text_muted)).padding([18, 8]),
        );
    } else {
        for (idx, track) in results.tracks.iter().take(8).enumerate() {
            let highlighted = idx == selected_idx;
            list = list.push(track_row(
                track,
                None,
                highlighted,
                true,
                None,
                Message::PlayTrackList {
                    tracks: results.tracks.clone(),
                    start_index: idx,
                },
                thumbs,
                pal,
            ));
        }
    }

    let modal_card = container(
        column![
            header,
            space().height(10),
            container(space().height(1))
                .width(Length::Fill)
                .style(theme::hairline_rule(pal)),
            space().height(8),
            scrollable(list)
                .height(Length::Shrink)
                .style(theme::liner_scrollable(pal)),
        ]
        .padding(16),
    )
    .width(Length::Fixed(640.0))
    .max_height(490.0)
    .style(theme::modal_container(pal));

    let backdrop = mouse_area(
        container(mouse_area(modal_card).on_press(Message::Noop))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(iced::Padding {
                top: 72.0,
                right: 24.0,
                bottom: 24.0,
                left: 24.0,
            })
            .center_x(Length::Fill)
            .style(|_| container::Style {
                background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.64))),
                ..Default::default()
            }),
    )
    .on_press(Message::CloseQuickSearch);

    backdrop.into()
}
