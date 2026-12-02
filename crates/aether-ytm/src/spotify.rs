use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aether_core::{
    SearchFilter, SpotifyAuth, SpotifyPlaylistSummary, SpotifyTrackSeed, Track,
};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Semaphore};

use crate::auth::{generate_pkce_pair, percent_encode, random_url_token};
use crate::client::YtmClient;

pub const SPOTIFY_REDIRECT_URI: &str = "http://127.0.0.1:8898/callback";
pub const SPOTIFY_LIKED_ID: &str = "__spotify_liked__";

const SPOTIFY_SCOPES: &str = "playlist-read-private playlist-read-collaborative user-library-read";
const DESKTOP_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpotifyTarget {
    Playlist(String),
    Album(String),
    Track(String),
}

#[derive(Debug, Clone)]
pub struct SpotifyPlaylistPayload {
    pub source_id: String,
    pub name: String,
    pub description: Option<String>,
    pub thumbnail_url: Option<String>,
    pub tracks: Vec<SpotifyTrackSeed>,
}

#[derive(Debug, Clone)]
pub enum ImportEvent {
    Started {
        playlist_name: String,
        total: usize,
    },
    Progress {
        playlist_name: String,
        done: usize,
        total: usize,
        matched: usize,
    },
    Finished {
        playlist_name: String,
        description: Option<String>,
        source_id: String,
        thumbnail_url: Option<String>,
        matched_tracks: Vec<Track>,
        total: usize,
    },
    Failed(String),
}

/// Parses Spotify URLs (`https://open.spotify.com/...`) or URIs (`spotify:playlist:...`).
pub fn parse_spotify_url(input: &str) -> Option<SpotifyTarget> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(rest) = trimmed.strip_prefix("spotify:") {
        let parts: Vec<&str> = rest.split(':').collect();
        if parts.len() >= 2 {
            let id = parts[1].trim();
            if is_valid_spotify_id(id) {
                return match parts[0] {
                    "playlist" => Some(SpotifyTarget::Playlist(id.to_string())),
                    "album" => Some(SpotifyTarget::Album(id.to_string())),
                    "track" => Some(SpotifyTarget::Track(id.to_string())),
                    _ => None,
                };
            }
        }
        return None;
    }

    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?;
    let path_and_query = without_scheme.strip_prefix("open.spotify.com/")?;
    let path = path_and_query.split(['?', '#']).next().unwrap_or("");
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    // Support both `/playlist/{id}` and `/intl-xx/playlist/{id}`
    let (kind, id) = if segments.len() >= 2 && matches!(segments[0], "playlist" | "album" | "track") {
        (segments[0], segments[1])
    } else if segments.len() >= 3
        && segments[0].starts_with("intl-")
        && matches!(segments[1], "playlist" | "album" | "track")
    {
        (segments[1], segments[2])
    } else {
        return None;
    };

    if !is_valid_spotify_id(id) {
        return None;
    }

    match kind {
        "playlist" => Some(SpotifyTarget::Playlist(id.to_string())),
        "album" => Some(SpotifyTarget::Album(id.to_string())),
        "track" => Some(SpotifyTarget::Track(id.to_string())),
        _ => None,
    }
}

fn is_valid_spotify_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Fetches a public Spotify playlist, album, or track without requiring Spotify login
/// by parsing the embed `__NEXT_DATA__` JSON payload.
pub async fn fetch_spotify_public(
    http: &reqwest::Client,
    target: &SpotifyTarget,
) -> Result<SpotifyPlaylistPayload> {
    let (kind, id) = match target {
        SpotifyTarget::Playlist(id) => ("playlist", id.as_str()),
        SpotifyTarget::Album(id) => ("album", id.as_str()),
        SpotifyTarget::Track(id) => ("track", id.as_str()),
    };

    let url = format!("https://open.spotify.com/embed/{kind}/{id}");
    let resp = http
        .get(&url)
        .header("User-Agent", DESKTOP_UA)
        .header("Accept-Language", "en-US,en;q=0.9")
        .send()
        .await
        .with_context(|| format!("Failed to fetch public Spotify page {url}"))?;

    if !resp.status().is_success() {
        bail!(
            "Spotify embed page returned HTTP {} (private or unavailable playlist?)",
            resp.status()
        );
    }

    let html = resp.text().await?;
    parse_spotify_embed_html(&html, id)
}

/// Parses `<script id="__NEXT_DATA__">` JSON from a Spotify embed HTML document.
pub fn parse_spotify_embed_html(html: &str, source_id: &str) -> Result<SpotifyPlaylistPayload> {
    let marker = "id=\"__NEXT_DATA__\"";
    let idx = html
        .find(marker)
        .or_else(|| html.find("id='__NEXT_DATA__'"))
        .context("Missing __NEXT_DATA__ block on Spotify embed page")?;
    let after_marker = &html[idx..];
    let gt = after_marker
        .find('>')
        .context("Malformed __NEXT_DATA__ tag")?;
    let json_start = &after_marker[gt + 1..];
    let end_tag = json_start
        .find("</script>")
        .context("Missing closing </script> on __NEXT_DATA__")?;
    let raw_json = json_start[..end_tag].trim();

    parse_spotify_embed_next_data_json(raw_json, source_id)
}

pub fn parse_spotify_embed_next_data_json(
    raw_json: &str,
    source_id: &str,
) -> Result<SpotifyPlaylistPayload> {
    let val: Value =
        serde_json::from_str(raw_json).context("Invalid JSON in Spotify __NEXT_DATA__")?;
    let entity = val
        .pointer("/props/pageProps/state/data/entity")
        .context("Missing Spotify entity payload inside __NEXT_DATA__")?;

    let name = entity
        .get("name")
        .or_else(|| entity.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("Spotify Playlist")
        .to_string();

    let subtitle_owner = entity
        .get("subtitle")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("Imported from Spotify · {s}"));

    let thumbnail_url = extract_embed_cover(entity);

    let mut tracks = Vec::new();
    if let Some(list) = entity.get("trackList").and_then(Value::as_array) {
        for item in list {
            let Some(title) = item.get("title").and_then(Value::as_str) else {
                continue;
            };
            let artists_raw = item
                .get("subtitle")
                .and_then(Value::as_str)
                .unwrap_or("");
            let artists = split_spotify_artist_list(artists_raw);
            let duration_ms = item.get("duration").and_then(Value::as_u64);
            tracks.push(SpotifyTrackSeed {
                title: title.to_string(),
                artists,
                duration_ms,
                thumbnail_url: thumbnail_url.clone(),
            });
        }
    } else if entity.get("type").and_then(Value::as_str) == Some("track") {
        let title = entity
            .get("name")
            .or_else(|| entity.get("title"))
            .and_then(Value::as_str)
            .unwrap_or(&name)
            .to_string();
        let artists_arr = entity
            .get("artists")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a.get("name").and_then(Value::as_str).map(ToString::to_string))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|| {
                split_spotify_artist_list(
                    entity.get("subtitle").and_then(Value::as_str).unwrap_or(""),
                )
            });
        let duration_ms = entity.get("duration").and_then(Value::as_u64);
        tracks.push(SpotifyTrackSeed {
            title,
            artists: artists_arr,
            duration_ms,
            thumbnail_url: thumbnail_url.clone(),
        });
    }

    if tracks.is_empty() {
        bail!("No tracks found in Spotify embed response (playlist may be empty or private).");
    }

    Ok(SpotifyPlaylistPayload {
        source_id: source_id.to_string(),
        name,
        description: subtitle_owner,
        thumbnail_url,
        tracks,
    })
}

fn extract_embed_cover(entity: &Value) -> Option<String> {
    entity
        .pointer("/coverArt/sources/0/url")
        .or_else(|| entity.pointer("/visualIdentity/image/0/url"))
        .and_then(Value::as_str)
        .map(ToString::to_string)
}

fn split_spotify_artist_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.replace('\u{00a0}', " ").trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Runs Spotify OAuth 2.0 PKCE loopback flow (binds `127.0.0.1:8898`, opens browser via `xdg-open`).
pub async fn start_spotify_pkce_login(
    http: &reqwest::Client,
    client_id: &str,
) -> Result<SpotifyAuth> {
    let cid = client_id.trim();
    if cid.is_empty() {
        bail!("Enter your Spotify Client ID first (from developer.spotify.com/dashboard).");
    }

    let listener = TcpListener::bind("127.0.0.1:8898")
        .await
        .context("Failed to bind OAuth callback port 127.0.0.1:8898 (is another login open?)")?;

    let (verifier, challenge) = generate_pkce_pair();
    let state = random_url_token(24);

    let auth_url = format!(
        "https://accounts.spotify.com/authorize?client_id={}&response_type=code&redirect_uri={}&code_challenge_method=S256&code_challenge={}&state={}&scope={}",
        percent_encode(cid),
        percent_encode(SPOTIFY_REDIRECT_URI),
        percent_encode(&challenge),
        percent_encode(&state),
        percent_encode(SPOTIFY_SCOPES),
    );

    let _ = tokio::process::Command::new("xdg-open")
        .arg(&auth_url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();

    let (code, got_state) = tokio::time::timeout(
        Duration::from_secs(180),
        accept_oauth_callback(listener),
    )
    .await
    .map_err(|_| anyhow::anyhow!("Timed out waiting for Spotify browser sign-in (180s)."))??;

    if got_state.as_deref() != Some(state.as_str()) {
        bail!("Spotify OAuth state mismatch — login aborted for security.");
    }

    let form_payload = encode_form_params(&[
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", SPOTIFY_REDIRECT_URI),
        ("client_id", cid),
        ("code_verifier", verifier.as_str()),
    ]);

    let token_resp = http
        .post("https://accounts.spotify.com/api/token")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form_payload)
        .send()
        .await
        .context("Spotify token exchange failed")?;

    let status = token_resp.status();
    let val: Value = token_resp.json().await?;
    if !status.is_success() {
        let msg = val
            .get("error_description")
            .or_else(|| val.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("Token exchange failed");
        bail!("Spotify OAuth failed ({status}): {msg}");
    }

    let access_token = val
        .get("access_token")
        .and_then(Value::as_str)
        .context("Missing access_token in Spotify response")?
        .to_string();
    let refresh_token = val
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let expires_in = val.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
    let expires_at = unix_now() + expires_in;

    let display_name = fetch_spotify_profile_name(http, &access_token).await.ok();

    Ok(SpotifyAuth {
        client_id: cid.to_string(),
        access_token,
        refresh_token,
        expires_at,
        display_name,
    })
}

async fn accept_oauth_callback(listener: TcpListener) -> Result<(String, Option<String>)> {
    let (mut socket, _) = listener.accept().await?;
    let mut buf = [0u8; 4096];
    let n = socket.read(&mut buf).await?;
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let first_line = req_str.lines().next().unwrap_or("");
    let path_query = first_line.split_whitespace().nth(1).unwrap_or("/");
    let query = path_query.split_once('?').map(|x| x.1).unwrap_or("");

    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    let mut err: Option<String> = None;

    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            let val = percent_decode(v);
            match k {
                "code" => code = Some(val),
                "state" => state = Some(val),
                "error" => err = Some(val),
                _ => {}
            }
        }
    }

    let (title, msg) = if err.is_some() || code.is_none() {
        (
            "Spotify Sign-In Failed",
            "You can close this tab and return to AetherPlay.",
        )
    } else {
        (
            "Connected to AetherPlay",
            "Authorization successful! You can close this browser tab now.",
        )
    };

    let body = format!(
        "<!doctype html><html><body style=\"background:#08080b;color:#f6f6f9;font-family:sans-serif;display:grid;place-items:center;height:90vh;margin:0;\"><div style=\"text-align:center;padding:28px 36px;border-radius:16px;border:1px solid rgba(255,255,255,0.12);background:rgba(255,255,255,0.04);\"><h2 style=\"margin:0 0 8px;\">{title}</h2><p style=\"opacity:0.72;margin:0;\">{msg}</p></div></body></html>"
    );
    let http_resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = socket.write_all(http_resp.as_bytes()).await;
    let _ = socket.shutdown().await;

    if let Some(e) = err {
        bail!("Spotify authorization declined: {e}");
    }
    let c = code.context("No authorization code in Spotify callback")?;
    Ok((c, state))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

async fn fetch_spotify_profile_name(http: &reqwest::Client, access_token: &str) -> Result<String> {
    let resp = http
        .get("https://api.spotify.com/v1/me")
        .bearer_auth(access_token)
        .send()
        .await?;
    let val: Value = resp.json().await?;
    let name = val
        .get("display_name")
        .or_else(|| val.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("Spotify User")
        .to_string();
    Ok(name)
}

/// Refreshes the Spotify access token via PKCE `refresh_token` if expiring within 60 seconds.
pub async fn ensure_fresh_spotify_token(
    http: &reqwest::Client,
    auth: &SpotifyAuth,
) -> Result<SpotifyAuth> {
    if unix_now() + 60 < auth.expires_at {
        return Ok(auth.clone());
    }
    let refresh = auth
        .refresh_token
        .as_deref()
        .context("Spotify session expired and no refresh_token is available")?;

    let form_payload = encode_form_params(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", auth.client_id.as_str()),
    ]);

    let resp = http
        .post("https://accounts.spotify.com/api/token")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form_payload)
        .send()
        .await
        .context("Failed to refresh Spotify access token")?;

    let status = resp.status();
    let val: Value = resp.json().await?;
    if !status.is_success() {
        bail!("Spotify token refresh failed ({status})");
    }

    let access_token = val
        .get("access_token")
        .and_then(Value::as_str)
        .context("Missing access_token in refresh response")?
        .to_string();
    let new_refresh = val
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .or_else(|| auth.refresh_token.clone());
    let expires_in = val.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);

    Ok(SpotifyAuth {
        client_id: auth.client_id.clone(),
        access_token,
        refresh_token: new_refresh,
        expires_at: unix_now() + expires_in,
        display_name: auth.display_name.clone(),
    })
}

/// Lists the signed-in user's Spotify playlists plus a virtual `"Liked Songs (Spotify)"` entry.
pub async fn fetch_spotify_user_playlists(
    http: &reqwest::Client,
    access_token: &str,
) -> Result<Vec<SpotifyPlaylistSummary>> {
    let mut out = vec![SpotifyPlaylistSummary {
        id: SPOTIFY_LIKED_ID.to_string(),
        name: "Liked Songs (Spotify)".to_string(),
        owner: "Your Library".to_string(),
        track_count: 0,
        thumbnail_url: None,
    }];

    let resp = http
        .get("https://api.spotify.com/v1/me/playlists?limit=50")
        .bearer_auth(access_token)
        .send()
        .await?;
    if !resp.status().is_success() {
        bail!("Spotify playlists endpoint returned HTTP {}", resp.status());
    }
    let val: Value = resp.json().await?;
    if let Some(items) = val.get("items").and_then(Value::as_array) {
        for item in items {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Playlist")
                .to_string();
            let owner = item
                .pointer("/owner/display_name")
                .and_then(Value::as_str)
                .unwrap_or("Spotify")
                .to_string();
            let track_count = item
                .pointer("/tracks/total")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let thumbnail_url = item
                .pointer("/images/0/url")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            out.push(SpotifyPlaylistSummary {
                id: id.to_string(),
                name,
                owner,
                track_count,
                thumbnail_url,
            });
        }
    }
    Ok(out)
}

/// Fetches a playlist, album, or track using Spotify Web API OAuth access token.
pub async fn fetch_spotify_oauth_payload(
    http: &reqwest::Client,
    access_token: &str,
    target: &SpotifyTarget,
) -> Result<SpotifyPlaylistPayload> {
    match target {
        SpotifyTarget::Playlist(id) => fetch_spotify_oauth_playlist(http, access_token, id).await,
        SpotifyTarget::Album(id) => fetch_spotify_oauth_album(http, access_token, id).await,
        SpotifyTarget::Track(id) => fetch_spotify_oauth_track(http, access_token, id).await,
    }
}

async fn fetch_spotify_oauth_playlist(
    http: &reqwest::Client,
    access_token: &str,
    playlist_id: &str,
) -> Result<SpotifyPlaylistPayload> {
    let url = format!("https://api.spotify.com/v1/playlists/{playlist_id}");
    let resp = http.get(&url).bearer_auth(access_token).send().await?;
    if !resp.status().is_success() {
        bail!("Spotify playlist fetch failed ({})", resp.status());
    }
    let val: Value = resp.json().await?;
    let name = val
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Spotify Playlist")
        .to_string();
    let description = val
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let thumbnail_url = val
        .pointer("/images/0/url")
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let mut tracks = Vec::new();
    if let Some(items) = val.pointer("/tracks/items").and_then(Value::as_array) {
        collect_spotify_api_playlist_items(items, &mut tracks);
    }

    let mut next_url = val
        .pointer("/tracks/next")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    while let Some(u) = next_url {
        if tracks.len() >= 250 {
            break;
        }
        let page_resp = http.get(&u).bearer_auth(access_token).send().await?;
        if !page_resp.status().is_success() {
            break;
        }
        let page: Value = page_resp.json().await?;
        if let Some(items) = page.get("items").and_then(Value::as_array) {
            collect_spotify_api_playlist_items(items, &mut tracks);
        }
        next_url = page
            .get("next")
            .and_then(Value::as_str)
            .map(ToString::to_string);
    }

    Ok(SpotifyPlaylistPayload {
        source_id: playlist_id.to_string(),
        name,
        description,
        thumbnail_url,
        tracks,
    })
}

async fn fetch_spotify_oauth_album(
    http: &reqwest::Client,
    access_token: &str,
    album_id: &str,
) -> Result<SpotifyPlaylistPayload> {
    let url = format!("https://api.spotify.com/v1/albums/{album_id}");
    let resp = http.get(&url).bearer_auth(access_token).send().await?;
    if !resp.status().is_success() {
        bail!("Spotify album fetch failed ({})", resp.status());
    }
    let val: Value = resp.json().await?;
    let name = val
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Spotify Album")
        .to_string();
    let thumbnail_url = val
        .pointer("/images/0/url")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let mut tracks = Vec::new();
    if let Some(items) = val.pointer("/tracks/items").and_then(Value::as_array) {
        for tr in items {
            if let Some(seed) = parse_api_track_obj(tr, thumbnail_url.as_deref()) {
                tracks.push(seed);
            }
        }
    }
    Ok(SpotifyPlaylistPayload {
        source_id: album_id.to_string(),
        name,
        description: Some("Imported album from Spotify".to_string()),
        thumbnail_url,
        tracks,
    })
}

async fn fetch_spotify_oauth_track(
    http: &reqwest::Client,
    access_token: &str,
    track_id: &str,
) -> Result<SpotifyPlaylistPayload> {
    let url = format!("https://api.spotify.com/v1/tracks/{track_id}");
    let resp = http.get(&url).bearer_auth(access_token).send().await?;
    if !resp.status().is_success() {
        bail!("Spotify track fetch failed ({})", resp.status());
    }
    let val: Value = resp.json().await?;
    let seed = parse_api_track_obj(&val, None).context("Invalid Spotify track response")?;
    Ok(SpotifyPlaylistPayload {
        source_id: track_id.to_string(),
        name: seed.title.clone(),
        description: Some("Imported track from Spotify".to_string()),
        thumbnail_url: seed.thumbnail_url.clone(),
        tracks: vec![seed],
    })
}

/// Fetches up to 200 of the user's Liked Songs from Spotify Web API (`/v1/me/tracks`).
pub async fn fetch_spotify_liked_payload(
    http: &reqwest::Client,
    access_token: &str,
) -> Result<SpotifyPlaylistPayload> {
    let mut tracks = Vec::new();
    let mut next_url = Some("https://api.spotify.com/v1/me/tracks?limit=50".to_string());
    let mut thumb: Option<String> = None;

    while let Some(u) = next_url {
        if tracks.len() >= 200 {
            break;
        }
        let resp = http.get(&u).bearer_auth(access_token).send().await?;
        if !resp.status().is_success() {
            bail!("Spotify /v1/me/tracks failed ({})", resp.status());
        }
        let val: Value = resp.json().await?;
        if let Some(items) = val.get("items").and_then(Value::as_array) {
            for entry in items {
                if let Some(tr) = entry.get("track") {
                    if let Some(seed) = parse_api_track_obj(tr, None) {
                        if thumb.is_none() {
                            thumb = seed.thumbnail_url.clone();
                        }
                        tracks.push(seed);
                    }
                }
            }
        }
        next_url = val
            .get("next")
            .and_then(Value::as_str)
            .map(ToString::to_string);
    }

    Ok(SpotifyPlaylistPayload {
        source_id: SPOTIFY_LIKED_ID.to_string(),
        name: "Liked Songs (Spotify)".to_string(),
        description: Some("Imported Spotify Liked Songs".to_string()),
        thumbnail_url: thumb,
        tracks,
    })
}

fn collect_spotify_api_playlist_items(items: &[Value], out: &mut Vec<SpotifyTrackSeed>) {
    for entry in items {
        let Some(tr) = entry.get("track") else {
            continue;
        };
        if tr.is_null() {
            continue;
        }
        if let Some(seed) = parse_api_track_obj(tr, None) {
            out.push(seed);
        }
    }
}

fn parse_api_track_obj(tr: &Value, fallback_thumb: Option<&str>) -> Option<SpotifyTrackSeed> {
    let title = tr.get("name").and_then(Value::as_str)?.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let artists = tr
        .get("artists")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.get("name").and_then(Value::as_str).map(ToString::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let duration_ms = tr.get("duration_ms").and_then(Value::as_u64);
    let thumbnail_url = tr
        .pointer("/album/images/0/url")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .or_else(|| fallback_thumb.map(ToString::to_string));
    Some(SpotifyTrackSeed {
        title,
        artists,
        duration_ms,
        thumbnail_url,
    })
}

/// Scores how well a YouTube Music `Track` candidate matches a Spotify track seed (`0.0..=1.0`).
pub fn score_ytm_candidate(seed: &SpotifyTrackSeed, cand: &Track) -> f32 {
    let seed_title_full = normalize_phrase(&seed.title);
    let seed_title_base = normalize_phrase(&strip_title_tags(&seed.title));
    let cand_title_full = normalize_phrase(&cand.title);
    let cand_title_base = normalize_phrase(&strip_title_tags(&cand.title));

    let title_score = if !seed_title_base.is_empty() && seed_title_base == cand_title_base {
        0.50
    } else if !seed_title_full.is_empty()
        && (cand_title_full.contains(&seed_title_base) || seed_title_base.contains(&cand_title_base))
    {
        0.40
    } else {
        0.45 * token_jaccard(&seed_title_base, &cand_title_base)
    };

    let seed_artists: String = seed.artists.join(" ");
    let seed_art_norm = normalize_phrase(&seed_artists);
    let cand_art_norm = normalize_phrase(&cand.artist_display());
    let cand_combined = format!("{cand_art_norm} {cand_title_full}");

    let artist_score = if !seed.primary_artist().is_empty()
        && cand_combined.contains(&normalize_phrase(seed.primary_artist()))
    {
        0.30
    } else {
        0.30 * token_jaccard(&seed_art_norm, &cand_art_norm)
    };

    let dur_score = match (seed.duration_secs(), cand.duration_secs) {
        (Some(s), Some(c)) => {
            let diff = s.abs_diff(c);
            if diff <= 3 {
                0.20
            } else if diff <= 8 {
                0.12
            } else if diff <= 20 {
                0.04
            } else if diff > 45 {
                -0.18
            } else {
                0.0
            }
        }
        _ => 0.02,
    };

    let mut noise_penalty = 0.0f32;
    let seed_lower = seed.title.to_ascii_lowercase();
    let cand_lower = cand.title.to_ascii_lowercase();
    for tag in [
        "karaoke",
        "instrumental",
        "8d audio",
        "slowed",
        "reverb",
        "nightcore",
        "sped up",
        "cover",
        "live",
        "remix",
    ] {
        if cand_lower.contains(tag) && !seed_lower.contains(tag) {
            noise_penalty += 0.25;
        }
    }

    (title_score + artist_score + dur_score - noise_penalty).clamp(0.0, 1.0)
}

/// Searches YouTube Music and selects the highest-scoring track match for a Spotify seed.
pub async fn match_spotify_track(ytm: &YtmClient, seed: &SpotifyTrackSeed) -> Option<Track> {
    let query = if seed.primary_artist().is_empty() {
        seed.title.clone()
    } else {
        format!("{} {}", seed.title, seed.primary_artist())
    };

    let mut candidates = match ytm.search(&query, SearchFilter::Songs).await {
        Ok(res) => res.tracks,
        Err(_) => Vec::new(),
    };
    if candidates.is_empty() {
        if let Ok(res) = ytm.search(&query, SearchFilter::All).await {
            candidates = res.tracks;
        }
    }

    let best = candidates
        .into_iter()
        .map(|t| {
            let s = score_ytm_candidate(seed, &t);
            (s, t)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))?;

    if best.0 >= 0.32 {
        Some(best.1)
    } else {
        None
    }
}

/// Concurrently matches a Spotify playlist against YouTube Music (up to 3 tracks in flight)
/// and streams live `ImportEvent` progress updates.
pub async fn run_spotify_import_job(
    ytm: Arc<YtmClient>,
    payload: SpotifyPlaylistPayload,
    tx: mpsc::UnboundedSender<ImportEvent>,
) {
    let total = payload.tracks.len();
    let _ = tx.send(ImportEvent::Started {
        playlist_name: payload.name.clone(),
        total,
    });

    let sem = Arc::new(Semaphore::new(3));
    let done_counter = Arc::new(AtomicUsize::new(0));
    let matched_counter = Arc::new(AtomicUsize::new(0));

    let mut handles = Vec::with_capacity(total);
    for (idx, seed) in payload.tracks.into_iter().enumerate() {
        let permit = Arc::clone(&sem);
        let ytm_c = Arc::clone(&ytm);
        let tx_c = tx.clone();
        let pname = payload.name.clone();
        let done_c = Arc::clone(&done_counter);
        let matched_c = Arc::clone(&matched_counter);

        handles.push(tokio::spawn(async move {
            let _guard = permit.acquire().await.ok();
            let matched = match_spotify_track(&ytm_c, &seed).await;
            let done = done_c.fetch_add(1, Ordering::SeqCst) + 1;
            let matched_cnt = if matched.is_some() {
                matched_c.fetch_add(1, Ordering::SeqCst) + 1
            } else {
                matched_c.load(Ordering::SeqCst)
            };
            let _ = tx_c.send(ImportEvent::Progress {
                playlist_name: pname,
                done,
                total,
                matched: matched_cnt,
            });
            (idx, matched)
        }));
    }

    let mut ordered: Vec<(usize, Option<Track>)> = Vec::with_capacity(handles.len());
    for h in handles {
        if let Ok(item) = h.await {
            ordered.push(item);
        }
    }
    ordered.sort_by_key(|(idx, _)| *idx);

    let matched_tracks: Vec<Track> = ordered.into_iter().filter_map(|(_, t)| t).collect();
    if matched_tracks.is_empty() {
        let _ = tx.send(ImportEvent::Failed(format!(
            "Could not match any tracks from '{}' on YouTube Music.",
            payload.name
        )));
        return;
    }

    let _ = tx.send(ImportEvent::Finished {
        playlist_name: payload.name,
        description: payload.description,
        source_id: payload.source_id,
        thumbnail_url: payload.thumbnail_url,
        matched_tracks,
        total,
    });
}

fn strip_title_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth_paren = 0usize;
    let mut depth_brack = 0usize;
    for ch in s.chars() {
        match ch {
            '(' => depth_paren += 1,
            ')' => depth_paren = depth_paren.saturating_sub(1),
            '[' => depth_brack += 1,
            ']' => depth_brack = depth_brack.saturating_sub(1),
            _ if depth_paren == 0 && depth_brack == 0 => out.push(ch),
            _ => {}
        }
    }
    if let Some((before, _)) = out.split_once(" - ") {
        before.to_string()
    } else {
        out
    }
}

fn normalize_phrase(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        for lc in ch.to_lowercase() {
            if lc.is_alphanumeric() {
                out.push(lc);
                prev_space = false;
            } else if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        }
    }
    out.trim().to_string()
}

fn token_jaccard(a: &str, b: &str) -> f32 {
    let sa: HashSet<&str> = a.split_whitespace().collect();
    let sb: HashSet<&str> = b.split_whitespace().collect();
    if sa.is_empty() || sb.is_empty() {
        return 0.0;
    }
    let inter = sa.intersection(&sb).count() as f32;
    let union = sa.union(&sb).count() as f32;
    inter / union
}

fn encode_form_params(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_core::ArtistRef;

    #[test]
    fn parses_spotify_urls_and_uris() {
        assert_eq!(
            parse_spotify_url("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=123"),
            Some(SpotifyTarget::Playlist("37i9dQZF1DXcBWIGoYBM5M".into()))
        );
        assert_eq!(
            parse_spotify_url("https://open.spotify.com/intl-id/album/4aawyAB9vmqN3uQ7FjRGTy"),
            Some(SpotifyTarget::Album("4aawyAB9vmqN3uQ7FjRGTy".into()))
        );
        assert_eq!(
            parse_spotify_url("spotify:track:4uLU6hMCjMI75M1A2tKUQC"),
            Some(SpotifyTarget::Track("4uLU6hMCjMI75M1A2tKUQC".into()))
        );
        assert_eq!(parse_spotify_url("https://music.youtube.com/playlist?list=123"), None);
    }

    #[test]
    fn parses_spotify_embed_next_data_json() {
        let json_doc = serde_json::json!({
            "props": {
                "pageProps": {
                    "state": {
                        "data": {
                            "entity": {
                                "name": "Synthwave Nights",
                                "subtitle": "Aether Curated",
                                "coverArt": { "sources": [{ "url": "https://i.scdn.co/image/cover1" }] },
                                "trackList": [
                                    { "title": "Nightcall", "subtitle": "Kavinsky", "duration": 258000 },
                                    { "title": "Resonance", "subtitle": "HOME, Guest", "duration": 212000 }
                                ]
                            }
                        }
                    }
                }
            }
        });
        let html = format!(
            "<html><body><script id=\"__NEXT_DATA__\" type=\"application/json\">{json_doc}</script></body></html>"
        );
        let parsed = parse_spotify_embed_html(&html, "pl123").unwrap();
        assert_eq!(parsed.name, "Synthwave Nights");
        assert_eq!(parsed.thumbnail_url.as_deref(), Some("https://i.scdn.co/image/cover1"));
        assert_eq!(parsed.tracks.len(), 2);
        assert_eq!(parsed.tracks[0].title, "Nightcall");
        assert_eq!(parsed.tracks[0].primary_artist(), "Kavinsky");
        assert_eq!(parsed.tracks[0].duration_secs(), Some(258));
        assert_eq!(parsed.tracks[1].artists, vec!["HOME", "Guest"]);
    }

    #[test]
    fn scores_exact_song_higher_than_remix_or_karaoke() {
        let seed = SpotifyTrackSeed {
            title: "Blinding Lights".into(),
            artists: vec!["The Weeknd".into()],
            duration_ms: Some(200_000),
            thumbnail_url: None,
        };
        let exact = Track {
            video_id: "good".into(),
            title: "Blinding Lights".into(),
            artists: vec![ArtistRef {
                name: "The Weeknd".into(),
                browse_id: None,
            }],
            album: None,
            duration_secs: Some(201),
            thumbnail_url: None,
            is_explicit: false,
        };
        let karaoke = Track {
            video_id: "bad1".into(),
            title: "Blinding Lights (Karaoke Version) [Slowed + Reverb]".into(),
            artists: vec![ArtistRef {
                name: "Cover Band".into(),
                browse_id: None,
            }],
            album: None,
            duration_secs: Some(245),
            thumbnail_url: None,
            is_explicit: false,
        };

        let s_exact = score_ytm_candidate(&seed, &exact);
        let s_karaoke = score_ytm_candidate(&seed, &karaoke);
        assert!(s_exact > 0.90, "expected >0.90, got {s_exact}");
        assert!(s_exact > s_karaoke + 0.4, "exact={s_exact}, karaoke={s_karaoke}");
    }
}
