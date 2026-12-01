use aether_core::{format_duration, RepeatMode, Track};
use iced::widget::{button, column, container, row, slider, space, text};
use iced::{Alignment, Color, Element, Length};

use crate::message::{Message, Page};
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::{ThumbCache, ThumbSize};
use crate::ui::{artwork_box, icon, Icon};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    track: Option<&Track>,
    thumbs: &ThumbCache,
    is_playing: bool,
    is_buffering: bool,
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
    let left: Element<'a, Message> = if let Some(t) = track {
        let thumb = artwork_box(
            thumbs,
            t.thumbnail_url.as_deref(),
            ThumbSize::Small256,
            52.0,
            10.0,
            pal,
        );
        let subtitle = if is_buffering {
            "Buffering audio...".to_string()
        } else {
            t.artist_display()
        };

        let (title_txt, title_shaping) = theme::safe_text(&t.title);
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

        if let Some(msg) = toast {
            row![
                container(track_info).width(Length::FillPortion(2)),
                container(
                    text(msg.to_string())
                        .size(11)
                        .font(theme::font_medium())
                        .color(pal.text),
                )
                .padding([4, 10])
                .style(theme::toast_pill(pal)),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::FillPortion(3))
            .into()
        } else {
            container(track_info).width(Length::FillPortion(3)).into()
        }
    } else {
        row![
            container(icon(Icon::Logo, 20.0, pal.text_muted))
                .width(Length::Fixed(52.0))
                .height(Length::Fixed(52.0))
                .center_x(Length::Fixed(52.0))
                .center_y(Length::Fixed(52.0))
                .style(theme::card_container(pal)),
            column![
                text("Ready to play")
                    .size(14)
                    .font(theme::font_semibold())
                    .color(pal.text_secondary),
                text("Press Ctrl+K or pick a track")
                    .size(12)
                    .color(pal.text_muted),
            ]
            .spacing(2),
        ]
        .spacing(12)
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
                18.0,
                Color::from_rgb8(0x08, 0x08, 0x0B)
            ))
            .width(Length::Fixed(38.0))
            .height(Length::Fixed(38.0))
            .center_x(Length::Fixed(38.0))
            .center_y(Length::Fixed(38.0))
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

    let max_dur = dur_secs.max(1.0);
    let clamped_pos = pos_secs.clamp(0.0, max_dur);

    let progress_row = row![
        text(format_duration(clamped_pos as u64))
            .size(11)
            .font(theme::font_medium())
            .color(pal.text_muted),
        slider(0.0..=max_dur, clamped_pos, Message::SeekChanged)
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
        .spacing(5)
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
