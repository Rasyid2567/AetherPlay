use aether_core::{AudioQuality, Settings, SpotifyAuth, YtmAccountAuth};
use aether_ytm::SPOTIFY_REDIRECT_URI;
use iced::widget::{button, column, container, row, scrollable, space, text, text_input, toggler, Row};
use iced::{Alignment, Color, Element, Length};

use crate::message::{Message, Page};
use crate::theme::{self, AetherPalette};
use crate::ui::{icon, Icon};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    settings: &Settings,
    cache_bytes: u64,
    ytdlp_available: bool,
    ytm_auth: Option<&YtmAccountAuth>,
    ytm_cookie_input: &str,
    ytm_connecting: bool,
    ytm_auth_error: Option<&str>,
    spotify_auth: Option<&SpotifyAuth>,
    spotify_client_id_input: &str,
    spotify_connecting: bool,
    spotify_auth_error: Option<&str>,
    library_syncing: bool,
    pal: AetherPalette,
) -> Element<'a, Message> {
    let mut quality_pills = Row::new().spacing(8);
    for q in AudioQuality::ALL {
        quality_pills = quality_pills.push(
            button(text(q.label()).size(12).font(theme::font_medium()))
                .padding([7, 13])
                .style(theme::pill_button(pal, settings.audio_quality == q))
                .on_press(Message::SetAudioQuality(q)),
        );
    }

    let mut cache_pills = Row::new().spacing(8);
    for mb in [256u64, 512, 1024, 2048] {
        let label = if mb >= 1024 {
            format!("{} GB", mb / 1024)
        } else {
            format!("{mb} MB")
        };
        cache_pills = cache_pills.push(
            button(text(label).size(12).font(theme::font_medium()))
                .padding([6, 13])
                .style(theme::pill_button(pal, settings.audio_cache_max_mb == mb))
                .on_press(Message::SetCacheLimitMb(mb)),
        );
    }

    let cache_mb = cache_bytes as f64 / (1024.0 * 1024.0);

    let ytm_section: Element<'a, Message> = if let Some(acct) = ytm_auth {
        let name = acct
            .account_name
            .as_deref()
            .unwrap_or("YouTube Music Account");
        let (name_txt, name_shaping) = theme::safe_text(name);
        let sub = acct
            .account_handle
            .as_deref()
            .unwrap_or("Signed in · Library, Likes & Premium 256kbps AAC enabled");
        let (sub_txt, sub_shaping) = theme::safe_text(sub);

        column![
            row![
                icon(Icon::User, 18.0, pal.accent),
                column![
                    row![
                        text(name_txt)
                            .size(14)
                            .font(theme::font_semibold())
                            .shaping(name_shaping)
                            .color(pal.text),
                        container(
                            row![
                                icon(Icon::Check, 11.0, pal.accent),
                                text("Connected")
                                    .size(11)
                                    .font(theme::font_medium())
                                    .color(pal.accent),
                            ]
                            .spacing(4)
                            .align_y(Alignment::Center),
                        )
                        .padding([3, 9])
                        .style(theme::toast_pill(pal)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text(sub_txt)
                        .size(12)
                        .shaping(sub_shaping)
                        .color(pal.text_muted),
                ]
                .spacing(3)
                .width(Length::Fill),
                button(
                    text(if library_syncing { "Syncing..." } else { "Sync Library" })
                        .size(12)
                        .font(theme::font_medium())
                        .color(pal.text),
                )
                .padding([7, 13])
                .style(theme::pill_button(pal, false))
                .on_press_maybe((!library_syncing).then_some(Message::SyncYtmLibrary)),
                button(
                    text("Sign Out")
                        .size(12)
                        .font(theme::font_medium())
                        .color(pal.text_secondary),
                )
                .padding([7, 13])
                .style(theme::pill_button(pal, false))
                .on_press(Message::DisconnectYtmAccount),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(8)
        .into()
    } else {
        let mut col = column![
            column![
                text("YouTube Music Account")
                    .size(14)
                    .font(theme::font_semibold())
                    .color(pal.text),
                text("Paste your Cookie header, HTTP headers, or Copy-as-cURL from music.youtube.com DevTools Network to sync Personalized Home, Library, Likes & Premium audio.")
                    .size(12)
                    .color(pal.text_muted),
            ]
            .spacing(3),
            row![
                text_input("Paste Cookie header or curl 'https://music.youtube.com/...' ", ytm_cookie_input)
                    .on_input(Message::YtmCookieInputChanged)
                    .on_submit(Message::ConnectYtmAccount)
                    .padding([9, 13])
                    .size(12.5)
                    .style(theme::liner_input(pal))
                    .width(Length::Fill),
                button(
                    text(if ytm_connecting { "Verifying..." } else { "Connect" })
                        .size(12)
                        .font(theme::font_semibold()),
                )
                .padding([9, 16])
                .style(theme::white_pill_button())
                .on_press_maybe((!ytm_connecting && !ytm_cookie_input.trim().is_empty()).then_some(Message::ConnectYtmAccount)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(10);

        if let Some(err) = ytm_auth_error {
            let (err_txt, err_shaping) = theme::safe_text(err);
            col = col.push(
                text(err_txt)
                    .size(12)
                    .shaping(err_shaping)
                    .color(Color::from_rgb8(0xF8, 0x71, 0x71)),
            );
        }
        col.into()
    };

    let spotify_section: Element<'a, Message> = if let Some(sp) = spotify_auth {
        let name = sp.display_name.as_deref().unwrap_or("Spotify Account");
        let (name_txt, name_shaping) = theme::safe_text(name);
        column![
            row![
                icon(Icon::Import, 17.0, pal.accent),
                column![
                    row![
                        text(name_txt)
                            .size(14)
                            .font(theme::font_semibold())
                            .shaping(name_shaping)
                            .color(pal.text),
                        container(
                            row![
                                icon(Icon::Check, 11.0, pal.accent),
                                text("OAuth PKCE Connected")
                                    .size(11)
                                    .font(theme::font_medium())
                                    .color(pal.accent),
                            ]
                            .spacing(4)
                            .align_y(Alignment::Center),
                        )
                        .padding([3, 9])
                        .style(theme::toast_pill(pal)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text("Private playlists & Spotify Liked Songs can now be imported in Library.")
                        .size(12)
                        .color(pal.text_muted),
                ]
                .spacing(3)
                .width(Length::Fill),
                button(
                    text("Import in Library")
                        .size(12)
                        .font(theme::font_medium())
                        .color(pal.text),
                )
                .padding([7, 13])
                .style(theme::pill_button(pal, false))
                .on_press(Message::Navigate(Page::Library)),
                button(
                    text("Disconnect")
                        .size(12)
                        .font(theme::font_medium())
                        .color(pal.text_secondary),
                )
                .padding([7, 13])
                .style(theme::pill_button(pal, false))
                .on_press(Message::DisconnectSpotifyAccount),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(8)
        .into()
    } else {
        let mut col = column![
            column![
                text("Spotify OAuth 2.0 PKCE (Optional for Private Playlists & Likes)")
                    .size(14)
                    .font(theme::font_semibold())
                    .color(pal.text),
                text(format!(
                    "Public Spotify playlist URLs work immediately in Library without login. For private playlists & Spotify Likes, create an app at developer.spotify.com with Redirect URI {SPOTIFY_REDIRECT_URI}."
                ))
                .size(12)
                .color(pal.text_muted),
            ]
            .spacing(3),
            row![
                text_input("Spotify App Client ID", spotify_client_id_input)
                    .on_input(Message::SpotifyClientIdChanged)
                    .on_submit(Message::ConnectSpotifyAccount)
                    .padding([9, 13])
                    .size(12.5)
                    .style(theme::liner_input(pal))
                    .width(Length::Fill),
                button(
                    text(if spotify_connecting {
                        "Waiting browser..."
                    } else {
                        "Connect with Spotify"
                    })
                    .size(12)
                    .font(theme::font_semibold()),
                )
                .padding([9, 16])
                .style(theme::pill_button(pal, false))
                .on_press_maybe(
                    (!spotify_connecting && !spotify_client_id_input.trim().is_empty())
                        .then_some(Message::ConnectSpotifyAccount)
                ),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(10);

        if let Some(err) = spotify_auth_error {
            let (err_txt, err_shaping) = theme::safe_text(err);
            col = col.push(
                text(err_txt)
                    .size(12)
                    .shaping(err_shaping)
                    .color(Color::from_rgb8(0xF8, 0x71, 0x71)),
            );
        }
        col.into()
    };

    let accounts_card = setting_card(
        "Accounts & Sync",
        column![ytm_section, divider(pal), spotify_section].spacing(14),
        pal,
    );

    let playback_card = setting_card(
        "Audio & Playback",
        column![
            column![
                text("Audio Stream Quality")
                    .size(14)
                    .font(theme::font_semibold())
                    .color(pal.text),
                text("Strict audio-only Opus/AAC streams (supports 256kbps AAC when Premium).")
                    .size(12)
                    .color(pal.text_muted),
                space().height(6),
                quality_pills,
            ]
            .spacing(3),
            divider(pal),
            toggle_row(
                "SponsorBlock Music",
                "Automatically skip intros, outros, and non-music segments on music videos.",
                settings.sponsorblock_enabled,
                Message::ToggleSponsorBlock,
                pal,
            ),
            divider(pal),
            toggle_row(
                "Autoplay Radio",
                "Automatically queue related YouTube Music tracks when the queue ends.",
                settings.autoplay_radio,
                Message::ToggleAutoplayRadio,
                pal,
            ),
        ]
        .spacing(14),
        pal,
    );

    let appearance_card = setting_card(
        "Appearance & Apple Music Lyrics",
        column![
            toggle_row(
                "Dynamic Cover Accent",
                "Tint glass atmosphere and highlights from active track artwork (off = pure monochrome).",
                settings.dynamic_accent,
                Message::ToggleDynamicAccent,
                pal,
            ),
            divider(pal),
            toggle_row(
                "Low-Power Static Atmosphere",
                "Use a static cover gradient instead of the animated GPU ambient mesh shader.",
                settings.lyrics_low_power,
                Message::ToggleLyricsLowPower,
                pal,
            ),
            divider(pal),
            toggle_row(
                "CJK / Japanese / Korean Romanization",
                "Show romaji, Korean Revised Romanization, or pinyin under non-Latin lyrics.",
                settings.lyrics_romanization,
                Message::ToggleLyricsRomanization,
                pal,
            ),
        ]
        .spacing(14),
        pal,
    );

    let storage_card = setting_card(
        "Cache & Engine Diagnostics",
        column![
            row![
                column![
                    text("Smart LRU Audio Cache")
                        .size(14)
                        .font(theme::font_semibold())
                        .color(pal.text),
                    text(format!("Currently using {cache_mb:.1} MB on disk"))
                        .size(12)
                        .color(pal.text_muted),
                ]
                .spacing(3),
                space().width(Length::Fill),
                button(
                    text("Clear Cache")
                        .size(12)
                        .font(theme::font_medium())
                        .color(pal.text),
                )
                .padding([7, 14])
                .style(theme::pill_button(pal, false))
                .on_press(Message::ClearAudioCache),
            ]
            .align_y(Alignment::Center),
            cache_pills,
            divider(pal),
            row![
                column![
                    text("Optional yt-dlp Fallback")
                        .size(14)
                        .font(theme::font_semibold())
                        .color(pal.text),
                    text("Used only if all direct InnerTube mobile/VR profiles fail.")
                        .size(12)
                        .color(pal.text_muted),
                ]
                .spacing(3),
                space().width(Length::Fill),
                container(
                    text(if ytdlp_available { "Installed" } else { "Not installed" })
                        .size(12)
                        .font(theme::font_medium())
                        .color(if ytdlp_available { pal.accent } else { pal.text_muted }),
                )
                .padding([5, 11])
                .style(theme::toast_pill(pal)),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(14),
        pal,
    );

    scrollable(
        container(
            column![
                text("Settings")
                    .size(26)
                    .font(theme::font_bold())
                    .color(pal.text),
                text("Tuned for low RAM and Liner-style distraction-free listening.")
                    .size(13)
                    .color(pal.text_secondary),
                space().height(8),
                accounts_card,
                playback_card,
                appearance_card,
                storage_card,
            ]
            .spacing(14)
            .max_width(820),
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

fn setting_card<'a>(
    title: &'a str,
    inner: iced::widget::Column<'a, Message>,
    pal: AetherPalette,
) -> Element<'a, Message> {
    container(
        column![
            text(title)
                .size(15)
                .font(theme::font_semibold())
                .color(pal.accent),
            inner,
        ]
        .spacing(14),
    )
    .padding(20)
    .width(Length::Fill)
    .style(theme::floating_glass_panel(pal))
    .into()
}

fn toggle_row<'a>(
    title: &'a str,
    subtitle: &'a str,
    checked: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
    pal: AetherPalette,
) -> Element<'a, Message> {
    row![
        column![
            text(title)
                .size(14)
                .font(theme::font_semibold())
                .color(pal.text),
            text(subtitle).size(12).color(pal.text_muted),
        ]
        .spacing(3)
        .width(Length::Fill),
        toggler(checked)
            .on_toggle(on_toggle)
            .style(theme::liner_toggler(pal)),
    ]
    .spacing(16)
    .align_y(Alignment::Center)
    .into()
}

fn divider<'a>(pal: AetherPalette) -> Element<'a, Message> {
    container(space().height(1))
        .width(Length::Fill)
        .style(theme::hairline_rule(pal))
        .into()
}
