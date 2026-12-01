use aether_core::Track;
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length};

use crate::message::Message;
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::{ThumbCache, ThumbSize};
use crate::ui::{artwork_box, icon, Icon};

pub fn view<'a>(
    queue: &[Track],
    current_index: Option<usize>,
    autoplay_radio: bool,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let header = row![
        column![
            text("Up Next")
                .size(16)
                .font(theme::font_semibold())
                .color(pal.text),
            text(if autoplay_radio {
                "Autoplay Radio active"
            } else {
                "Manual queue"
            })
            .size(11)
            .color(pal.text_muted),
        ]
        .spacing(2),
        space().width(Length::Fill),
        button(
            row![
                icon(Icon::Trash, 13.0, pal.text_secondary),
                text("Clear")
                    .size(12)
                    .font(theme::font_medium())
                    .color(pal.text_secondary),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([6, 10])
        .style(theme::subtle_button(pal))
        .on_press_maybe((!queue.is_empty()).then_some(Message::ClearQueue)),
    ]
    .align_y(Alignment::Center);

    let mut list = column![].spacing(4);
    if queue.is_empty() {
        list = list.push(
            container(
                text("Queue is empty.\nPlay a track or add songs to build your mix.")
                    .size(13)
                    .color(pal.text_muted),
            )
            .padding([28, 8]),
        );
    } else {
        for (idx, track) in queue.iter().enumerate() {
            let is_current = current_index == Some(idx);
            let artist = track.artist_display();
            let (title_txt, title_shaping) = theme::safe_text(&track.title);
            let (artist_txt, artist_shaping) = theme::safe_text(&artist);
            let row_content = row![
                button(
                    row![
                        artwork_box(
                            thumbs,
                            track.thumbnail_url.as_deref(),
                            ThumbSize::Small256,
                            40.0,
                            8.0,
                            pal,
                        ),
                        column![
                            text(title_txt)
                                .size(13)
                                .font(if is_current {
                                    theme::font_semibold()
                                } else {
                                    theme::font_medium()
                                })
                                .shaping(title_shaping)
                                .color(if is_current { pal.accent } else { pal.text }),
                            text(artist_txt)
                                .size(11)
                                .shaping(artist_shaping)
                                .color(pal.text_secondary),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([6, 8])
                .style(theme::row_button(pal, is_current))
                .on_press(Message::JumpToQueue(idx)),
                button(icon(Icon::Close, 13.0, pal.text_muted))
                    .padding(6)
                    .style(theme::subtle_button(pal))
                    .on_press(Message::RemoveFromQueue(idx)),
            ]
            .spacing(2)
            .align_y(Alignment::Center);

            list = list.push(row_content);
        }
    }

    container(
        column![
            header,
            space().height(12),
            container(space().height(1))
                .width(Length::Fill)
                .style(theme::hairline_rule(pal)),
            space().height(10),
            scrollable(list)
                .height(Length::Fill)
                .style(theme::liner_scrollable(pal)),
        ]
        .padding([16, 14]),
    )
    .width(Length::Fixed(308.0))
    .height(Length::Fill)
    .style(theme::floating_glass_panel(pal))
    .into()
}
