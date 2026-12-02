pub mod apple_lyrics_widget;
pub mod detail;
pub mod glyph_sprites;
pub mod home;
pub mod library;
pub mod lyrics_shader;
pub mod lyrics_view;
pub mod player_bar;
pub mod queue_drawer;
pub mod quick_search;
pub mod search;
pub mod settings;
pub mod sidebar;
pub mod topbar;

use aether_core::{ShelfItem, Track};
use iced::widget::{button, column, container, image, row, space, svg, text};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Shadow, Vector};

use crate::message::Message;
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::{ThumbCache, ThumbSize};

/// Crisp monochrome SVG icons embedded at compile time (Liner minimalist aesthetic).
#[derive(Debug, Clone, Copy)]
pub enum Icon {
    Home,
    Search,
    Library,
    Lyrics,
    Settings,
    Queue,
    Play,
    Pause,
    Next,
    Prev,
    Shuffle,
    Repeat,
    RepeatOne,
    Volume,
    Mute,
    Expand,
    Shrink,
    Back,
    Forward,
    Sidebar,
    Plus,
    Trash,
    Close,
    Minimize,
    Maximize,
    Disc,
    Sparkle,
    Heart,
    HeartFilled,
    User,
    Import,
    Sync,
    Check,
    Logo,
}

impl Icon {
    pub fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Home => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z"/></svg>"#,
            Self::Search => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.8-3.8"/></svg>"#,
            Self::Library => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/><path d="M12 6v7l3-1.5"/></svg>"#,
            Self::Lyrics => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h12M4 12h16M4 17h10"/></svg>"#,
            Self::Settings => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>"#,
            Self::Queue => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6h16M4 12h10M4 18h10M17 14l4 2.5-4 2.5z"/></svg>"#,
            Self::Play => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M8 5.1v13.8a.8.8 0 0 0 1.24.67l10.2-6.9a.8.8 0 0 0 0-1.34L9.24 4.43A.8.8 0 0 0 8 5.1z"/></svg>"#,
            Self::Pause => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="4.5" width="4.2" height="15" rx="1.2"/><rect x="13.8" y="4.5" width="4.2" height="15" rx="1.2"/></svg>"#,
            Self::Next => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M5.5 5.5v13l9.5-6.5z"/><rect x="16.5" y="5.5" width="2.2" height="13" rx="0.6"/></svg>"#,
            Self::Prev => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M18.5 5.5v13L9 12z"/><rect x="5.3" y="5.5" width="2.2" height="13" rx="0.6"/></svg>"#,
            Self::Shuffle => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M16 3h5v5M4 20 21 3M21 16v5h-5M15 15l6 6M4 4l5 5"/></svg>"#,
            Self::Repeat => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m17 2 4 4-4 4"/><path d="M3 11V9a4 4 0 0 1 4-4h14"/><path d="m7 22-4-4 4-4"/><path d="M21 13v2a4 4 0 0 1-4 4H3"/></svg>"#,
            Self::RepeatOne => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m17 2 4 4-4 4"/><path d="M3 11V9a4 4 0 0 1 4-4h14"/><path d="m7 22-4-4 4-4"/><path d="M21 13v2a4 4 0 0 1-4 4H3"/><path d="M12 10v5"/></svg>"#,
            Self::Volume => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5 6 9H3v6h3l5 4z"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/><path d="M18.5 5.5a9 9 0 0 1 0 13"/></svg>"#,
            Self::Mute => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5 6 9H3v6h3l5 4z"/><path d="m21 9-5 6M16 9l5 6"/></svg>"#,
            Self::Expand => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7"/></svg>"#,
            Self::Shrink => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 14h6v6M20 10h-6V4M14 10l7-7M3 21l7-7"/></svg>"#,
            Self::Back => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m15 18-6-6 6-6"/></svg>"#,
            Self::Forward => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"/></svg>"#,
            Self::Sidebar => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/></svg>"#,
            Self::Plus => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>"#,
            Self::Trash => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18M8 6V4h8v2M19 6l-1 14H6L5 6"/></svg>"#,
            Self::Close => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="m18 6-12 12M6 6l12 12"/></svg>"#,
            Self::Minimize => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M6 12h12"/></svg>"#,
            Self::Maximize => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><rect x="6" y="6" width="12" height="12" rx="1.5"/></svg>"#,
            Self::Disc => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="2.5"/></svg>"#,
            Self::Sparkle => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l2.2 6.8L21 12l-6.8 2.2L12 21l-2.2-6.8L3 12l6.8-2.2z"/></svg>"#,
            Self::Heart => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M19.5 12.57 12 20l-7.5-7.43A5 5 0 1 1 12 6.01a5 5 0 1 1 7.5 6.56z"/></svg>"#,
            Self::HeartFilled => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M12 20.6 4.1 13A5.5 5.5 0 0 1 12 5.3 5.5 5.5 0 0 1 19.9 13z"/></svg>"#,
            Self::User => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/></svg>"#,
            Self::Import => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v12"/><path d="m7 10 5 5 5-5"/><path d="M5 20h14"/></svg>"#,
            Self::Sync => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/></svg>"#,
            Self::Check => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 6 9 17l-5-5"/></svg>"#,
            Self::Logo => include_bytes!("../../../../assets/aetherplay-mark.svg"),
        }
    }
}

pub fn icon<'a, Message: 'a>(kind: Icon, px: f32, color: Color) -> Element<'a, Message> {
    let handle = svg::Handle::from_memory(kind.svg_bytes());
    svg(handle)
        .width(Length::Fixed(px))
        .height(Length::Fixed(px))
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
}

/// Renders an artwork thumbnail from the LRU cache or a sleek Liner placeholder tile.
pub fn artwork_box<'a, Message: 'a>(
    thumbs: &ThumbCache,
    url: Option<&str>,
    size: ThumbSize,
    px: f32,
    radius: f32,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let handle = url.and_then(|u| {
        let key_order = match size {
            ThumbSize::Large600 => [ThumbSize::Large600, ThumbSize::Small256],
            ThumbSize::Small256 => [ThumbSize::Small256, ThumbSize::Large600],
        };
        key_order.into_iter().find_map(|sz| {
            let _ = sz;
            // Read-only lookup: avoid mutating LRU inside view()
            thumbs_peek(thumbs, u, sz)
        })
    });

    let shadow = if px >= 180.0 {
        Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 22.0,
        }
    } else {
        Shadow::default()
    };

    if let Some(h) = handle {
        container(
            image(h)
                .width(Length::Fixed(px))
                .height(Length::Fixed(px))
                .content_fit(ContentFit::Cover)
                .border_radius(radius),
        )
        .width(Length::Fixed(px))
        .height(Length::Fixed(px))
        .style(move |_| iced::widget::container::Style {
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.09),
                width: 1.0,
                radius: radius.into(),
            },
            shadow,
            ..Default::default()
        })
        .into()
    } else {
        container(icon(Icon::Disc, px * 0.40, pal.text_muted))
            .width(Length::Fixed(px))
            .height(Length::Fixed(px))
            .center_x(Length::Fixed(px))
            .center_y(Length::Fixed(px))
            .style(move |_| iced::widget::container::Style {
                background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.04))),
                border: Border {
                    color: pal.border,
                    width: 1.0,
                    radius: radius.into(),
                },
                shadow,
                ..Default::default()
            })
            .into()
    }
}

fn thumbs_peek(thumbs: &ThumbCache, url: &str, size: ThumbSize) -> Option<image::Handle> {
    thumbs.peek(url, size).cloned()
}

/// Shared Liner-style track row used by Home Quick Picks, Search, Library, and Collection Detail.
#[allow(clippy::too_many_arguments)]
pub fn track_row<'a>(
    track: &Track,
    index: Option<usize>,
    is_playing: bool,
    show_enqueue: bool,
    is_liked: Option<bool>,
    on_press: Message,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let left_badge: Element<'a, Message> = if let Some(idx) = index {
        container(
            text(format!("{:02}", idx + 1))
                .size(12)
                .font(theme::font_medium())
                .color(if is_playing { pal.accent } else { pal.text_muted }),
        )
        .width(Length::Fixed(28.0))
        .center_x(Length::Fixed(28.0))
        .into()
    } else {
        artwork_box(
            thumbs,
            track.thumbnail_url.as_deref(),
            ThumbSize::Small256,
            44.0,
            8.0,
            pal,
        )
    };

    let (title_txt, title_shaping) = theme::safe_text(&track.title);
    let (artist_txt, artist_shaping) = theme::safe_text(&track.artist_display());
    let (album_txt, album_shaping) = theme::safe_text(
        track
            .album
            .as_ref()
            .map(|a| a.title.as_str())
            .unwrap_or(""),
    );

    let main_btn = button(
        row![
            left_badge,
            column![
                text(title_txt)
                    .size(14)
                    .font(if is_playing {
                        theme::font_semibold()
                    } else {
                        theme::font_medium()
                    })
                    .shaping(title_shaping)
                    .color(if is_playing { pal.accent } else { pal.text }),
                text(artist_txt)
                    .size(12)
                    .shaping(artist_shaping)
                    .color(pal.text_secondary),
            ]
            .spacing(2)
            .width(Length::FillPortion(4)),
            text(album_txt)
                .size(12)
                .shaping(album_shaping)
                .color(pal.text_muted)
                .width(Length::FillPortion(2)),
            text(track.duration_display())
                .size(12)
                .color(pal.text_muted),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([8, 12])
    .style(theme::row_button(pal, is_playing))
    .on_press(on_press);

    if is_liked.is_some() || show_enqueue {
        let mut r = row![main_btn].spacing(4).align_y(Alignment::Center);
        if let Some(liked) = is_liked {
            r = r.push(
                button(icon(
                    if liked { Icon::HeartFilled } else { Icon::Heart },
                    14.5,
                    if liked { pal.accent } else { pal.text_muted },
                ))
                .padding([9, 8])
                .style(theme::subtle_button(pal))
                .on_press(Message::ToggleLikeTrack(track.clone())),
            );
        }
        if show_enqueue {
            r = r.push(
                button(icon(Icon::Plus, 15.0, pal.text_secondary))
                    .padding([9, 9])
                    .style(theme::subtle_button(pal))
                    .on_press(Message::EnqueueTrack(track.clone())),
            );
        }
        r.into()
    } else {
        main_btn.into()
    }
}

/// Shared Liner-style frameless artwork card for Home shelves and Search grids.
pub fn shelf_card<'a>(
    item: &ShelfItem,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let (title, subtitle, thumb_url, is_artist, action) = match item {
        ShelfItem::Track(t) => (
            t.title.clone(),
            t.artist_display(),
            t.thumbnail_url.as_deref(),
            false,
            Message::PlayTrack(t.clone()),
        ),
        ShelfItem::Album {
            browse_id,
            title,
            subtitle,
            thumbnail_url,
        } => (
            title.clone(),
            subtitle.clone(),
            thumbnail_url.as_deref(),
            false,
            Message::OpenCollection(browse_id.clone()),
        ),
        ShelfItem::Playlist {
            browse_id,
            title,
            subtitle,
            thumbnail_url,
        } => (
            title.clone(),
            subtitle.clone(),
            thumbnail_url.as_deref(),
            false,
            Message::OpenCollection(browse_id.clone()),
        ),
        ShelfItem::Artist {
            browse_id,
            name,
            subtitle,
            thumbnail_url,
        } => (
            name.clone(),
            subtitle.clone(),
            thumbnail_url.as_deref(),
            true,
            Message::OpenCollection(browse_id.clone()),
        ),
    };

    let radius = if is_artist { 84.0 } else { 14.0 };
    let art = artwork_box(thumbs, thumb_url, ThumbSize::Small256, 168.0, radius, pal);

    let title_disp = truncate_chars(&title, 30);
    let sub_disp = truncate_chars(&subtitle, 34);
    let (title_txt, title_shaping) = theme::safe_text(&title_disp);
    let (sub_txt, sub_shaping) = theme::safe_text(&sub_disp);
    button(
        column![
            art,
            space().height(8),
            text(title_txt)
                .size(13.5)
                .font(theme::font_semibold())
                .shaping(title_shaping)
                .color(pal.text),
            text(sub_txt)
                .size(12)
                .shaping(sub_shaping)
                .color(pal.text_secondary),
        ]
        .spacing(2)
        .width(Length::Fixed(168.0)),
    )
    .padding(10)
    .style(theme::frameless_card_button(pal))
    .on_press(action)
    .into()
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
