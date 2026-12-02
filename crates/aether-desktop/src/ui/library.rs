use std::collections::HashSet;

use aether_core::{
    LibraryTab, LocalPlaylist, LocalPlaylistDetail, ShelfItem, SpotifyPlaylistSummary, Track,
    YtmLibrarySnapshot,
};
use iced::widget::{button, column, container, row, scrollable, space, text, text_input, Row};
use iced::{Alignment, Background, Border, Color, Element, Length};

use crate::message::{Message, Page};
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::{ThumbCache, ThumbSize};
use crate::ui::{artwork_box, icon, shelf_card, track_row, truncate_chars, Icon};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    active_tab: LibraryTab,
    ytm_connected: bool,
    library_syncing: bool,
    library_error: Option<&str>,
    ytm_library: &YtmLibrarySnapshot,
    liked_tracks: &[Track],
    liked_ids: &HashSet<String>,
    recent_tracks: &[Track],
    local_playlists: &[LocalPlaylist],
    active_video_id: Option<&str>,
    show_create_playlist: bool,
    new_playlist_name: &str,
    show_spotify_import: bool,
    spotify_url_input: &str,
    spotify_connected: bool,
    spotify_playlists: &[SpotifyPlaylistSummary],
    spotify_playlists_loading: bool,
    import_status: Option<&(String, usize, usize, usize)>,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let sync_btn = if ytm_connected {
        button(
            row![
                icon(Icon::Sync, 13.5, pal.text),
                text(if library_syncing { "Syncing..." } else { "Sync YTM" })
                    .size(12.5)
                    .font(theme::font_medium())
                    .color(pal.text),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([8, 14])
        .style(theme::pill_button(pal, false))
        .on_press_maybe((!library_syncing).then_some(Message::SyncYtmLibrary))
    } else {
        button(
            row![
                icon(Icon::User, 13.5, pal.text),
                text("Connect YTM")
                    .size(12.5)
                    .font(theme::font_medium())
                    .color(pal.text),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([8, 14])
        .style(theme::pill_button(pal, false))
        .on_press(Message::Navigate(Page::Settings))
    };

    let import_btn = button(
        row![
            icon(
                Icon::Import,
                13.5,
                if show_spotify_import {
                    Color::from_rgb8(0x08, 0x08, 0x0B)
                } else {
                    pal.text
                }
            ),
            text("Import Spotify")
                .size(12.5)
                .font(theme::font_medium()),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([8, 14])
    .style(theme::pill_button(pal, show_spotify_import))
    .on_press(Message::ToggleSpotifyImportPanel);

    let new_pl_btn = button(
        row![
            icon(
                Icon::Plus,
                13.5,
                if show_create_playlist {
                    Color::from_rgb8(0x08, 0x08, 0x0B)
                } else {
                    pal.text
                }
            ),
            text("New Playlist")
                .size(12.5)
                .font(theme::font_medium()),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([8, 14])
    .style(theme::pill_button(pal, show_create_playlist))
    .on_press(Message::ToggleCreatePlaylistPanel);

    let header = row![
        column![
            text("Library")
                .size(26)
                .font(theme::font_bold())
                .color(pal.text),
            text(if ytm_connected {
                "Synced with your YouTube Music account, local playlists & Spotify imports."
            } else {
                "Local likes, playlists & Spotify imports — connect YouTube Music in Settings to sync cloud library."
            })
            .size(12.5)
            .color(pal.text_secondary),
        ]
        .spacing(3)
        .width(Length::Fill),
        row![sync_btn, import_btn, new_pl_btn]
            .spacing(8)
            .align_y(Alignment::Center),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let mut tabs = Row::new().spacing(8);
    for tab in LibraryTab::ALL {
        tabs = tabs.push(
            button(text(tab.label()).size(12.5).font(theme::font_medium()))
                .padding([7, 15])
                .style(theme::pill_button(pal, tab == active_tab))
                .on_press(Message::LibraryTabSelected(tab)),
        );
    }

    let mut body = column![header, tabs].spacing(14);

    if let Some((pname, done, total, matched)) = import_status {
        body = body.push(import_progress_banner(pname, *done, *total, *matched, pal));
    }

    if let Some(err) = library_error {
        let (err_txt, err_shaping) = theme::safe_text(err);
        body = body.push(
            container(
                text(format!("Library sync warning: {err_txt}"))
                    .size(12.5)
                    .shaping(err_shaping)
                    .color(pal.text_secondary),
            )
            .padding(12)
            .style(theme::card_container(pal)),
        );
    }

    if show_create_playlist {
        body = body.push(create_playlist_panel(new_playlist_name, pal));
    }

    if show_spotify_import {
        body = body.push(spotify_import_panel(
            spotify_url_input,
            spotify_connected,
            spotify_playlists,
            spotify_playlists_loading,
            import_status.is_some(),
            pal,
        ));
    }

    let tab_body: Element<'a, Message> = match active_tab {
        LibraryTab::Playlists => playlists_tab(
            local_playlists,
            &ytm_library.playlists,
            ytm_connected,
            thumbs,
            pal,
        ),
        LibraryTab::Liked => liked_tab(liked_tracks, liked_ids, active_video_id, thumbs, pal),
        LibraryTab::Albums => shelf_grid_tab(
            &ytm_library.albums,
            ytm_connected,
            "No saved albums synced from YouTube Music yet.",
            thumbs,
            pal,
        ),
        LibraryTab::Artists => shelf_grid_tab(
            &ytm_library.artists,
            ytm_connected,
            "No followed artists synced from YouTube Music yet.",
            thumbs,
            pal,
        ),
        LibraryTab::History => history_tab(
            &ytm_library.history,
            recent_tracks,
            liked_ids,
            active_video_id,
            thumbs,
            pal,
        ),
    };

    body = body.push(tab_body);

    scrollable(
        container(body)
            .padding(iced::Padding {
                top: 14.0,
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

pub fn local_playlist_view<'a>(
    detail: Option<&LocalPlaylistDetail>,
    ytm_connected: bool,
    exporting_ytm: bool,
    active_video_id: Option<&str>,
    liked_ids: &HashSet<String>,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let Some(pl_detail) = detail else {
        return container(
            text("Playlist not found.")
                .size(14)
                .color(pal.text_muted),
        )
        .padding(28)
        .into();
    };

    let pl = &pl_detail.playlist;
    let cover = artwork_box(
        thumbs,
        pl.thumbnail_url.as_deref(),
        ThumbSize::Large600,
        184.0,
        16.0,
        pal,
    );

    let (title_txt, title_shaping) = theme::safe_text(&pl.name);
    let source_label = if pl.source == "spotify" {
        "Spotify Import"
    } else {
        "Local Playlist"
    };

    let play_all = button(
        row![
            icon(Icon::Play, 14.0, Color::from_rgb8(0x08, 0x08, 0x0B)),
            text("Play All").size(13).font(theme::font_semibold()),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    )
    .padding([10, 18])
    .style(theme::white_pill_button())
    .on_press_maybe(
        (!pl_detail.tracks.is_empty()).then(|| Message::PlayTrackList {
            tracks: pl_detail.tracks.clone(),
            start_index: 0,
        }),
    );

    let queue_all = button(
        row![
            icon(Icon::Plus, 14.0, pal.text),
            text("Add to Queue")
                .size(13)
                .font(theme::font_medium())
                .color(pal.text),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([10, 16])
    .style(theme::pill_button(pal, false))
    .on_press_maybe(
        (!pl_detail.tracks.is_empty()).then(|| Message::EnqueueTracks(pl_detail.tracks.clone())),
    );

    let mut action_row = row![play_all, queue_all].spacing(10);
    if ytm_connected {
        action_row = action_row.push(
            button(
                text(if exporting_ytm {
                    "Saving to YTM..."
                } else {
                    "Save to YouTube Music"
                })
                .size(13)
                .font(theme::font_medium())
                .color(pal.text),
            )
            .padding([10, 16])
            .style(theme::pill_button(pal, false))
            .on_press_maybe(
                (!exporting_ytm && !pl_detail.tracks.is_empty())
                    .then(|| Message::ExportLocalPlaylistToYtm(pl.id.clone())),
            ),
        );
    }

    action_row = action_row.push(
        button(
            row![
                icon(Icon::Trash, 13.5, pal.text_secondary),
                text("Delete")
                    .size(12.5)
                    .font(theme::font_medium())
                    .color(pal.text_secondary),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([10, 14])
        .style(theme::pill_button(pal, false))
        .on_press(Message::DeleteLocalPlaylist(pl.id.clone())),
    );

    let mut info_col = column![
        container(
            text(source_label)
                .size(11)
                .font(theme::font_semibold())
                .color(pal.accent),
        )
        .padding([3, 10])
        .style(theme::toast_pill(pal)),
        text(title_txt)
            .size(28)
            .font(theme::font_bold())
            .shaping(title_shaping)
            .color(pal.text),
        text(format!("{} tracks", pl_detail.tracks.len()))
            .size(13)
            .color(pal.text_secondary),
    ]
    .spacing(6);

    if let Some(desc) = &pl.description {
        if !desc.is_empty() {
            let trimmed = truncate_chars(desc, 140);
            let (d_txt, d_shaping) = theme::safe_text(&trimmed);
            info_col = info_col.push(
                text(d_txt)
                    .size(12)
                    .shaping(d_shaping)
                    .color(pal.text_muted),
            );
        }
    }

    info_col = info_col.push(space().height(8));
    info_col = info_col.push(action_row);

    let header = container(
        row![cover, info_col]
            .spacing(24)
            .align_y(Alignment::End),
    )
    .padding(20)
    .width(Length::Fill)
    .style(theme::hero_card(pal));

    let mut track_list = column![].spacing(4);
    if pl_detail.tracks.is_empty() {
        track_list = track_list.push(
            container(
                text("This playlist is empty.")
                    .size(13.5)
                    .color(pal.text_muted),
            )
            .padding([18, 6]),
        );
    } else {
        for (idx, t) in pl_detail.tracks.iter().enumerate() {
            let is_playing = active_video_id == Some(t.video_id.as_str());
            let row_item = track_row(
                t,
                Some(idx),
                is_playing,
                true,
                Some(liked_ids.contains(&t.video_id)),
                Message::PlayTrackList {
                    tracks: pl_detail.tracks.clone(),
                    start_index: idx,
                },
                thumbs,
                pal,
            );
            let full_row = row![
                container(row_item).width(Length::Fill),
                button(icon(Icon::Trash, 14.0, pal.text_muted))
                    .padding([9, 8])
                    .style(theme::subtle_button(pal))
                    .on_press(Message::RemoveTrackFromLocalPlaylist {
                        playlist_id: pl.id.clone(),
                        position: idx,
                    }),
            ]
            .spacing(4)
            .align_y(Alignment::Center);
            track_list = track_list.push(full_row);
        }
    }

    scrollable(
        container(
            column![header, space().height(16), track_list].spacing(4),
        )
        .padding(iced::Padding {
            top: 14.0,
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

fn import_progress_banner<'a>(
    pname: &str,
    done: usize,
    total: usize,
    matched: usize,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let (name_txt, name_shaping) = theme::safe_text(pname);
    let safe_total = total.max(1);
    let filled = done.min(safe_total).max(1) as u16;
    let remaining = safe_total.saturating_sub(done) as u16;

    let mut bar_row = row![
        container(space().height(4))
            .width(Length::FillPortion(filled))
            .height(Length::Fixed(4.0))
            .style(move |_| container::Style {
                background: Some(Background::Color(pal.accent)),
                border: Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
    ];
    if remaining > 0 {
        bar_row = bar_row.push(
            container(space().height(4))
                .width(Length::FillPortion(remaining))
                .height(Length::Fixed(4.0)),
        );
    }

    container(
        column![
            row![
                text(format!("Matching Spotify tracks · "))
                    .size(12.5)
                    .font(theme::font_semibold())
                    .color(pal.accent),
                text(name_txt)
                    .size(12.5)
                    .font(theme::font_semibold())
                    .shaping(name_shaping)
                    .color(pal.text),
                space().width(Length::Fill),
                text(format!("{done}/{total} checked · {matched} matched"))
                    .size(12)
                    .color(pal.text_secondary),
            ]
            .align_y(Alignment::Center),
            container(bar_row)
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.12))),
                    border: Border {
                        radius: 999.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
        ]
        .spacing(8),
    )
    .padding(14)
    .width(Length::Fill)
    .style(theme::floating_glass_panel(pal))
    .into()
}

fn create_playlist_panel<'a>(name: &str, pal: AetherPalette) -> Element<'a, Message> {
    container(
        row![
            text_input("New playlist name...", name)
                .on_input(Message::NewPlaylistNameInput)
                .on_submit(Message::CreateLocalPlaylist)
                .padding([9, 14])
                .size(13)
                .style(theme::liner_input(pal))
                .width(Length::Fill),
            button(text("Create Playlist").size(12.5).font(theme::font_semibold()))
                .padding([9, 16])
                .style(theme::white_pill_button())
                .on_press_maybe((!name.trim().is_empty()).then_some(Message::CreateLocalPlaylist)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding(14)
    .width(Length::Fill)
    .style(theme::floating_glass_panel(pal))
    .into()
}

fn spotify_import_panel<'a>(
    url_input: &str,
    spotify_connected: bool,
    spotify_playlists: &[SpotifyPlaylistSummary],
    spotify_loading: bool,
    import_busy: bool,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let url_row = row![
        text_input("Paste Spotify playlist/album/track URL (e.g. https://open.spotify.com/playlist/...)", url_input)
            .on_input(Message::SpotifyUrlInputChanged)
            .on_submit(Message::StartSpotifyUrlImport)
            .padding([9, 14])
            .size(12.5)
            .style(theme::liner_input(pal))
            .width(Length::Fill),
        button(
            text(if import_busy { "Matching..." } else { "Import & Match" })
                .size(12.5)
                .font(theme::font_semibold()),
        )
        .padding([9, 16])
        .style(theme::white_pill_button())
        .on_press_maybe(
            (!import_busy && !url_input.trim().is_empty()).then_some(Message::StartSpotifyUrlImport)
        ),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let mut card = column![
        text("Import Spotify Playlists to AetherPlay")
            .size(15)
            .font(theme::font_semibold())
            .color(pal.accent),
        text("Public Spotify URLs import right away. Tracks are automatically matched to YouTube Music audio.")
            .size(12)
            .color(pal.text_muted),
        url_row,
    ]
    .spacing(10);

    if spotify_connected {
        let oauth_header = row![
            text("Your Spotify Playlists")
                .size(13.5)
                .font(theme::font_semibold())
                .color(pal.text),
            space().width(Length::Fill),
            button(
                text(if spotify_loading { "Loading..." } else { "Refresh" })
                    .size(11.5)
                    .font(theme::font_medium())
                    .color(pal.text_secondary),
            )
            .padding([5, 11])
            .style(theme::pill_button(pal, false))
            .on_press_maybe((!spotify_loading).then_some(Message::RefreshSpotifyPlaylists)),
        ]
        .align_y(Alignment::Center);

        let mut list = column![].spacing(6);
        for sp in spotify_playlists.iter().take(25) {
            let (name_txt, name_shaping) = theme::safe_text(&sp.name);
            let sub = if sp.track_count > 0 {
                format!("{} · {} tracks", sp.owner, sp.track_count)
            } else {
                sp.owner.clone()
            };
            let (sub_txt, sub_shaping) = theme::safe_text(&sub);

            list = list.push(
                row![
                    column![
                        text(name_txt)
                            .size(13)
                            .font(theme::font_medium())
                            .shaping(name_shaping)
                            .color(pal.text),
                        text(sub_txt)
                            .size(11.5)
                            .shaping(sub_shaping)
                            .color(pal.text_muted),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    button(
                        text("Import")
                            .size(11.5)
                            .font(theme::font_medium())
                            .color(pal.text),
                    )
                    .padding([6, 13])
                    .style(theme::pill_button(pal, false))
                    .on_press_maybe((!import_busy).then(|| Message::StartSpotifyOauthPlaylistImport {
                        id: sp.id.clone(),
                        name: sp.name.clone(),
                    })),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }

        card = card.push(oauth_header);
        if !spotify_playlists.is_empty() {
            card = card.push(
                container(
                    scrollable(list)
                        .height(Length::Shrink)
                        .style(theme::liner_scrollable(pal)),
                )
                .max_height(210),
            );
        }
    } else {
        card = card.push(
            row![
                text("Want to pick from your private Spotify playlists or Spotify Liked Songs?")
                    .size(12)
                    .color(pal.text_secondary),
                space().width(Length::Fill),
                button(
                    text("Connect Spotify OAuth")
                        .size(11.5)
                        .font(theme::font_medium())
                        .color(pal.text),
                )
                .padding([6, 12])
                .style(theme::pill_button(pal, false))
                .on_press(Message::Navigate(Page::Settings)),
            ]
            .align_y(Alignment::Center),
        );
    }

    container(card)
        .padding(18)
        .width(Length::Fill)
        .style(theme::floating_glass_panel(pal))
        .into()
}

fn playlists_tab<'a>(
    local_playlists: &[LocalPlaylist],
    ytm_playlists: &[ShelfItem],
    ytm_connected: bool,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let mut col = column![].spacing(14);

    if !local_playlists.is_empty() {
        col = col.push(
            text("Imported & Local Playlists")
                .size(18)
                .font(theme::font_bold())
                .color(pal.text),
        );
        for chunk in local_playlists.chunks(4) {
            let mut r = Row::new().spacing(10);
            for pl in chunk {
                r = r.push(local_playlist_card(pl, thumbs, pal));
            }
            col = col.push(r);
        }
    }

    if !ytm_playlists.is_empty() {
        col = col.push(
            text("YouTube Music Playlists")
                .size(18)
                .font(theme::font_bold())
                .color(pal.text),
        );
        for chunk in ytm_playlists.chunks(4) {
            let mut r = Row::new().spacing(10);
            for item in chunk {
                r = r.push(shelf_card(item, thumbs, pal));
            }
            col = col.push(r);
        }
    }

    if local_playlists.is_empty() && ytm_playlists.is_empty() {
        let msg = if ytm_connected {
            "No playlists yet — import one from Spotify, click + New Playlist, or click Sync YTM."
        } else {
            "No playlists yet — import a public Spotify URL, click + New Playlist, or connect YouTube Music in Settings."
        };
        col = col.push(container(text(msg).size(13.5).color(pal.text_muted)).padding([18, 4]));
    }

    col.into()
}

fn local_playlist_card<'a>(
    pl: &LocalPlaylist,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let art = artwork_box(
        thumbs,
        pl.thumbnail_url.as_deref(),
        ThumbSize::Small256,
        168.0,
        14.0,
        pal,
    );
    let title_disp = truncate_chars(&pl.name, 30);
    let (title_txt, title_shaping) = theme::safe_text(&title_disp);
    let source_tag = if pl.source == "spotify" {
        "Spotify"
    } else {
        "Local"
    };
    let sub = format!("{source_tag} · {} songs", pl.track_count);

    button(
        column![
            art,
            space().height(8),
            text(title_txt)
                .size(13.5)
                .font(theme::font_semibold())
                .shaping(title_shaping)
                .color(pal.text),
            text(sub).size(12).color(pal.text_secondary),
        ]
        .spacing(2)
        .width(Length::Fixed(168.0)),
    )
    .padding(10)
    .style(theme::frameless_card_button(pal))
    .on_press(Message::OpenLocalPlaylist(pl.id.clone()))
    .into()
}

fn liked_tab<'a>(
    liked_tracks: &[Track],
    liked_ids: &HashSet<String>,
    active_video_id: Option<&str>,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let play_all = button(
        row![
            icon(Icon::Play, 13.5, Color::from_rgb8(0x08, 0x08, 0x0B)),
            text("Play Liked").size(12.5).font(theme::font_semibold()),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([9, 16])
    .style(theme::white_pill_button())
    .on_press_maybe((!liked_tracks.is_empty()).then(|| Message::PlayTrackList {
        tracks: liked_tracks.to_vec(),
        start_index: 0,
    }));

    let queue_all = button(
        row![
            icon(Icon::Plus, 13.5, pal.text),
            text("Queue All")
                .size(12.5)
                .font(theme::font_medium())
                .color(pal.text),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([9, 15])
    .style(theme::pill_button(pal, false))
    .on_press_maybe((!liked_tracks.is_empty()).then(|| Message::EnqueueTracks(liked_tracks.to_vec())));

    let header = container(
        row![
            icon(Icon::HeartFilled, 24.0, pal.accent),
            column![
                text("Liked Songs")
                    .size(20)
                    .font(theme::font_bold())
                    .color(pal.text),
                text(format!("{} tracks", liked_tracks.len()))
                    .size(12.5)
                    .color(pal.text_secondary),
            ]
            .spacing(2)
            .width(Length::Fill),
            row![play_all, queue_all].spacing(8),
        ]
        .spacing(14)
        .align_y(Alignment::Center),
    )
    .padding(18)
    .width(Length::Fill)
    .style(theme::hero_card(pal));

    let mut list = column![header, space().height(6)].spacing(4);
    if liked_tracks.is_empty() {
        list = list.push(
            container(
                text("Tap the heart icon on any track (or connect YouTube Music in Settings) to build your Liked Songs.")
                    .size(13.5)
                    .color(pal.text_muted),
            )
            .padding([16, 4]),
        );
    } else {
        for (idx, t) in liked_tracks.iter().enumerate() {
            let is_playing = active_video_id == Some(t.video_id.as_str());
            list = list.push(track_row(
                t,
                Some(idx),
                is_playing,
                true,
                Some(liked_ids.contains(&t.video_id)),
                Message::PlayTrackList {
                    tracks: liked_tracks.to_vec(),
                    start_index: idx,
                },
                thumbs,
                pal,
            ));
        }
    }

    list.into()
}

fn shelf_grid_tab<'a>(
    items: &[ShelfItem],
    ytm_connected: bool,
    empty_hint: &'a str,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    if items.is_empty() {
        let mut col = column![
            container(
                text(if ytm_connected {
                    empty_hint
                } else {
                    "Connect your YouTube Music account in Settings to view saved Albums and Artists."
                })
                .size(13.5)
                .color(pal.text_muted),
            )
            .padding([18, 4]),
        ];
        if !ytm_connected {
            col = col.push(
                button(
                    text("Open Settings")
                        .size(12.5)
                        .font(theme::font_medium())
                        .color(pal.text),
                )
                .padding([8, 15])
                .style(theme::pill_button(pal, false))
                .on_press(Message::Navigate(Page::Settings)),
            );
        }
        return col.spacing(10).into();
    }

    let mut col = column![].spacing(10);
    for chunk in items.chunks(4) {
        let mut r = Row::new().spacing(10);
        for item in chunk {
            r = r.push(shelf_card(item, thumbs, pal));
        }
        col = col.push(r);
    }
    col.into()
}

fn history_tab<'a>(
    ytm_history: &[Track],
    recent_tracks: &[Track],
    liked_ids: &HashSet<String>,
    active_video_id: Option<&str>,
    thumbs: &ThumbCache,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let mut merged: Vec<Track> = Vec::with_capacity(ytm_history.len() + recent_tracks.len());
    let mut seen = HashSet::new();
    for t in recent_tracks.iter().chain(ytm_history.iter()) {
        if seen.insert(t.video_id.clone()) {
            merged.push(t.clone());
        }
    }

    if merged.is_empty() {
        return container(
            text("No playback history yet.")
                .size(13.5)
                .color(pal.text_muted),
        )
        .padding([18, 4])
        .into();
    }

    let mut col = column![].spacing(4);
    for (idx, t) in merged.iter().enumerate() {
        let is_playing = active_video_id == Some(t.video_id.as_str());
        col = col.push(track_row(
            t,
            None,
            is_playing,
            true,
            Some(liked_ids.contains(&t.video_id)),
            Message::PlayTrackList {
                tracks: merged.clone(),
                start_index: idx,
            },
            thumbs,
            pal,
        ));
    }
    col.into()
}
