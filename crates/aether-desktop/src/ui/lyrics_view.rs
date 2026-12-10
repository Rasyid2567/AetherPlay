use aether_core::Track;
use aether_lyrics::{LyricsDocument, SyncLevel};
use iced::gradient::{self, Linear};
use iced::widget::{button, column, container, row, space, stack, text};
use iced::{Alignment, Background, Color, Degrees, Element, Length, Padding};

use crate::message::Message;
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::{ThumbCache, ThumbSize};
use crate::ui::{apple_lyrics_widget, artwork_box, icon, lyrics_shader, Icon};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    track: Option<&Track>,
    lyrics: Option<&'a LyricsDocument>,
    loading: bool,
    pos_ms: u64,
    lyrics_offset_ms: i64,
    lyrics_auto_syncing: bool,
    anim_time: f32,
    mesh_colors: [[f32; 3]; 4],
    low_power: bool,
    romanization: bool,
    fullscreen: bool,
    window_width: f32,
    manual_scroll_paused: bool,
    resync_gen: u64,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let background_layer: Element<'a, Message> = if low_power {
        let c0 = Color::from_rgb(
            mesh_colors[0][0] * 0.90,
            mesh_colors[0][1] * 0.90,
            mesh_colors[0][2] * 0.90,
        );
        let c1 = Color::from_rgb(
            mesh_colors[1][0] * 0.68,
            mesh_colors[1][1] * 0.68,
            mesh_colors[1][2] * 0.68,
        );
        let grad = Linear::new(Degrees(135.0))
            .add_stop(0.0, c0)
            .add_stop(0.65, c1)
            .add_stop(1.0, Color::from_rgb(0.06, 0.06, 0.09));
        container(space().width(Length::Fill).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Gradient(gradient::Gradient::Linear(grad))),
                ..Default::default()
            })
            .into()
    } else {
        lyrics_shader::ambient_mesh_view(anim_time, 0.96, mesh_colors)
    };

    let Some(track) = track else {
        let empty = container(
            column![
                icon(Icon::Lyrics, 36.0, Color::from_rgba(1.0, 1.0, 1.0, 0.35)),
                text("Play a track to see Apple Music-style lyrics")
                    .size(17)
                    .font(theme::font_medium())
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.72)),
            ]
            .spacing(12)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill);
        return stack![background_layer, empty].into();
    };

    let left_top: Element<'a, Message> = if fullscreen {
        let (title_txt, title_shaping) = theme::safe_text(&track.title);
        column![
            text("NOW PLAYING")
                .size(10)
                .font(theme::font_semibold())
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.42)),
            text(title_txt)
                .size(12)
                .font(theme::font_medium())
                .shaping(title_shaping)
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.78)),
        ]
        .spacing(1)
        .into()
    } else {
        space().width(Length::Shrink).into()
    };

    let has_lyrics = lyrics.is_some();
    let show_offset_controls = lyrics
        .map(|d| d.sync_level != SyncLevel::Plain)
        .unwrap_or(false);
    let mut top_row = row![left_top, space().width(Length::Fill)];
    if has_lyrics {
        let mut sync_group = row![button(
            text(if lyrics_auto_syncing {
                "Syncing..."
            } else {
                "AI Sync"
            })
            .size(11)
            .font(theme::font_semibold()),
        )
        .padding([6, 10])
        .style(lyrics_glass_pill(lyrics_auto_syncing))
        .on_press_maybe((!lyrics_auto_syncing).then_some(Message::TriggerLyricsAutoSync)),]
        .spacing(4)
        .align_y(Alignment::Center);

        if show_offset_controls {
            let sync_label = if lyrics_offset_ms == 0 {
                "Sync 0.0s".to_string()
            } else {
                format!("Sync {:+.2}s", lyrics_offset_ms as f64 / 1000.0)
            };
            sync_group = sync_group
                .push(
                    button(text("-").size(12).font(theme::font_semibold()))
                        .padding([6, 10])
                        .style(lyrics_glass_pill(false))
                        .on_press(Message::AdjustLyricsOffsetMs(-250)),
                )
                .push(
                    button(text(sync_label).size(11).font(theme::font_semibold()))
                        .padding([6, 10])
                        .style(lyrics_glass_pill(lyrics_offset_ms != 0))
                        .on_press(Message::ResetLyricsOffset),
                )
                .push(
                    button(text("+").size(12).font(theme::font_semibold()))
                        .padding([6, 10])
                        .style(lyrics_glass_pill(false))
                        .on_press(Message::AdjustLyricsOffsetMs(250)),
                );
        }
        top_row = top_row.push(sync_group);
    }
    let top_actions = top_row
        .push(
            button(
                text(if romanization { "Romaji On" } else { "Romaji Off" })
                    .size(11)
                    .font(theme::font_semibold()),
            )
            .padding([6, 12])
            .style(lyrics_glass_pill(romanization))
            .on_press(Message::ToggleLyricsRomanization(!romanization)),
        )
        .push(
            button(
                text(if low_power { "Static BG" } else { "Animated BG" })
                    .size(11)
                    .font(theme::font_semibold()),
            )
            .padding([6, 12])
            .style(lyrics_glass_pill(!low_power))
            .on_press(Message::ToggleLyricsLowPower(!low_power)),
        )
        .push(
            button(icon(
                if fullscreen { Icon::Close } else { Icon::Expand },
                15.0,
                Color::from_rgba(1.0, 1.0, 1.0, 0.85),
            ))
            .padding([7, 9])
            .style(theme::subtle_button(pal))
            .on_press(Message::ToggleLyricsFullscreen),
        )
        .spacing(8)
        .align_y(Alignment::Center);

    let wide = window_width >= 880.0;
    let lyrics_pane = build_lyrics_pane(
        lyrics,
        loading,
        pos_ms,
        anim_time,
        romanization,
        fullscreen,
        manual_scroll_paused,
        resync_gen,
        pal,
    );

    let main_body: Element<'a, Message> = if wide {
        let cover_px = if window_width >= 1060.0 { 360.0 } else { 280.0 };
        let art = artwork_box(
            thumbs,
            track.thumbnail_url.as_deref(),
            ThumbSize::Large600,
            cover_px,
            14.0,
            pal,
        );
        let artist = track.artist_display();
        let (title_txt, title_shaping) = theme::safe_text(&track.title);
        let (artist_txt, artist_shaping) = theme::safe_text(&artist);
        let left_info = column![
            art,
            space().height(18),
            text(title_txt)
                .size(26)
                .font(theme::font_bold())
                .shaping(title_shaping)
                .color(Color::WHITE),
            text(artist_txt)
                .size(15)
                .font(theme::font_medium())
                .shaping(artist_shaping)
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.68)),
        ]
        .spacing(4)
        .width(Length::Fixed(cover_px));

        row![
            container(left_info)
                .width(Length::FillPortion(45))
                .height(Length::Fill)
                .center_x(Length::FillPortion(45))
                .center_y(Length::Fill)
                .padding(Padding {
                    top: 0.0,
                    right: 16.0,
                    bottom: if fullscreen { 84.0 } else { 12.0 },
                    left: 32.0,
                }),
            container(lyrics_pane)
                .width(Length::FillPortion(55))
                .height(Length::Fill)
                .padding(Padding {
                    top: 0.0,
                    right: 28.0,
                    bottom: if fullscreen { 104.0 } else { 8.0 },
                    left: 0.0,
                }),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else {
        let artist = track.artist_display();
        let (title_txt, title_shaping) = theme::safe_text(&track.title);
        let (artist_txt, artist_shaping) = theme::safe_text(&artist);
        let compact_header = row![
            artwork_box(
                thumbs,
                track.thumbnail_url.as_deref(),
                ThumbSize::Small256,
                56.0,
                10.0,
                pal,
            ),
            column![
                text(title_txt)
                    .size(16)
                    .font(theme::font_bold())
                    .shaping(title_shaping)
                    .color(Color::WHITE),
                text(artist_txt)
                    .size(13)
                    .font(theme::font_medium())
                    .shaping(artist_shaping)
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.72)),
            ]
            .spacing(2)
            .width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .padding([4, 20]);

        column![
            compact_header,
            space().height(8),
            container(lyrics_pane)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(Padding {
                    top: 0.0,
                    right: 16.0,
                    bottom: if fullscreen { 104.0 } else { 8.0 },
                    left: 8.0,
                }),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    };

    let foreground = column![
        container(top_actions).padding(Padding {
            top: 14.0,
            right: 24.0,
            bottom: 4.0,
            left: 28.0,
        }),
        main_body,
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    stack![background_layer, foreground].into()
}

#[allow(clippy::too_many_arguments)]
fn build_lyrics_pane<'a>(
    lyrics: Option<&'a LyricsDocument>,
    loading: bool,
    pos_ms: u64,
    anim_time: f32,
    romanization: bool,
    fullscreen: bool,
    manual_scroll_paused: bool,
    resync_gen: u64,
    pal: AetherPalette,
) -> Element<'a, Message> {
    if loading && lyrics.is_none() {
        return container(
            text("Fetching synced lyrics...")
                .size(17)
                .font(theme::font_medium())
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.60)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into();
    }

    let Some(doc) = lyrics else {
        return container(
            text("No lyrics available for this track.")
                .size(17)
                .font(theme::font_medium())
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.55)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into();
    };

    if doc.lines.is_empty() {
        return container(
            text("Instrumental / No lyrics.")
                .size(17)
                .font(theme::font_medium())
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.55)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into();
    }

    let widget = apple_lyrics_widget::apple_lyrics_view(
        doc,
        pos_ms,
        anim_time,
        romanization,
        resync_gen,
        pal,
    );

    let attribution = container(
        text(format!("Lyrics · {}", doc.provider))
            .size(11)
            .font(theme::font_medium())
            .color(Color::from_rgba(1.0, 1.0, 1.0, 0.34)),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(iced::alignment::Horizontal::Center)
    .align_y(iced::alignment::Vertical::Bottom)
    .padding(Padding {
        top: 0.0,
        right: 0.0,
        bottom: if fullscreen { 4.0 } else { 8.0 },
        left: 0.0,
    });

    let mut layers = stack![widget, attribution];

    if manual_scroll_paused && doc.sync_level != SyncLevel::Plain {
        let resync_overlay = container(
            button(
                text("Resync Lyrics")
                    .size(12)
                    .font(theme::font_semibold())
                    .color(Color::WHITE),
            )
            .padding([8, 14])
            .style(move |_, _| button::Style {
                background: Some(Background::Color(Color::from_rgba(0.10, 0.10, 0.14, 0.85))),
                text_color: Color::WHITE,
                border: iced::Border {
                    color: Color::from_rgba(1.0, 1.0, 1.0, 0.18),
                    width: 1.0,
                    radius: 999.0.into(),
                },
                ..Default::default()
            })
            .on_press(Message::ResyncLyrics),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(iced::alignment::Horizontal::Right)
        .align_y(iced::alignment::Vertical::Bottom)
        .padding(Padding {
            top: 0.0,
            right: 12.0,
            bottom: 8.0,
            left: 0.0,
        });
        layers = layers.push(resync_overlay);
    }

    layers.into()
}

fn lyrics_glass_pill(active: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let pressed = matches!(status, button::Status::Pressed);
        let bg = if active {
            if pressed {
                Color::from_rgba(1.0, 1.0, 1.0, 0.24)
            } else if hovered {
                Color::from_rgba(1.0, 1.0, 1.0, 0.20)
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.14)
            }
        } else if pressed {
            Color::from_rgba(1.0, 1.0, 1.0, 0.15)
        } else if hovered {
            Color::from_rgba(1.0, 1.0, 1.0, 0.11)
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, 0.05)
        };
        let border_color = if active {
            Color::from_rgba(1.0, 1.0, 1.0, 0.22)
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, 0.10)
        };
        let text_color = if active {
            Color::from_rgba(1.0, 1.0, 1.0, 0.92)
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, 0.58)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color,
            border: iced::Border {
                color: border_color,
                width: 1.0,
                radius: 999.0.into(),
            },
            ..Default::default()
        }
    }
}
