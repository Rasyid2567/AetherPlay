use aether_core::{AudioQuality, OAuthClientConfig, Settings, SpotifyAuth, YtmAccountAuth};
use aether_ytm::{GoogleDeviceCode, GoogleOAuthFlow, SPOTIFY_REDIRECT_URI};
use iced::widget::{button, column, container, row, scrollable, space, text, text_input, toggler, Row};
use iced::{Alignment, Color, Element, Length};

use crate::message::{Message, Page, YtmAuthTab};
use crate::theme::{self, AetherPalette};
use crate::ui::{icon, Icon};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    settings: &Settings,
    cache_bytes: u64,
    ytdlp_available: bool,
    oauth_client: &OAuthClientConfig,
    editing_google_oauth: bool,
    editing_spotify_client: bool,
    ytm_auth: Option<&YtmAccountAuth>,
    ytm_auth_tab: YtmAuthTab,
    ytm_oauth_flow: GoogleOAuthFlow,
    ytm_oauth_client_id: &str,
    ytm_oauth_client_secret: &str,
    ytm_device_pending: Option<&GoogleDeviceCode>,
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
            .unwrap_or("Signed in · Library, Likes & Personalized Home synced");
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
                                text(acct.auth_method_label())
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
        let mode_tabs = row![
            button(text("OAuth 2.0").size(11.5).font(theme::font_medium()))
                .padding([5, 12])
                .style(theme::pill_button(pal, ytm_auth_tab == YtmAuthTab::OAuth2))
                .on_press(Message::YtmAuthTabSelected(YtmAuthTab::OAuth2)),
            button(text("Browser Cookie").size(11.5).font(theme::font_medium()))
                .padding([5, 12])
                .style(theme::pill_button(pal, ytm_auth_tab == YtmAuthTab::BrowserCookie))
                .on_press(Message::YtmAuthTabSelected(YtmAuthTab::BrowserCookie)),
        ]
        .spacing(6);

        let mut col = column![
            row![
                text("YouTube Music Account")
                    .size(14)
                    .font(theme::font_semibold())
                    .color(pal.text),
                space().width(Length::Fill),
                mode_tabs,
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(10);

        match ytm_auth_tab {
            YtmAuthTab::OAuth2 => {
                if let Some(dev) = ytm_device_pending {
                    let (url_txt, url_shaping) = theme::safe_text(&dev.verification_url);
                    let (code_txt, code_shaping) = theme::safe_text(&dev.user_code);
                    col = col.push(
                        container(
                            column![
                                text("Enter this code in your browser to authorize AetherPlay:")
                                    .size(12.5)
                                    .color(pal.text_secondary),
                                row![
                                    container(
                                        text(code_txt)
                                            .size(22)
                                            .font(theme::font_bold())
                                            .shaping(code_shaping)
                                            .color(pal.accent),
                                    )
                                    .padding([8, 16])
                                    .style(theme::card_container(pal)),
                                    button(text("Copy Code").size(12).font(theme::font_medium()))
                                        .padding([8, 13])
                                        .style(theme::pill_button(pal, false))
                                        .on_press(Message::CopyText(dev.user_code.clone())),
                                    button(
                                        text(format!("Open {}", url_txt))
                                            .size(12)
                                            .font(theme::font_semibold())
                                            .shaping(url_shaping),
                                    )
                                    .padding([8, 14])
                                    .style(theme::white_pill_button())
                                    .on_press(Message::OpenExternalUrl(
                                        dev.verification_url.clone()
                                    )),
                                    button(
                                        text("Cancel")
                                            .size(12)
                                            .font(theme::font_medium())
                                            .color(pal.text_secondary),
                                    )
                                    .padding([8, 12])
                                    .style(theme::pill_button(pal, false))
                                    .on_press(Message::CancelYtmOAuth),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                                text("Waiting for Google OAuth confirmation...")
                                    .size(11.5)
                                    .color(pal.text_muted),
                            ]
                            .spacing(10),
                        )
                        .padding(14)
                        .width(Length::Fill)
                        .style(theme::card_container(pal)),
                    );
                } else if oauth_client.has_google() && !editing_google_oauth {
                    let subtitle = match ytm_oauth_flow {
                        GoogleOAuthFlow::DesktopLoopback => {
                            "Opens your browser directly to sign in with Google."
                        }
                        GoogleOAuthFlow::DeviceTv => {
                            "Generates a Google device code and opens your browser to authorize."
                        }
                    };
                    let mut action_row = row![
                        button(
                            text(if ytm_connecting {
                                "Waiting for browser..."
                            } else {
                                "Sign in with Google"
                            })
                            .size(12.5)
                            .font(theme::font_semibold()),
                        )
                        .padding([9, 18])
                        .style(theme::white_pill_button())
                        .on_press_maybe((!ytm_connecting).then_some(Message::StartYtmOAuth)),
                        button(
                            text("Edit OAuth App")
                                .size(12)
                                .font(theme::font_medium())
                                .color(pal.text_secondary),
                        )
                        .padding([9, 14])
                        .style(theme::pill_button(pal, false))
                        .on_press(Message::ToggleEditGoogleOAuthApp),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center);

                    if ytm_connecting {
                        action_row = action_row.push(
                            button(
                                text("Cancel")
                                    .size(12)
                                    .font(theme::font_medium())
                                    .color(pal.text_secondary),
                            )
                            .padding([9, 14])
                            .style(theme::pill_button(pal, false))
                            .on_press(Message::CancelYtmOAuth),
                        );
                    }

                    col = col
                        .push(text(subtitle).size(12).color(pal.text_muted))
                        .push(action_row);
                } else {
                    let setup_tools = row![
                        button(
                            text("Open Google Cloud Console")
                                .size(11.5)
                                .font(theme::font_medium())
                                .color(pal.text),
                        )
                        .padding([6, 12])
                        .style(theme::pill_button(pal, false))
                        .on_press(Message::OpenExternalUrl(
                            "https://console.cloud.google.com/apis/credentials".to_string()
                        )),
                        button(
                            text("Auto-detect client_secret.json (Downloads)")
                                .size(11.5)
                                .font(theme::font_medium())
                                .color(pal.text),
                        )
                        .padding([6, 12])
                        .style(theme::pill_button(pal, false))
                        .on_press(Message::AutoDetectGoogleClientJson),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center);

                    let flow_pills = row![
                        button(
                            text(GoogleOAuthFlow::DesktopLoopback.label())
                                .size(11.5)
                                .font(theme::font_medium()),
                        )
                        .padding([5, 12])
                        .style(theme::pill_button(
                            pal,
                            ytm_oauth_flow == GoogleOAuthFlow::DesktopLoopback
                        ))
                        .on_press(Message::YtmOAuthFlowSelected(
                            GoogleOAuthFlow::DesktopLoopback
                        )),
                        button(
                            text(GoogleOAuthFlow::DeviceTv.label())
                                .size(11.5)
                                .font(theme::font_medium()),
                        )
                        .padding([5, 12])
                        .style(theme::pill_button(
                            pal,
                            ytm_oauth_flow == GoogleOAuthFlow::DeviceTv
                        ))
                        .on_press(Message::YtmOAuthFlowSelected(GoogleOAuthFlow::DeviceTv)),
                    ]
                    .spacing(8);

                    let hint = match ytm_oauth_flow {
                        GoogleOAuthFlow::DesktopLoopback => "1-time setup: enable YouTube Data API v3, create an OAuth Client ID ('Desktop app' — auto loopback port), then click Auto-detect or paste client_secret.json below.",
                        GoogleOAuthFlow::DeviceTv => "1-time setup: enable YouTube Data API v3, create an OAuth Client ID ('TVs and Limited Input devices'), then click Auto-detect or paste client_secret.json below.",
                    };

                    let mut action_row = row![
                        button(
                            text(if ytm_connecting {
                                "Waiting for browser..."
                            } else {
                                "Save & Sign in with Google"
                            })
                            .size(12.5)
                            .font(theme::font_semibold()),
                        )
                        .padding([9, 16])
                        .style(theme::white_pill_button())
                        .on_press_maybe(
                            (!ytm_connecting && !ytm_oauth_client_id.trim().is_empty())
                                .then_some(Message::StartYtmOAuth)
                        ),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center);

                    if oauth_client.has_google() {
                        action_row = action_row.push(
                            button(
                                text("Cancel Edit")
                                    .size(12)
                                    .font(theme::font_medium())
                                    .color(pal.text_secondary),
                            )
                            .padding([9, 14])
                            .style(theme::pill_button(pal, false))
                            .on_press(Message::ToggleEditGoogleOAuthApp),
                        );
                    }
                    if ytm_connecting {
                        action_row = action_row.push(
                            button(
                                text("Cancel Login")
                                    .size(12)
                                    .font(theme::font_medium())
                                    .color(pal.text_secondary),
                            )
                            .padding([9, 14])
                            .style(theme::pill_button(pal, false))
                            .on_press(Message::CancelYtmOAuth),
                        );
                    }

                    col = col
                        .push(text(hint).size(12).color(pal.text_muted))
                        .push(setup_tools)
                        .push(flow_pills)
                        .push(
                            row![
                                text_input(
                                    "Google OAuth Client ID (or paste client_secret.json)",
                                    ytm_oauth_client_id
                                )
                                .on_input(Message::YtmOAuthClientIdChanged)
                                .padding([9, 13])
                                .size(12.5)
                                .style(theme::liner_input(pal))
                                .width(Length::FillPortion(3)),
                                text_input("Client Secret", ytm_oauth_client_secret)
                                    .on_input(Message::YtmOAuthClientSecretChanged)
                                    .on_submit(Message::StartYtmOAuth)
                                    .secure(true)
                                    .padding([9, 13])
                                    .size(12.5)
                                    .style(theme::liner_input(pal))
                                    .width(Length::FillPortion(2)),
                            ]
                            .spacing(10),
                        )
                        .push(action_row);
                }
            }
            YtmAuthTab::BrowserCookie => {
                col = col
                    .push(
                        text("Fallback: paste your Cookie header, HTTP headers, or Copy-as-cURL from music.youtube.com DevTools Network.")
                            .size(12)
                            .color(pal.text_muted),
                    )
                    .push(
                        row![
                            text_input(
                                "Paste Cookie header or curl 'https://music.youtube.com/...' ",
                                ytm_cookie_input
                            )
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
                            .on_press_maybe(
                                (!ytm_connecting && !ytm_cookie_input.trim().is_empty())
                                    .then_some(Message::ConnectYtmAccount)
                            ),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    );
            }
        }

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
    } else if oauth_client.has_spotify() && !editing_spotify_client {
        let mut col = column![
            text("Spotify OAuth 2.0 PKCE")
                .size(14)
                .font(theme::font_semibold())
                .color(pal.text),
            text("Opens your browser directly to sign in with Spotify OAuth PKCE.")
                .size(12)
                .color(pal.text_muted),
            row![
                button(
                    text(if spotify_connecting {
                        "Waiting browser..."
                    } else {
                        "Sign in with Spotify"
                    })
                    .size(12)
                    .font(theme::font_semibold()),
                )
                .padding([9, 16])
                .style(theme::white_pill_button())
                .on_press_maybe((!spotify_connecting).then_some(Message::ConnectSpotifyAccount)),
                button(
                    text("Edit Client ID")
                        .size(12)
                        .font(theme::font_medium())
                        .color(pal.text_secondary),
                )
                .padding([9, 14])
                .style(theme::pill_button(pal, false))
                .on_press(Message::ToggleEditSpotifyClientId),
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
    } else {
        let mut action_row = row![
            button(
                text(if spotify_connecting {
                    "Waiting browser..."
                } else {
                    "Save & Sign in with Spotify"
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
        .align_y(Alignment::Center);

        if oauth_client.has_spotify() {
            action_row = action_row.push(
                button(
                    text("Cancel")
                        .size(12)
                        .font(theme::font_medium())
                        .color(pal.text_secondary),
                )
                .padding([9, 14])
                .style(theme::pill_button(pal, false))
                .on_press(Message::ToggleEditSpotifyClientId),
            );
        }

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
                action_row,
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
            divider(pal),
            toggle_row(
                "Sync History to YouTube Music (Recap)",
                "Report playback and listening time to your Google / YouTube Music history so Recap stays accurate.",
                settings.ytm_history_sync,
                Message::ToggleYtmHistorySync,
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
            divider(pal),
            toggle_row(
                "Auto-Sync Lyrics to Audio",
                "Automatically align external lyrics via YouTube Music timed reference (use AI Sync button in Lyrics for local Whisper audio alignment).",
                settings.lyrics_auto_sync,
                Message::ToggleLyricsAutoSync,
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
