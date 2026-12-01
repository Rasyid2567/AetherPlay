use aether_core::Track;
use aether_lyrics::{LyricLine, LyricWord, LyricsDocument, SyncLevel};
use iced::gradient::{self, Linear};
use iced::widget::{
    button, column, container, rich_text, row, scrollable, space, span, stack, text, Id,
};
use iced::{Alignment, Background, Color, Degrees, Element, Font, Length, Padding};

use crate::message::Message;
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::{ThumbCache, ThumbSize};
use crate::ui::{artwork_box, icon, lyrics_shader, Icon};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    track: Option<&Track>,
    lyrics: Option<&'a LyricsDocument>,
    line_focus: &[f32],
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
        line_focus,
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
    line_focus: &[f32],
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
            col = col.push(interlude_dots(anim_time, p, pal));
        }
    }

    for (idx, line) in doc.lines.iter().enumerate() {
        let is_plain = doc.sync_level == SyncLevel::Plain;
        let is_active = !is_plain && active_idx == Some(idx);
        let focus = if is_plain {
            0.0
        } else {
            line_focus
                .get(idx)
                .copied()
                .unwrap_or(if is_active { 1.0 } else { 0.0 })
                .clamp(0.0, 1.0)
        };

        let base_alpha = if is_plain {
            0.86
        } else if let Some(a_idx) = active_idx {
            match idx.abs_diff(a_idx) {
                0 | 1 => 0.40,
                2 => 0.24,
                _ => 0.13,
            }
        } else {
            0.30
        };
        let depth_alpha = if is_plain {
            0.86
        } else {
            base_alpha + (1.0 - base_alpha) * focus
        };

        let next_start_ms = doc.lines.get(idx + 1).map(|l| l.start_ms);
        let base_size = 24.5 + 7.5 * focus;
        let main_size = if line.is_background {
            base_size * 0.82
        } else {
            base_size
        };

        let line_widget = render_lyric_line(
            line,
            next_start_ms,
            is_plain,
            is_active,
            focus,
            depth_alpha,
            main_size,
            pos_ms,
            romanization,
            bold_font,
            semibold_font,
            pal,
        );

        let bar_h = (main_size * 1.15 * (0.35 + 0.65 * focus)).max(4.0);
        let accent_bar = container(space().width(Length::Fixed(3.0)).height(Length::Fixed(bar_h)))
            .width(Length::Fixed(3.0))
            .height(Length::Fixed(bar_h))
            .style(move |_| container::Style {
                background: Some(Background::Color(Color {
                    a: if is_plain { 0.0 } else { 0.85 * focus },
                    ..pal.accent
                })),
                border: iced::Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            });

        let row_body = row![accent_bar, container(line_widget).width(Length::Fill)]
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill);

        let pad_v = 8.0 + 4.0 * focus;
        let pad_left = 10.0 + 10.0 * focus;
        let clickable = button(row_body)
            .width(Length::Fill)
            .padding(Padding {
                top: pad_v,
                right: 16.0,
                bottom: pad_v,
                left: pad_left,
            })
            .style(theme::lyric_line_button_focused(pal, focus))
            .on_press_maybe(
                (!is_plain).then(|| Message::SeekAbsolute(line.start_ms as f64 / 1000.0)),
            );

        col = col.push(clickable);

        if is_active {
            if let Some(p) = interlude {
                col = col.push(interlude_dots(anim_time, p, pal));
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
    next_start_ms: Option<u64>,
    is_plain: bool,
    is_active: bool,
    focus: f32,
    depth_alpha: f32,
    main_size: f32,
    pos_ms: u64,
    romanization: bool,
    bold_font: Font,
    semibold_font: Font,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let primary: Element<'a, Message> = if !is_plain && (is_active || focus > 0.08) {
        let font = if is_active || focus > 0.5 {
            bold_font
        } else {
            semibold_font
        };
        let synthesized;
        let words: &[LyricWord] = if !line.words.is_empty() {
            &line.words
        } else {
            synthesized = synthesize_line_words(line, next_start_ms);
            &synthesized
        };

        if words.is_empty() {
            let (line_txt, line_shaping) = theme::safe_text(&line.text);
            text(line_txt)
                .size(main_size)
                .line_height(1.28)
                .font(font)
                .shaping(line_shaping)
                .color(Color::from_rgba(1.0, 1.0, 1.0, depth_alpha))
                .into()
        } else {
            let spans = build_liquid_karaoke_spans(words, pos_ms, focus, depth_alpha, font, pal);
            rich_text(spans)
                .size(main_size)
                .line_height(1.28)
                .into()
        }
    } else {
        let (line_txt, line_shaping) = theme::safe_text(&line.text);
        text(line_txt)
            .size(main_size)
            .line_height(1.28)
            .font(if is_active { bold_font } else { semibold_font })
            .shaping(line_shaping)
            .color(Color::from_rgba(1.0, 1.0, 1.0, depth_alpha))
            .into()
    };

    if romanization {
        if let Some(rom) = &line.romanized {
            let (rom_txt, rom_shaping) = theme::safe_text(rom);
            return column![
                primary,
                text(rom_txt)
                    .size(14.0 + 1.5 * focus)
                    .font(theme::font_medium())
                    .shaping(rom_shaping)
                    .color(Color::from_rgba(1.0, 1.0, 1.0, (depth_alpha * 0.72).max(0.16))),
            ]
            .spacing(4)
            .into();
        }
    }

    primary
}

fn build_liquid_karaoke_spans<'a>(
    words: &[LyricWord],
    pos_ms: u64,
    focus: f32,
    depth_alpha: f32,
    font: Font,
    pal: AetherPalette,
) -> Vec<iced::widget::text::Span<'a, (), Font>> {
    let sung_alpha = (0.98 * focus + depth_alpha * (1.0 - focus)).clamp(0.20, 1.0);
    let unsung_alpha = (0.30 * focus + depth_alpha * (1.0 - focus)).clamp(0.14, 0.55);
    let sung_color = Color::from_rgba(1.0, 1.0, 1.0, sung_alpha);
    let unsung_color = Color::from_rgba(1.0, 1.0, 1.0, unsung_alpha);

    let mut spans = Vec::with_capacity(words.len() + 6);

    for w in words {
        let clean = theme::strip_astral_emoji(&w.text);
        if clean.is_empty() {
            continue;
        }

        if pos_ms >= w.end_ms {
            spans.push(span::<(), Font>(clean).color(sung_color).font(font));
        } else if pos_ms < w.start_ms {
            spans.push(span::<(), Font>(clean).color(unsung_color).font(font));
        } else {
            // Smooth per-character left-to-right karaoke fill across the active word.
            let dur = (w.end_ms.saturating_sub(w.start_ms)).max(1) as f32;
            let raw_t = ((pos_ms - w.start_ms) as f32 / dur).clamp(0.0, 1.0);
            let eased_t = 1.0 - (1.0 - raw_t) * (1.0 - raw_t);

            let chars: Vec<char> = clean.chars().collect();
            let cursor = eased_t * (chars.len() as f32 + 1.4) - 0.2;

            let mut sung_prefix = String::new();
            let mut unsung_suffix = String::new();

            for (i, ch) in chars.iter().enumerate() {
                let d = cursor - i as f32;
                if d >= 1.1 {
                    if unsung_suffix.is_empty() {
                        sung_prefix.push(*ch);
                    } else {
                        let s: String = [*ch].into_iter().collect();
                        spans.push(span::<(), Font>(s).color(sung_color).font(font));
                    }
                } else if d <= -1.1 {
                    unsung_suffix.push(*ch);
                } else {
                    if !sung_prefix.is_empty() {
                        spans.push(
                            span::<(), Font>(std::mem::take(&mut sung_prefix))
                                .color(sung_color)
                                .font(font),
                        );
                    }
                    let char_t = ((d + 1.1) / 2.2).clamp(0.0, 1.0);
                    let edge_alpha = unsung_alpha + (sung_alpha - unsung_alpha) * char_t;
                    let crest = (1.0 - (char_t - 0.5).abs() * 2.0).max(0.0);
                    let tint = 0.28 * crest * focus;
                    let c = Color::from_rgba(
                        1.0 * (1.0 - tint) + pal.accent.r * tint,
                        1.0 * (1.0 - tint) + pal.accent.g * tint,
                        1.0 * (1.0 - tint) + pal.accent.b * tint,
                        edge_alpha,
                    );
                    let mut single = String::with_capacity(4);
                    single.push(*ch);
                    spans.push(span::<(), Font>(single).color(c).font(font));
                }
            }

            if !sung_prefix.is_empty() {
                spans.push(span::<(), Font>(sung_prefix).color(sung_color).font(font));
            }
            if !unsung_suffix.is_empty() {
                spans.push(span::<(), Font>(unsung_suffix).color(unsung_color).font(font));
            }
        }
    }

    spans
}

fn synthesize_line_words(line: &LyricLine, next_start_ms: Option<u64>) -> Vec<LyricWord> {
    let cleaned = theme::strip_astral_emoji(&line.text);
    if cleaned.trim().is_empty() {
        return Vec::new();
    }

    let next_cap = next_start_ms
        .map(|ns| ns.saturating_sub(120))
        .unwrap_or(line.end_ms);
    let end_ms = line.end_ms.min(next_cap).max(line.start_ms + 350);
    let total_dur = end_ms.saturating_sub(line.start_ms).max(300) as f64;

    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut seen_non_space = false;
    for ch in cleaned.chars() {
        if ch.is_whitespace() {
            cur.push(ch);
        } else {
            if seen_non_space && cur.ends_with(char::is_whitespace) {
                tokens.push(std::mem::take(&mut cur));
            }
            cur.push(ch);
            seen_non_space = true;
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    let total_weight: f64 = tokens
        .iter()
        .map(|t| (t.trim().chars().count().max(1) as f64) + 0.5)
        .sum::<f64>()
        .max(1.0);

    let mut out = Vec::with_capacity(tokens.len());
    let mut acc = 0.0f64;
    for tok in tokens {
        let w = (tok.trim().chars().count().max(1) as f64) + 0.5;
        let w_start = line.start_ms + ((acc / total_weight) * total_dur).round() as u64;
        acc += w;
        let w_end = line.start_ms + ((acc / total_weight) * total_dur).round() as u64;
        out.push(LyricWord {
            start_ms: w_start,
            end_ms: w_end.max(w_start + 80),
            text: tok,
        });
    }
    out
}

fn interlude_dots<'a>(anim_time: f32, progress: f32, pal: AetherPalette) -> Element<'a, Message> {
    let phase = anim_time * 3.4;
    let progress_clamped = progress.clamp(0.0, 1.0);
    let accent = pal.accent;

    let mut dots = row![].spacing(10).align_y(Alignment::Center);
    for idx in 0..3 {
        let wave = ((phase - idx as f32 * 0.85).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
        let stage = ((progress_clamped * 3.0) - idx as f32).clamp(0.25, 1.0);
        let diameter = 7.5 + 6.5 * wave * stage;
        let alpha = (0.35 + 0.60 * stage * (0.65 + 0.35 * wave)).clamp(0.25, 0.96);
        let dot_color = if progress_clamped > 0.72 {
            Color::from_rgba(
                0.85 + accent.r * 0.15,
                0.85 + accent.g * 0.15,
                0.85 + accent.b * 0.15,
                alpha,
            )
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, alpha)
        };

        let circle = container(space())
            .width(Length::Fixed(diameter))
            .height(Length::Fixed(diameter))
            .style(move |_| container::Style {
                background: Some(Background::Color(dot_color)),
                border: iced::Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            });

        dots = dots.push(
            container(circle)
                .width(Length::Fixed(18.0))
                .height(Length::Fixed(18.0))
                .center_x(Length::Fixed(18.0))
                .center_y(Length::Fixed(18.0)),
        );
    }

    container(dots)
        .padding(Padding {
            top: 8.0,
            right: 16.0,
            bottom: 8.0,
            left: 20.0,
        })
        .into()
}
