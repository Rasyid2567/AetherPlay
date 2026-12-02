use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Element, Length};

use crate::message::{Message, Page};
use crate::theme::{self, AetherPalette};
use crate::ui::{icon, Icon};

pub fn view<'a>(
    active_page: &Page,
    collapsed: bool,
    queue_count: usize,
    cache_mb: f64,
    ytm_account_name: Option<&str>,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let width = if collapsed { 68.0 } else { 220.0 };

    let brand = if collapsed {
        container(icon(Icon::Logo, 22.0, pal.accent))
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding([14, 0])
    } else {
        container(
            row![
                icon(Icon::Logo, 22.0, pal.accent),
                text("AetherPlay")
                    .size(16)
                    .font(theme::font_bold())
                    .color(pal.text),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([12, 12])
    };

    let nav_items = [
        (Icon::Home, "Home", Page::Home),
        (Icon::Search, "Search", Page::Search),
        (Icon::Library, "Library", Page::Library),
        (Icon::Lyrics, "Lyrics", Page::Lyrics),
        (Icon::Settings, "Settings", Page::Settings),
    ];

    let mut nav_col = column![brand].spacing(4);
    if !collapsed {
        nav_col = nav_col.push(
            container(
                text("MENU")
                    .size(10)
                    .font(theme::font_semibold())
                    .color(pal.text_muted),
            )
            .padding([8, 12]),
        );
    } else {
        nav_col = nav_col.push(space().height(6));
    }

    for (ic, label, page) in nav_items {
        let is_active = match (active_page, &page) {
            (Page::LocalPlaylist(_), Page::Library) => true,
            (Page::Collection(_), Page::Home) => false,
            _ => active_page == &page,
        };
        let fg = if is_active { pal.text } else { pal.text_secondary };
        let content: Element<'a, Message> = if collapsed {
            container(icon(ic, 18.0, if is_active { pal.accent } else { fg }))
                .width(Length::Fill)
                .center_x(Length::Fill)
                .into()
        } else {
            row![
                icon(ic, 17.0, if is_active { pal.accent } else { fg }),
                text(label)
                    .size(14)
                    .font(if is_active {
                        theme::font_semibold()
                    } else {
                        theme::font_medium()
                    })
                    .color(fg),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
        };

        nav_col = nav_col.push(
            button(content)
                .width(Length::Fill)
                .padding(if collapsed { [10, 0] } else { [10, 12] })
                .style(theme::nav_button(pal, is_active))
                .on_press(Message::Navigate(page)),
        );
    }

    let footer: Element<'a, Message> = if collapsed {
        button(
            container(icon(Icon::Sidebar, 16.0, pal.text_muted))
                .width(Length::Fill)
                .center_x(Length::Fill),
        )
        .width(Length::Fill)
        .padding([10, 0])
        .style(theme::subtle_button(pal))
        .on_press(Message::ToggleSidebar)
        .into()
    } else {
        let acct_label = ytm_account_name.unwrap_or("Connect Account");
        let (acct_txt, acct_shaping) = theme::safe_text(acct_label);
        let acct_btn = button(
            row![
                icon(
                    Icon::User,
                    14.0,
                    if ytm_account_name.is_some() {
                        pal.accent
                    } else {
                        pal.text_muted
                    }
                ),
                text(acct_txt)
                    .size(12)
                    .font(theme::font_medium())
                    .shaping(acct_shaping)
                    .color(if ytm_account_name.is_some() {
                        pal.text
                    } else {
                        pal.text_secondary
                    }),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([7, 8])
        .style(theme::nav_button(pal, false))
        .on_press(Message::Navigate(Page::Settings));

        column![
            acct_btn,
            space().height(6),
            container(space().height(1))
                .width(Length::Fill)
                .style(theme::hairline_rule(pal)),
            space().height(8),
            row![
                column![
                    text(format!("Queue · {queue_count} tracks"))
                        .size(11)
                        .font(theme::font_medium())
                        .color(pal.text_muted),
                    text(format!("Audio cache · {cache_mb:.1} MB"))
                        .size(11)
                        .color(pal.text_muted),
                ]
                .spacing(2),
                space().width(Length::Fill),
                button(icon(Icon::Sidebar, 15.0, pal.text_secondary))
                    .padding(7)
                    .style(theme::subtle_button(pal))
                    .on_press(Message::ToggleSidebar),
            ]
            .align_y(Alignment::Center),
        ]
        .padding([0, 4])
        .into()
    };

    let rail = container(
        column![
            nav_col,
            space().height(Length::Fill),
            footer,
        ]
        .padding([10, 10]),
    )
    .width(Length::Fixed(width - 1.0))
    .height(Length::Fill)
    .style(theme::glass_sidebar(pal));

    // Single crisp 1px vertical hairline divider on right edge ("Glass, not boxes").
    row![
        rail,
        container(space().width(1).height(Length::Fill))
            .width(Length::Fixed(1.0))
            .height(Length::Fill)
            .style(theme::hairline_rule(pal)),
    ]
    .width(Length::Fixed(width))
    .height(Length::Fill)
    .into()
}
