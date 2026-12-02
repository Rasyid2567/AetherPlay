use std::collections::HashSet;

use aether_core::{SearchFilter, SearchResults};
use iced::widget::{button, column, container, row, scrollable, space, text, text_input, Id, Row};
use iced::{Alignment, Element, Length};

use crate::message::Message;
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::ThumbCache;
use crate::ui::{shelf_card, track_row};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    query: &str,
    filter: SearchFilter,
    results: &SearchResults,
    loading: bool,
    error: Option<&str>,
    active_video_id: Option<&str>,
    liked_ids: &HashSet<String>,
    input_id: Id,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let search_bar = row![
        text_input("Search songs, artists, albums, playlists...", query)
            .id(input_id)
            .on_input(Message::SearchInput)
            .on_submit(Message::SearchSubmit)
            .padding([11, 16])
            .size(14)
            .style(theme::liner_input(pal))
            .width(Length::Fill),
        button(
            text(if loading { "Searching..." } else { "Search" })
                .size(13)
                .font(theme::font_semibold()),
        )
        .padding([11, 18])
        .style(theme::white_pill_button())
        .on_press(Message::SearchSubmit),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let mut chips = Row::new().spacing(8);
    for f in SearchFilter::ALL {
        chips = chips.push(
            button(text(f.label()).size(12).font(theme::font_medium()))
                .padding([7, 14])
                .style(theme::pill_button(pal, f == filter))
                .on_press(Message::SearchFilterChanged(f)),
        );
    }

    let mut body = column![
        text("Search")
            .size(26)
            .font(theme::font_bold())
            .color(pal.text),
        search_bar,
        chips,
        space().height(6),
    ]
    .spacing(12);

    if let Some(err) = error {
        body = body.push(
            container(
                text(format!("Search error: {err}"))
                    .size(13)
                    .color(pal.text_secondary),
            )
            .padding(14)
            .style(theme::card_container(pal)),
        );
    }

    if !results.tracks.is_empty() {
        let mut tracks_col = column![
            text("Songs & Videos")
                .size(18)
                .font(theme::font_bold())
                .color(pal.text),
        ]
        .spacing(6);
        for (idx, track) in results.tracks.iter().enumerate() {
            let is_playing = active_video_id == Some(track.video_id.as_str());
            tracks_col = tracks_col.push(track_row(
                track,
                None,
                is_playing,
                true,
                Some(liked_ids.contains(&track.video_id)),
                Message::PlayTrackList {
                    tracks: results.tracks.clone(),
                    start_index: idx,
                },
                thumbs,
                pal,
            ));
        }
        body = body.push(tracks_col);
    }

    for (heading, items) in [
        ("Albums", &results.albums),
        ("Artists", &results.artists),
        ("Playlists", &results.playlists),
    ] {
        if items.is_empty() {
            continue;
        }
        let mut shelf = Row::new().spacing(10);
        for item in items.iter().take(12) {
            shelf = shelf.push(shelf_card(item, thumbs, pal));
        }
        body = body.push(
            column![
                space().height(10),
                text(heading)
                    .size(18)
                    .font(theme::font_bold())
                    .color(pal.text),
                scrollable(shelf)
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::new().width(4).scroller_width(4),
                    ))
                    .style(theme::liner_scrollable(pal)),
            ]
            .spacing(8),
        );
    }

    if !loading
        && results.tracks.is_empty()
        && results.albums.is_empty()
        && results.artists.is_empty()
        && results.playlists.is_empty()
    {
        let hint = if query.trim().is_empty() {
            "Type to search YouTube Music — instant, ad-free audio."
        } else {
            "No results matched your search."
        };
        body = body.push(container(text(hint).size(14).color(pal.text_muted)).padding([28, 4]));
    }

    scrollable(
        container(body)
            .padding(iced::Padding {
                top: 14.0,
                right: 26.0,
                bottom: 24.0,
                left: 26.0,
            })
            .width(Length::Fill),
    )
        .height(Length::Fill)
        .width(Length::Fill)
        .style(theme::liner_scrollable(pal))
        .into()
}
