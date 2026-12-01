use aether_core::Track;
use aether_lyrics::{LyricLine, LyricsDocument, SyncLevel};
use iced::gradient::{self, Linear};
use iced::widget::{
    button, column, container, rich_text, row, scrollable, space, span, stack, text, Id,
};
use iced::{Alignment, Background, Color, Degrees, Element, Font, Length};

use crate::message::Message;
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::{ThumbCache, ThumbSize};
use crate::ui::{artwork_box, icon, lyrics_shader, Icon};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    track: Option<&Track>,
    lyrics: Option<&'a LyricsDocument>,
    loading: bool,
    pos_ms: u64,
    anim_time: f32,
    mesh_colors: [[f32; 3]; 4],
    low_power: bool,
    romanization: bool,
    fullscreen: bool,
    window_width: f32,
    scroll_id: Id,
    manual_scroll_paused: bool,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let background_layer: Element<'a, Message> = if low_power {
        let c0 = Color::from_rgb(
            mesh_colors[0][0] * 0.55,
            mesh_colors[0][1] * 0.55,
            mesh_colors[0][2] * 0.55,
        );
        let c1 = Color::from_rgb(
            mesh_colors[1][0] * 0.42,
            mesh_colors[1][1] * 0.42,
            mesh_colors[1][2] * 0.42,
        );
        let grad = Linear::new(Degrees(135.0))
            .add_stop(0.0, c0)
            .add_stop(0.65, c1)
            .add_stop(1.0, Color::from_rgb(0.031, 0.031, 0.043));
        container(space().width(Length::Fill).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Gradient(gradient::Gradient::Linear(grad))),
                ..Default::default()
            })
            .into()
    } else {
        lyrics_shader::ambient_mesh_view(anim_time, 0.94, mesh_colors)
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

    let top_actions = row![
        space().width(Length::Fill),
        button(
            text(if romanization { "Romaji On" } else { "Romaji Off" })
                .size(11)
                .font(theme::font_semibold()),
        )
        .padding([6, 12])
        .style(theme::pill_button(pal, romanization))
        .on_press(Message::ToggleLyricsRomanization(!romanization)),
        button(
            text(if low_power { "Static BG" } else { "Animated BG" })
                .size(11)
                .font(theme::font_semibold()),
        )
        .padding([6, 12])
        .style(theme::pill_button(pal, !low_power))
        .on_press(Message::ToggleLyricsLowPower(!low_power)),
        button(icon(
            if fullscreen { Icon::Shrink } else { Icon::Expand },
            15.0,
            Color::WHITE,
        ))
        .padding([7, 9])
        .style(theme::glass_icon_button(pal))
        .on_press(Message::ToggleLyricsFullscreen),
    ]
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
        scroll_id,
        manual_scroll_paused,
        pal,
    );

    let main_body: Element<'a, Message> = if wide {
        let art = artwork_box(
            thumbs,
            track.thumbnail_url.as_deref(),
            ThumbSize::Large600,
            290.0,
            18.0,
            pal,
        );
        let badge = lyrics.map(|d| format!("{} · {}", d.sync_level.badge(), d.provider));
        let artist = track.artist_display();
        let (title_txt, title_shaping) = theme::safe_text(&track.title);
        let (artist_txt, artist_shaping) = theme::safe_text(&artist);
        let mut left_info = column![
            art,
            space().height(18),
            text(title_txt)
                .size(23)
                .font(theme::font_bold())
                .shaping(title_shaping)
                .color(Color::WHITE),
            text(artist_txt)
                .size(15)
                .font(theme::font_medium())
                .shaping(artist_shaping)
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.72)),
        ]
        .spacing(5)
        .max_width(310);

        if let Some(b) = badge {
            left_info = left_info.push(space().height(6));
            left_info = left_info.push(
                container(
                    text(b)
                        .size(11)
                        .font(theme::font_medium())
                        .color(Color::from_rgba(1.0, 1.0, 1.0, 0.85)),
                )
                .padding([5, 11])
                .style(|_| container::Style {
                    background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.10))),
                    border: iced::Border {
                        color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
                        width: 1.0,
                        radius: 999.0.into(),
                    },
                    ..Default::default()
                }),
            );
        }

        row![
            container(left_info)
                .width(Length::FillPortion(38))
                .height(Length::Fill)
                .center_x(Length::FillPortion(38))
                .center_y(Length::Fill)
                .padding([12, 24]),
            container(lyrics_pane)
                .width(Length::FillPortion(62))
                .height(Length::Fill),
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

        column![compact_header, space().height(8), lyrics_pane]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    };

    let foreground = column![
        container(top_actions).padding([12, 18]),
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
    scroll_id: Id,
    manual_scroll_paused: bool,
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

    let active_idx = doc.active_line_index(pos_ms);
    let interlude = doc.interlude_progress(pos_ms);
    let bold_font = theme::font_bold();
    let semibold_font = theme::font_semibold();

    let mut col = column![space().height(120)].spacing(10).width(Length::Fill);

    if active_idx.is_none() {
        if let Some(p) = interlude {
            col = col.push(interlude_dots(anim_time, p));
        }
    }

    for (idx, line) in doc.lines.iter().enumerate() {
        let is_plain = doc.sync_level == SyncLevel::Plain;
        let is_active = !is_plain && active_idx == Some(idx);

        let alpha = if is_plain {
            0.86
        } else if is_active {
            1.0
        } else if let Some(a_idx) = active_idx {
            match idx.abs_diff(a_idx) {
                1 => 0.42,
                2 => 0.25,
                _ => 0.14,
            }
        } else {
            0.30
        };

        let line_widget = render_lyric_line(
            line,
            is_active,
            alpha,
            pos_ms,
            romanization,
            bold_font,
            semibold_font,
            pal,
        );

        let clickable = button(line_widget)
            .width(Length::Fill)
            .padding([8, 14])
            .style(theme::lyric_line_button())
            .on_press_maybe(
                (!is_plain).then(|| Message::SeekAbsolute(line.start_ms as f64 / 1000.0)),
            );

        col = col.push(clickable);

        if is_active {
            if let Some(p) = interlude {
                col = col.push(interlude_dots(anim_time, p));
            }
        }
    }

    col = col.push(space().height(180));

    let scroller = scrollable(container(col).padding([0, 32]).width(Length::Fill))
        .id(scroll_id)
        .on_scroll(Message::LyricsScrolled)
        .height(Length::Fill)
        .width(Length::Fill)
        .style(theme::liner_scrollable(pal));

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
                background: Some(Background::Color(Color::from_rgba(0.10, 0.10, 0.14, 0.90))),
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
        .padding(iced::Padding {
            top: 0.0,
            right: 28.0,
            bottom: if fullscreen { 108.0 } else { 20.0 },
            left: 0.0,
        });

        stack![scroller, resync_overlay].into()
    } else {
        scroller.into()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_lyric_line<'a>(
    line: &'a LyricLine,
    is_active: bool,
    alpha: f32,
    pos_ms: u64,
    romanization: bool,
    bold_font: Font,
    semibold_font: Font,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let mut main_size = if is_active { 31.0 } else { 25.0 };
    if line.is_background {
        main_size *= 0.82;
    }

    let primary: Element<'a, Message> = if is_active && !line.words.is_empty() {
        let spans: Vec<_> = line
            .words
            .iter()
            .map(|w| {
                let color = if pos_ms >= w.end_ms {
                    Color::WHITE
                } else if pos_ms >= w.start_ms {
                    let dur = (w.end_ms.saturating_sub(w.start_ms)).max(1) as f32;
                    let t = ((pos_ms - w.start_ms) as f32 / dur).clamp(0.0, 1.0);
                    let glow = 0.50 + 0.50 * t;
                    Color::from_rgba(
                        (pal.accent.r * 0.25 + 0.75).min(1.0),
                        (pal.accent.g * 0.25 + 0.75).min(1.0),
                        (pal.accent.b * 0.25 + 0.75).min(1.0),
                        glow,
                    )
                } else {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.42)
                };
                span::<(), Font>(w.text.as_str())
                    .color(color)
                    .font(bold_font)
            })
            .collect();

        rich_text(spans)
            .size(main_size)
            .line_height(1.28)
            .into()
    } else {
        let (line_txt, line_shaping) = theme::safe_text(&line.text);
        text(line_txt)
            .size(main_size)
            .line_height(1.28)
            .font(if is_active { bold_font } else { semibold_font })
            .shaping(line_shaping)
            .color(Color::from_rgba(1.0, 1.0, 1.0, alpha))
            .into()
    };

    if romanization {
        if let Some(rom) = &line.romanized {
            let (rom_txt, rom_shaping) = theme::safe_text(rom);
            return column![
                primary,
                text(rom_txt)
                    .size(14)
                    .font(theme::font_medium())
                    .shaping(rom_shaping)
                    .color(Color::from_rgba(1.0, 1.0, 1.0, (alpha * 0.72).max(0.16))),
            ]
            .spacing(4)
            .into();
        }
    }

    primary
}

fn interlude_dots<'a>(anim_time: f32, progress: f32) -> Element<'a, Message> {
    let phase = anim_time * 2.4;
    let d0 = 0.35 + 0.55 * ((phase).sin() * 0.5 + 0.5);
    let d1 = 0.35 + 0.55 * ((phase - 0.8).sin() * 0.5 + 0.5);
    let d2 = 0.35 + 0.55 * ((phase - 1.6).sin() * 0.5 + 0.5);
    let overall = (0.65 + 0.35 * progress).clamp(0.4, 1.0);

    container(
        row![
            text("●").size(12).color(Color::from_rgba(1.0, 1.0, 1.0, d0 * overall)),
            text("●").size(12).color(Color::from_rgba(1.0, 1.0, 1.0, d1 * overall)),
            text("●").size(12).color(Color::from_rgba(1.0, 1.0, 1.0, d2 * overall)),
        ]
        .spacing(8),
    )
    .padding([6, 14])
    .into()
}
