use std::collections::HashSet;

use aether_core::CollectionDetail;
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Color, Element, Length};

use crate::message::Message;
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::{ThumbCache, ThumbSize};
use crate::ui::{artwork_box, icon, track_row, Icon};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    detail: Option<&CollectionDetail>,
    loading: bool,
    error: Option<&str>,
    active_video_id: Option<&str>,
    liked_ids: &HashSet<String>,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    if loading && detail.is_none() {
        return container(
            text("Loading collection...")
                .size(15)
                .font(theme::font_medium())
                .color(pal.text_muted),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into();
    }

    if let Some(err) = error {
        return container(
            text(format!("Failed to load collection: {err}"))
                .size(14)
                .color(pal.text_secondary),
        )
        .padding(28)
        .into();
    }

    let Some(col) = detail else {
        return container(text("No collection selected").size(14).color(pal.text_muted))
            .padding(28)
            .into();
    };

    let cover = artwork_box(
        thumbs,
        col.thumbnail_url.as_deref(),
        ThumbSize::Large600,
        184.0,
        16.0,
        pal,
    );

    let play_all = button(
        row![
            icon(Icon::Play, 14.0, Color::from_rgb8(0x08, 0x08, 0x0B)),
            text("Play All").size(13).font(theme::font_semibold()),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    )
    .padding([10, 18])
    .style(theme::white_pill_button())
    .on_press_maybe((!col.tracks.is_empty()).then(|| Message::PlayTrackList {
        tracks: col.tracks.clone(),
        start_index: 0,
    }));

    let queue_all = button(
        row![
            icon(Icon::Plus, 14.0, pal.text),
            text("Add to Queue")
                .size(13)
                .font(theme::font_medium())
                .color(pal.text),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([10, 16])
    .style(theme::pill_button(pal, false))
    .on_press_maybe((!col.tracks.is_empty()).then(|| Message::EnqueueTracks(col.tracks.clone())));

    let (col_title, col_title_shaping) = theme::safe_text(&col.title);
    let (col_subtitle, col_subtitle_shaping) = theme::safe_text(&col.subtitle);
    let mut info_col = column![
        text(col_title)
            .size(28)
            .font(theme::font_bold())
            .shaping(col_title_shaping)
            .color(pal.text),
        text(col_subtitle)
            .size(14)
            .font(theme::font_medium())
            .shaping(col_subtitle_shaping)
            .color(pal.text_secondary),
        text(format!("{} tracks", col.tracks.len()))
            .size(12)
            .color(pal.text_muted),
    ]
    .spacing(5);

    if let Some(desc) = &col.description {
        if !desc.is_empty() {
            let d = crate::ui::truncate_chars(desc, 140);
            let (d_txt, d_shaping) = theme::safe_text(&d);
            info_col = info_col.push(
                text(d_txt)
                    .size(12)
                    .shaping(d_shaping)
                    .color(pal.text_muted),
            );
        }
    }
    info_col = info_col.push(space().height(10));
    info_col = info_col.push(row![play_all, queue_all].spacing(10));

    let header = container(
        row![cover, info_col]
            .spacing(24)
            .align_y(Alignment::End),
    )
    .padding(20)
    .width(Length::Fill)
    .style(theme::hero_card(pal));

    let mut track_list = column![].spacing(4);
    for (idx, t) in col.tracks.iter().enumerate() {
        let is_playing = active_video_id == Some(t.video_id.as_str());
        track_list = track_list.push(track_row(
            t,
            Some(idx),
            is_playing,
            true,
            Some(liked_ids.contains(&t.video_id)),
            Message::PlayTrackList {
                tracks: col.tracks.clone(),
                start_index: idx,
            },
            thumbs,
            pal,
        ));
    }

    scrollable(
        container(
            column![
                header,
                space().height(16),
                track_list,
            ]
            .spacing(4),
        )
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
