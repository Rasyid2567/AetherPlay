use aether_core::{format_duration, RepeatMode, Track};
use iced::widget::{button, column, container, row, slider, space, text};
use iced::{Alignment, Color, Element, Length, Padding};

use crate::message::{Message, Page};
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::{ThumbCache, ThumbSize};
use crate::ui::{artwork_box, icon, Icon};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    track: &Track,
    thumbs: &ThumbCache,
    is_playing: bool,
    is_buffering: bool,
    is_liked: bool,
    pos_secs: f64,
    dur_secs: f64,
    volume: f64,
    muted: bool,
    shuffle: bool,
    repeat: RepeatMode,
    active_page: &Page,
    queue_open: bool,
    toast: Option<&str>,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let thumb = artwork_box(
        thumbs,
        track.thumbnail_url.as_deref(),
        ThumbSize::Small256,
        52.0,
        10.0,
        pal,
    );
    let subtitle = if is_buffering {
        "Buffering audio...".to_string()
    } else {
        track.artist_display()
    };

    let (title_txt, title_shaping) = theme::safe_text(&track.title);
    let (sub_txt, sub_shaping) = theme::safe_text(&subtitle);
    let track_info = button(
        row![
            thumb,
            column![
                text(title_txt)
                    .size(14)
                    .font(theme::font_semibold())
                    .shaping(title_shaping)
                    .color(pal.text),
                text(sub_txt)
                    .size(12)
                    .shaping(sub_shaping)
                    .color(pal.text_secondary),
            ]
            .spacing(2)
            .width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding([4, 6])
    .style(theme::subtle_button(pal))
    .on_press(Message::ToggleLyricsFullscreen);

    let heart_btn = button(icon(
        if is_liked { Icon::HeartFilled } else { Icon::Heart },
        15.0,
        if is_liked { pal.accent } else { pal.text_muted },
    ))
    .padding(6)
    .style(theme::subtle_button(pal))
    .on_press(Message::ToggleLikeTrack(track.clone()));

    let left: Element<'a, Message> = if let Some(msg) = toast {
        row![
            container(track_info).width(Length::FillPortion(2)),
            heart_btn,
            container(
                text(msg.to_string())
                    .size(11)
                    .font(theme::font_medium())
                    .color(pal.text),
            )
            .padding([4, 10])
            .style(theme::toast_pill(pal)),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::FillPortion(3))
        .into()
    } else {
        row![container(track_info).width(Length::Fill), heart_btn]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::FillPortion(3))
            .into()
    };

    let repeat_icon = match repeat {
        RepeatMode::One => Icon::RepeatOne,
        _ => Icon::Repeat,
    };
    let repeat_active = repeat != RepeatMode::Off;

    let transport = row![
        button(icon(
            Icon::Shuffle,
            15.0,
            if shuffle { pal.accent } else { pal.text_secondary }
        ))
        .padding(7)
        .style(theme::subtle_button(pal))
        .on_press(Message::ToggleShuffle),
        button(icon(Icon::Prev, 18.0, pal.text))
            .padding(7)
            .style(theme::subtle_button(pal))
            .on_press(Message::PrevTrack),
        button(
            container(icon(
                if is_playing { Icon::Pause } else { Icon::Play },
                15.5,
                Color::from_rgb8(0x08, 0x08, 0x0B)
            ))
            .width(Length::Fixed(34.0))
            .height(Length::Fixed(34.0))
            .center_x(Length::Fixed(34.0))
            .center_y(Length::Fixed(34.0))
        )
        .padding(0)
        .style(theme::white_circle_button())
        .on_press(Message::TogglePlayPause),
        button(icon(Icon::Next, 18.0, pal.text))
            .padding(7)
            .style(theme::subtle_button(pal))
            .on_press(Message::NextTrack),
        button(icon(
            repeat_icon,
            15.0,
            if repeat_active { pal.accent } else { pal.text_secondary }
        ))
        .padding(7)
        .style(theme::subtle_button(pal))
        .on_press(Message::CycleRepeat),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let (slider_max, slider_val) = if dur_secs > 0.0 {
        (dur_secs, pos_secs.clamp(0.0, dur_secs))
    } else {
        (1.0, 0.0)
    };

    let progress_row = row![
        text(format_duration(pos_secs.max(0.0) as u64))
            .size(11)
            .font(theme::font_medium())
            .color(pal.text_muted),
        slider(0.0..=slider_max, slider_val, Message::SeekChanged)
            .on_release(Message::SeekReleased)
            .step(0.25)
            .style(theme::slim_slider(pal))
            .width(Length::Fill),
        text(if dur_secs > 0.0 {
            format_duration(dur_secs as u64)
        } else {
            "--:--".to_string()
        })
        .size(11)
        .font(theme::font_medium())
        .color(pal.text_muted),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let center = column![transport, progress_row]
        .spacing(6)
        .align_x(Alignment::Center)
        .width(Length::FillPortion(4));

    let lyrics_active = *active_page == Page::Lyrics;
    let right = row![
        space().width(Length::Fill),
        button(icon(
            Icon::Lyrics,
            16.0,
            if lyrics_active { pal.accent } else { pal.text_secondary }
        ))
        .padding(7)
        .style(theme::subtle_button(pal))
        .on_press(Message::Navigate(Page::Lyrics)),
        button(icon(
            Icon::Queue,
            16.0,
            if queue_open { pal.accent } else { pal.text_secondary }
        ))
        .padding(7)
        .style(theme::subtle_button(pal))
        .on_press(Message::ToggleQueueDrawer),
        button(icon(
            if muted || volume <= 0.01 { Icon::Mute } else { Icon::Volume },
            16.0,
            pal.text_secondary
        ))
        .padding(7)
        .style(theme::subtle_button(pal))
        .on_press(Message::ToggleMute),
        slider(
            0.0..=1.0,
            if muted { 0.0 } else { volume },
            Message::VolumeChanged
        )
        .step(0.01)
        .style(theme::slim_slider(pal))
        .width(Length::Fixed(86.0)),
        button(icon(Icon::Expand, 15.0, pal.text_secondary))
            .padding(7)
            .style(theme::subtle_button(pal))
            .on_press(Message::ToggleLyricsFullscreen),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::FillPortion(3));

    container(
        row![left, center, right]
            .spacing(16)
            .padding([10, 18])
            .align_y(Alignment::Center)
            .width(Length::Fill),
    )
    .height(Length::Fixed(78.0))
    .width(Length::Fill)
    .style(theme::floating_player_dock(pal))
    .into()
}

/// Borderless Apple Music / Liner transparent bottom controls for fullscreen lyrics.
#[allow(clippy::too_many_arguments)]
pub fn fullscreen_view<'a>(
    active_track: Option<&Track>,
    is_liked: bool,
    is_playing: bool,
    pos_secs: f64,
    dur_secs: f64,
    volume: f64,
    muted: bool,
    shuffle: bool,
    repeat: RepeatMode,
    queue_open: bool,
    toast: Option<&str>,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let (slider_max, slider_val) = if dur_secs > 0.0 {
        (dur_secs, pos_secs.clamp(0.0, dur_secs))
    } else {
        (1.0, 0.0)
    };

    let progress_row = row![
        text(format_duration(pos_secs.max(0.0) as u64))
            .size(11)
            .font(theme::font_medium())
            .color(Color::from_rgba(1.0, 1.0, 1.0, 0.56)),
        slider(0.0..=slider_max, slider_val, Message::SeekChanged)
            .on_release(Message::SeekReleased)
            .step(0.25)
            .style(theme::slim_slider(pal))
            .width(Length::Fill),
        text(if dur_secs > 0.0 {
            format_duration(dur_secs as u64)
        } else {
            "--:--".to_string()
        })
        .size(11)
        .font(theme::font_medium())
        .color(Color::from_rgba(1.0, 1.0, 1.0, 0.56)),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let repeat_icon = match repeat {
        RepeatMode::One => Icon::RepeatOne,
        _ => Icon::Repeat,
    };
    let repeat_active = repeat != RepeatMode::Off;

    let left_slot: Element<'a, Message> = if let Some(msg) = toast {
        container(
            text(msg.to_string())
                .size(11)
                .font(theme::font_medium())
                .color(Color::WHITE),
        )
        .padding([4, 10])
        .style(theme::toast_pill(pal))
        .into()
    } else {
        space().width(Length::Fill).into()
    };

    let transport = row![
        button(icon(
            Icon::Shuffle,
            15.0,
            if shuffle {
                pal.accent
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.65)
            },
        ))
        .padding(8)
        .style(theme::subtle_button(pal))
        .on_press(Message::ToggleShuffle),
        button(icon(Icon::Prev, 19.0, Color::WHITE))
            .padding(8)
            .style(theme::subtle_button(pal))
            .on_press(Message::PrevTrack),
        button(
            container(icon(
                if is_playing { Icon::Pause } else { Icon::Play },
                18.0,
                Color::from_rgb8(0x08, 0x08, 0x0B),
            ))
            .width(Length::Fixed(42.0))
            .height(Length::Fixed(42.0))
            .center_x(Length::Fixed(42.0))
            .center_y(Length::Fixed(42.0)),
        )
        .padding(0)
        .style(theme::white_circle_button())
        .on_press(Message::TogglePlayPause),
        button(icon(Icon::Next, 19.0, Color::WHITE))
            .padding(8)
            .style(theme::subtle_button(pal))
            .on_press(Message::NextTrack),
        button(icon(
            repeat_icon,
            15.0,
            if repeat_active {
                pal.accent
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.65)
            },
        ))
        .padding(8)
        .style(theme::subtle_button(pal))
        .on_press(Message::CycleRepeat),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let right_controls = row![
        space().width(Length::Fill),
        button(icon(
            if is_liked { Icon::HeartFilled } else { Icon::Heart },
            15.5,
            if is_liked {
                pal.accent
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.65)
            },
        ))
        .padding(7)
        .style(theme::subtle_button(pal))
        .on_press_maybe(active_track.map(|t| Message::ToggleLikeTrack(t.clone()))),
        button(icon(
            Icon::Queue,
            16.0,
            if queue_open {
                pal.accent
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.68)
            },
        ))
        .padding(7)
        .style(theme::subtle_button(pal))
        .on_press(Message::ToggleQueueDrawer),
        button(icon(
            if muted || volume <= 0.01 {
                Icon::Mute
            } else {
                Icon::Volume
            },
            16.0,
            Color::from_rgba(1.0, 1.0, 1.0, 0.68),
        ))
        .padding(7)
        .style(theme::subtle_button(pal))
        .on_press(Message::ToggleMute),
        slider(
            0.0..=1.0,
            if muted { 0.0 } else { volume },
            Message::VolumeChanged,
        )
        .step(0.01)
        .style(theme::slim_slider(pal))
        .width(Length::Fixed(92.0)),
        button(icon(
            Icon::Shrink,
            15.0,
            Color::from_rgba(1.0, 1.0, 1.0, 0.68),
        ))
        .padding(7)
        .style(theme::subtle_button(pal))
        .on_press(Message::ToggleLyricsFullscreen),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let controls_row = row![
        container(left_slot).width(Length::FillPortion(1)),
        container(transport)
            .width(Length::FillPortion(2))
            .center_x(Length::FillPortion(2)),
        container(right_controls).width(Length::FillPortion(1)),
    ]
    .align_y(Alignment::Center)
    .width(Length::Fill);

    container(
        column![progress_row, controls_row]
            .spacing(10)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(Padding {
        top: 6.0,
        right: 32.0,
        bottom: 18.0,
        left: 32.0,
    })
    .style(theme::transparent_container(pal))
    .into()
}
