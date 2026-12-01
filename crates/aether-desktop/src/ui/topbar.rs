use iced::widget::{button, container, mouse_area, row, space, text};
use iced::{Alignment, Background, Border, Color, Element, Length};

use crate::message::Message;
use crate::theme::{self, AetherPalette};
use crate::ui::{icon, Icon};

pub fn view<'a>(
    can_back: bool,
    can_forward: bool,
    dynamic_accent: bool,
    queue_open: bool,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let back_btn = button(icon(
        Icon::Back,
        15.0,
        if can_back { pal.text } else { pal.text_muted },
    ))
    .padding([7, 9])
    .style(theme::glass_icon_button(pal))
    .on_press_maybe(can_back.then_some(Message::GoBack));

    let fwd_btn = button(icon(
        Icon::Forward,
        15.0,
        if can_forward { pal.text } else { pal.text_muted },
    ))
    .padding([7, 9])
    .style(theme::glass_icon_button(pal))
    .on_press_maybe(can_forward.then_some(Message::GoForward));

    let quick_search_pill = button(
        row![
            icon(Icon::Search, 14.0, pal.text_muted),
            text("Search songs, artists, albums...")
                .size(13)
                .font(theme::font_medium())
                .color(pal.text_muted),
            space().width(Length::Fill),
            container(
                text("Ctrl K")
                    .size(10)
                    .font(theme::font_semibold())
                    .color(pal.text_secondary),
            )
            .padding([3, 7])
            .style(|_| container::Style {
                background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.06))),
                border: Border {
                    color: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..Default::default()
            }),
        ]
        .spacing(9)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([8, 14])
    .style(move |_, status| {
        let bg = if matches!(status, button::Status::Hovered) {
            Color::from_rgba(1.0, 1.0, 1.0, 0.09)
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, 0.05)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: pal.text_secondary,
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
                width: 1.0,
                radius: 999.0.into(),
            },
            ..Default::default()
        }
    })
    .on_press(Message::OpenQuickSearch);

    let quick_search_box = container(quick_search_pill)
        .width(Length::FillPortion(3))
        .max_width(430);

    let accent_btn = button(
        row![
            icon(
                Icon::Sparkle,
                13.0,
                if dynamic_accent { pal.accent } else { pal.text_muted },
            ),
            text(if dynamic_accent { "Adaptive" } else { "Mono" })
                .size(12)
                .font(theme::font_medium())
                .color(pal.text_secondary),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([6, 11])
    .style(theme::glass_icon_button(pal))
    .on_press(Message::ToggleDynamicAccent(!dynamic_accent));

    let queue_btn = button(icon(
        Icon::Queue,
        15.0,
        if queue_open { pal.accent } else { pal.text_secondary },
    ))
    .padding([7, 9])
    .style(theme::glass_icon_button(pal))
    .on_press(Message::ToggleQueueDrawer);

    let win_controls = row![
        button(icon(Icon::Minimize, 13.0, pal.text_secondary))
            .padding([6, 8])
            .style(theme::subtle_button(pal))
            .on_press(Message::WindowMinimize),
        button(icon(Icon::Maximize, 12.0, pal.text_secondary))
            .padding([6, 8])
            .style(theme::subtle_button(pal))
            .on_press(Message::WindowToggleMaximize),
        button(icon(Icon::Close, 13.0, pal.text_secondary))
            .padding([6, 8])
            .style(theme::subtle_button(pal))
            .on_press(Message::WindowClose),
    ]
    .spacing(2);

    let drag_spacer_l = mouse_area(space().width(Length::Fill).height(Length::Fixed(36.0)))
        .on_press(Message::WindowDrag);
    let drag_spacer_r = mouse_area(space().width(Length::Fill).height(Length::Fixed(36.0)))
        .on_press(Message::WindowDrag);

    container(
        row![
            row![back_btn, fwd_btn].spacing(6),
            drag_spacer_l,
            quick_search_box,
            drag_spacer_r,
            row![accent_btn, queue_btn, win_controls]
                .spacing(6)
                .align_y(Alignment::Center),
        ]
        .padding([8, 18])
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(54.0))
    .width(Length::Fill)
    .style(theme::transparent_container(pal))
    .into()
}
