use std::collections::HashSet;

use aether_core::{HomeSection, ShelfItem, Track};
use iced::widget::{button, column, container, row, scrollable, space, text, Row};
use iced::{Alignment, Color, Element, Length};

use crate::message::{Message, Page};
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::{ThumbCache, ThumbSize};
use crate::ui::{artwork_box, icon, shelf_card, track_row, Icon};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    sections: &[HomeSection],
    recent_tracks: &[Track],
    active_track: Option<&Track>,
    liked_ids: &HashSet<String>,
    loading: bool,
    error: Option<&str>,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let wave_tracks = collect_wave_tracks(recent_tracks, sections);
    let hero_track = active_track
        .or_else(|| recent_tracks.first())
        .or_else(|| wave_tracks.first());

    let hero = build_hero_banner(hero_track, &wave_tracks, loading, thumbs, pal);

    let mut body = column![hero, space().height(20)].spacing(8);

    if let Some(err) = error {
        body = body.push(
            container(
                row![
                    text(format!("Could not load Home feed: {err}"))
                        .size(13)
                        .color(pal.text_secondary),
                    space().width(Length::Fill),
                    button(
                        text("Retry")
                            .size(12)
                            .font(theme::font_medium())
                            .color(pal.text),
                    )
                    .padding([7, 14])
                    .style(theme::pill_button(pal, false))
                    .on_press(Message::RefreshHome),
                ]
                .align_y(Alignment::Center),
            )
            .padding(14)
            .style(theme::card_container(pal)),
        );
    }

    if !recent_tracks.is_empty() {
        let mut recent_row = Row::new().spacing(10);
        for track in recent_tracks.iter().take(12) {
            recent_row = recent_row.push(shelf_card(
                &ShelfItem::Track(track.clone()),
                thumbs,
                pal,
            ));
        }
        body = body.push(section_header("Jump Back In", pal));
        body = body.push(
            scrollable(recent_row)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(4).scroller_width(4),
                ))
                .style(theme::liner_scrollable(pal)),
        );
        body = body.push(space().height(14));
    }

    if loading && sections.is_empty() {
        body = body.push(
            container(
                text("Curating YouTube Music shelves...")
                    .size(14)
                    .color(pal.text_muted),
            )
            .padding([36, 4]),
        );
    } else {
        let mut quick_picks_rendered = false;
        let active_vid = active_track.map(|t| t.video_id.as_str());

        for section in sections {
            let tracks_in_sec: Vec<Track> = section
                .items
                .iter()
                .filter_map(|it| match it {
                    ShelfItem::Track(t) => Some(t.clone()),
                    _ => None,
                })
                .collect();

            // Render the first track-rich shelf as a Liner-style 2-column Quick Picks grid.
            if !quick_picks_rendered && tracks_in_sec.len() >= 4 {
                quick_picks_rendered = true;
                body = body.push(section_header(&section.title, pal));
                body = body.push(quick_picks_grid(
                    &tracks_in_sec,
                    active_vid,
                    liked_ids,
                    thumbs,
                    pal,
                ));
                body = body.push(space().height(16));
                continue;
            }

            let mut shelf_row = Row::new().spacing(10);
            for item in section.items.iter().take(14) {
                shelf_row = shelf_row.push(shelf_card(item, thumbs, pal));
            }
            body = body.push(section_header(&section.title, pal));
            body = body.push(
                scrollable(shelf_row)
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::new().width(4).scroller_width(4),
                    ))
                    .style(theme::liner_scrollable(pal)),
            );
            body = body.push(space().height(16));
        }
    }

    scrollable(
        container(body)
            .padding(iced::Padding {
                top: 12.0,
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

fn section_header<'a>(title: &str, pal: AetherPalette) -> Element<'a, Message> {
    let (title_txt, title_shaping) = theme::safe_text(title);
    text(title_txt)
        .size(19)
        .font(theme::font_bold())
        .shaping(title_shaping)
        .color(pal.text)
        .into()
}

fn build_hero_banner<'a>(
    featured: Option<&Track>,
    wave_tracks: &[Track],
    loading: bool,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let eyebrow = if featured.is_some() {
        "AETHER WAVE · AD-FREE RADIO"
    } else {
        "AETHERPLAY · YOUTUBE MUSIC"
    };

    let (title, subtitle, thumb_url) = if let Some(t) = featured {
        (
            format!("Start with {}", t.title),
            format!(
                "{} · Instant lossless-feel Opus audio & Apple Music lyrics",
                t.artist_display()
            ),
            t.thumbnail_url.as_deref(),
        )
    } else {
        (
            "Your music, weightless.".to_string(),
            "Zero ads, native Vulkan shaders, and real-time syllable-synced lyrics.".to_string(),
            None,
        )
    };

    let play_wave_btn = button(
        row![
            icon(Icon::Play, 14.0, Color::from_rgb8(0x08, 0x08, 0x0B)),
            text(if wave_tracks.is_empty() {
                "Open Search"
            } else {
                "Play Wave"
            })
            .size(13)
            .font(theme::font_semibold()),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    )
    .padding([10, 18])
    .style(theme::white_pill_button())
    .on_press(if wave_tracks.is_empty() {
        Message::Navigate(Page::Search)
    } else {
        Message::PlayTrackList {
            tracks: wave_tracks.to_vec(),
            start_index: 0,
        }
    });

    let refresh_btn = button(
        text(if loading { "Refreshing..." } else { "Refresh Feed" })
            .size(13)
            .font(theme::font_medium())
            .color(pal.text),
    )
    .padding([10, 16])
    .style(theme::pill_button(pal, false))
    .on_press_maybe((!loading).then_some(Message::RefreshHome));

    let (title_txt, title_shaping) = theme::safe_text(&title);
    let (subtitle_txt, subtitle_shaping) = theme::safe_text(&subtitle);
    let left_col = column![
        text(eyebrow)
            .size(11)
            .font(theme::font_semibold())
            .color(pal.accent),
        text(title_txt)
            .size(25)
            .font(theme::font_bold())
            .shaping(title_shaping)
            .color(pal.text),
        text(subtitle_txt)
            .size(13)
            .shaping(subtitle_shaping)
            .color(pal.text_secondary),
        space().height(10),
        row![play_wave_btn, refresh_btn].spacing(10),
    ]
    .spacing(5)
    .width(Length::Fill);

    let right_art: Element<'a, Message> = if let Some(u) = thumb_url {
        artwork_box(thumbs, Some(u), ThumbSize::Small256, 126.0, 16.0, pal)
    } else {
        container(icon(Icon::Logo, 44.0, pal.accent))
            .width(Length::Fixed(126.0))
            .height(Length::Fixed(126.0))
            .center_x(Length::Fixed(126.0))
            .center_y(Length::Fixed(126.0))
            .style(theme::card_container(pal))
            .into()
    };

    container(
        row![left_col, right_art]
            .spacing(24)
            .align_y(Alignment::Center)
            .width(Length::Fill),
    )
    .padding([22, 26])
    .width(Length::Fill)
    .style(theme::hero_card(pal))
    .into()
}

fn quick_picks_grid<'a>(
    tracks: &[Track],
    active_vid: Option<&str>,
    liked_ids: &HashSet<String>,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let slice: Vec<Track> = tracks.iter().take(8).cloned().collect();
    let mid = (slice.len() + 1) / 2;

    let mut col_l = column![].spacing(4).width(Length::Fill);
    let mut col_r = column![].spacing(4).width(Length::Fill);

    for (idx, t) in slice.iter().enumerate() {
        let is_playing = active_vid == Some(t.video_id.as_str());
        let item = track_row(
            t,
            None,
            is_playing,
            true,
            Some(liked_ids.contains(&t.video_id)),
            Message::PlayTrackList {
                tracks: slice.clone(),
                start_index: idx,
            },
            thumbs,
            pal,
        );
        if idx < mid {
            col_l = col_l.push(item);
        } else {
            col_r = col_r.push(item);
        }
    }

    row![col_l, col_r].spacing(14).width(Length::Fill).into()
}

fn collect_wave_tracks(recent: &[Track], sections: &[HomeSection]) -> Vec<Track> {
    let mut out = Vec::new();
    for t in recent.iter().take(6) {
        out.push(t.clone());
    }
    for sec in sections {
        for item in &sec.items {
            if let ShelfItem::Track(t) = item {
                if !out.iter().any(|x| x.video_id == t.video_id) {
                    out.push(t.clone());
                }
            }
            if out.len() >= 20 {
                return out;
            }
        }
    }
    out
}
