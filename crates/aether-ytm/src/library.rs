use std::collections::HashMap;

use aether_core::{
    ArtistRef, CollectionDetail, CollectionKind, ShelfItem, Track, YtmAccountInfo,
    YtmLibrarySnapshot,
};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::auth::percent_encode;
use crate::client::{YtmClient, PROFILE_WEB_REMIX};
use crate::parser::{extract_best_thumbnail, extract_runs_text, parse_library_items};

const YT_DATA_API_BASE: &str = "https://www.googleapis.com/youtube/v3";

/// Parses ISO-8601 YouTube Data API v3 video duration (e.g. `PT3M45S`, `PT1H2M10S`) into seconds.
pub fn parse_iso8601_duration_secs(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('P') {
        return None;
    }
    let mut num: u64 = 0;
    let mut has_digit = false;
    let mut in_time = false;
    let mut total: u64 = 0;
    let mut found_unit = false;

    for ch in trimmed[1..].chars() {
        if ch == 'T' {
            in_time = true;
            continue;
        }
        if let Some(d) = ch.to_digit(10) {
            num = num.checked_mul(10)?.checked_add(d as u64)?;
            has_digit = true;
            continue;
        }
        if !has_digit {
            return None;
        }
        match (in_time, ch) {
            (false, 'D') => total = total.checked_add(num.checked_mul(86_400)?)?,
            (true, 'H') => total = total.checked_add(num.checked_mul(3_600)?)?,
            (true, 'M') => total = total.checked_add(num.checked_mul(60)?)?,
            (true, 'S') => total = total.checked_add(num)?,
            _ => return None,
        }
        found_unit = true;
        num = 0;
        has_digit = false;
    }

    found_unit.then_some(total)
}

impl YtmClient {
    async fn yt_api_get(&self, url: &str) -> Result<Value> {
        let token = self
            .ensure_fresh_oauth_token_string()
            .await
            .context("Google OAuth access token unavailable")?;
        let resp = self
            .http()
            .get(url)
            .bearer_auth(&token)
            .send()
            .await
            .with_context(|| format!("YouTube Data API GET failed: {url}"))?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            bail!(
                "YouTube Data API returned HTTP {status}: {}",
                &text[..text.len().min(280)]
            );
        }
        Ok(serde_json::from_str(&text)?)
    }

    async fn yt_api_post_empty(&self, url: &str) -> Result<()> {
        let token = self
            .ensure_fresh_oauth_token_string()
            .await
            .context("Google OAuth access token unavailable")?;
        let resp = self
            .http()
            .post(url)
            .bearer_auth(&token)
            .header("Content-Length", "0")
            .send()
            .await
            .with_context(|| format!("YouTube Data API POST failed: {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!(
                "YouTube Data API returned HTTP {status}: {}",
                &text[..text.len().min(280)]
            );
        }
        Ok(())
    }

    async fn yt_api_post_json(&self, url: &str, body: &Value) -> Result<Value> {
        let token = self
            .ensure_fresh_oauth_token_string()
            .await
            .context("Google OAuth access token unavailable")?;
        let resp = self
            .http()
            .post(url)
            .bearer_auth(&token)
            .json(body)
            .send()
            .await
            .with_context(|| format!("YouTube Data API POST failed: {url}"))?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            bail!(
                "YouTube Data API returned HTTP {status}: {}",
                &text[..text.len().min(280)]
            );
        }
        Ok(serde_json::from_str(&text)?)
    }

    /// Verifies signed-in YouTube Music credentials and fetches user account profile info.
    pub async fn fetch_account_info(&self) -> Result<YtmAccountInfo> {
        let menu_res = self
            .post_innertube("account/account_menu", &PROFILE_WEB_REMIX, json!({}))
            .await;

        if let Ok(ref raw) = menu_res {
            if let Some(header) = find_active_account_header(raw) {
                let name = header
                    .get("accountName")
                    .and_then(extract_runs_text)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "YouTube Music User".to_string());

                let handle = header
                    .get("channelHandle")
                    .and_then(extract_runs_text)
                    .or_else(|| header.get("email").and_then(extract_runs_text));

                let avatar_url = header
                    .get("accountPhoto")
                    .and_then(extract_best_thumbnail);

                return Ok(YtmAccountInfo {
                    name,
                    handle,
                    avatar_url,
                });
            }
        }

        // Official YouTube Data API v3 lookup for OAuth 2.0 Bearer sessions
        if self.is_oauth() {
            let val = self
                .yt_api_get(&format!("{YT_DATA_API_BASE}/channels?part=snippet&mine=true"))
                .await
                .map_err(|err| {
                    anyhow::anyhow!(
                        "{err}. Ensure YouTube Data API v3 is enabled and your Google account is added as a Test User if the OAuth app is in Testing mode."
                    )
                })?;

            if let Some(item) = val.pointer("/items/0/snippet") {
                let name = item
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("YouTube Music User")
                    .to_string();
                let handle = item
                    .get("customUrl")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                let avatar_url = item
                    .pointer("/thumbnails/default/url")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                return Ok(YtmAccountInfo {
                    name,
                    handle,
                    avatar_url,
                });
            }

            return Ok(YtmAccountInfo {
                name: "Google Account".to_string(),
                handle: Some("YouTube Music OAuth 2.0".to_string()),
                avatar_url: None,
            });
        }

        if let Err(err) = menu_res {
            return Err(err);
        }

        bail!(
            "YouTube Music returned no signed-in account header. Your session may be expired or logged out."
        )
    }

    /// Fetches user's saved & created playlists from `FEmusic_liked_playlists`,
    /// falling back to YouTube Data API v3 when using OAuth 2.0.
    pub async fn fetch_library_playlists(&self) -> Result<Vec<ShelfItem>> {
        let innertube_res = self
            .post_innertube(
                "browse",
                &PROFILE_WEB_REMIX,
                json!({ "browseId": "FEmusic_liked_playlists" }),
            )
            .await;

        let items: Vec<ShelfItem> = match &innertube_res {
            Ok(raw) => parse_library_items(raw)
                .into_iter()
                .filter(|item| match item {
                    ShelfItem::Playlist { browse_id, .. } => {
                        !browse_id.is_empty() && browse_id != "VLSE" && browse_id != "SE"
                    }
                    _ => false,
                })
                .collect(),
            Err(_) => Vec::new(),
        };

        if !items.is_empty() {
            return Ok(items);
        }

        if self.is_oauth() {
            return self.fetch_oauth_user_playlists().await;
        }

        innertube_res?;
        Ok(items)
    }

    async fn fetch_oauth_user_playlists(&self) -> Result<Vec<ShelfItem>> {
        let val = self
            .yt_api_get(&format!(
                "{YT_DATA_API_BASE}/playlists?part=snippet,contentDetails&mine=true&maxResults=50"
            ))
            .await?;

        let mut out = Vec::new();
        if let Some(items) = val.get("items").and_then(Value::as_array) {
            for item in items {
                let Some(id) = item.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let title = item
                    .pointer("/snippet/title")
                    .and_then(Value::as_str)
                    .unwrap_or("Playlist")
                    .to_string();
                let count = item
                    .pointer("/contentDetails/itemCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let thumb = extract_yt_api_thumbnail(item.pointer("/snippet/thumbnails"));
                out.push(ShelfItem::Playlist {
                    browse_id: format!("VL{id}"),
                    title,
                    subtitle: format!("YouTube Playlist · {count} tracks"),
                    thumbnail_url: thumb,
                });
            }
        }
        Ok(out)
    }

    /// Fetches user's YouTube Music Liked Songs (`LM`, `VLLM`, or OAuth2 `videos?myRating=like`).
    pub async fn fetch_liked_songs(&self) -> Result<Vec<Track>> {
        if let Ok(detail) = self.browse_collection("LM").await {
            if !detail.tracks.is_empty() {
                return Ok(detail.tracks);
            }
        }
        if let Ok(fallback) = self.browse_collection("VLLM").await {
            if !fallback.tracks.is_empty() {
                return Ok(fallback.tracks);
            }
        }

        if self.is_oauth() {
            return self.fetch_oauth_liked_videos().await;
        }

        Ok(Vec::new())
    }

    async fn fetch_oauth_liked_videos(&self) -> Result<Vec<Track>> {
        let val = self
            .yt_api_get(&format!(
                "{YT_DATA_API_BASE}/videos?part=snippet,contentDetails&myRating=like&maxResults=50"
            ))
            .await?;

        let mut out = Vec::new();
        if let Some(items) = val.get("items").and_then(Value::as_array) {
            for item in items {
                let Some(vid) = item.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let title = item
                    .pointer("/snippet/title")
                    .and_then(Value::as_str)
                    .unwrap_or("Track")
                    .to_string();
                let artist = clean_channel_artist(
                    item.pointer("/snippet/channelTitle")
                        .and_then(Value::as_str)
                        .unwrap_or("YouTube"),
                );
                let duration_secs = item
                    .pointer("/contentDetails/duration")
                    .and_then(Value::as_str)
                    .and_then(parse_iso8601_duration_secs);
                let thumb = extract_yt_api_thumbnail(item.pointer("/snippet/thumbnails"));

                out.push(Track {
                    video_id: vid.to_string(),
                    title,
                    artists: vec![ArtistRef {
                        name: artist,
                        browse_id: None,
                    }],
                    album: None,
                    duration_secs,
                    thumbnail_url: thumb,
                    is_explicit: false,
                });
            }
        }
        Ok(out)
    }

    /// Fetches a private/user playlist via YouTube Data API v3 when OAuth 2.0 is signed in.
    pub async fn fetch_oauth_playlist_detail(&self, browse_id: &str) -> Result<CollectionDetail> {
        let pl_id = browse_id.strip_prefix("VL").unwrap_or(browse_id);
        let pl_val = self
            .yt_api_get(&format!(
                "{YT_DATA_API_BASE}/playlists?part=snippet&id={}",
                percent_encode(pl_id)
            ))
            .await?;

        let header = pl_val.pointer("/items/0/snippet");
        let title = header
            .and_then(|s| s.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("Playlist")
            .to_string();
        let owner = header
            .and_then(|s| s.get("channelTitle"))
            .and_then(Value::as_str)
            .unwrap_or("YouTube Playlist")
            .to_string();
        let description = header
            .and_then(|s| s.get("description"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let thumbnail_url =
            extract_yt_api_thumbnail(header.and_then(|s| s.get("thumbnails")));

        let mut tracks = Vec::new();
        let mut page_token: Option<String> = None;
        for _page in 0..2 {
            let mut url = format!(
                "{YT_DATA_API_BASE}/playlistItems?part=snippet,contentDetails&playlistId={}&maxResults=50",
                percent_encode(pl_id)
            );
            if let Some(ref pt) = page_token {
                url.push_str("&pageToken=");
                url.push_str(&percent_encode(pt));
            }
            let items_val = self.yt_api_get(&url).await?;
            if let Some(arr) = items_val.get("items").and_then(Value::as_array) {
                for it in arr {
                    let Some(vid) = it
                        .pointer("/contentDetails/videoId")
                        .or_else(|| it.pointer("/snippet/resourceId/videoId"))
                        .and_then(Value::as_str)
                    else {
                        continue;
                    };
                    let tr_title = it
                        .pointer("/snippet/title")
                        .and_then(Value::as_str)
                        .unwrap_or("Track")
                        .to_string();
                    if tr_title == "Deleted video" || tr_title == "Private video" {
                        continue;
                    }
                    let ch = it
                        .pointer("/snippet/videoOwnerChannelTitle")
                        .or_else(|| it.pointer("/snippet/channelTitle"))
                        .and_then(Value::as_str)
                        .unwrap_or(&owner);
                    let thumb = extract_yt_api_thumbnail(it.pointer("/snippet/thumbnails"))
                        .or_else(|| thumbnail_url.clone());

                    tracks.push(Track {
                        video_id: vid.to_string(),
                        title: tr_title,
                        artists: vec![ArtistRef {
                            name: clean_channel_artist(ch),
                            browse_id: None,
                        }],
                        album: None,
                        duration_secs: None,
                        thumbnail_url: thumb,
                        is_explicit: false,
                    });
                }
            }
            page_token = items_val
                .get("nextPageToken")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            if page_token.is_none() {
                break;
            }
        }

        // Enrich track durations in chunks of 50
        for chunk in tracks.chunks_mut(50) {
            let ids: String = chunk
                .iter()
                .map(|t| t.video_id.as_str())
                .collect::<Vec<_>>()
                .join(",");
            if ids.is_empty() {
                continue;
            }
            if let Ok(vid_val) = self
                .yt_api_get(&format!(
                    "{YT_DATA_API_BASE}/videos?part=contentDetails&id={}",
                    percent_encode(&ids)
                ))
                .await
            {
                let mut dur_map: HashMap<String, u64> = HashMap::new();
                if let Some(items) = vid_val.get("items").and_then(Value::as_array) {
                    for v in items {
                        if let (Some(id), Some(dur)) = (
                            v.get("id").and_then(Value::as_str),
                            v.pointer("/contentDetails/duration")
                                .and_then(Value::as_str)
                                .and_then(parse_iso8601_duration_secs),
                        ) {
                            dur_map.insert(id.to_string(), dur);
                        }
                    }
                }
                for t in chunk.iter_mut() {
                    if let Some(&d) = dur_map.get(&t.video_id) {
                        t.duration_secs = Some(d);
                    }
                }
            }
        }

        Ok(CollectionDetail {
            browse_id: browse_id.to_string(),
            kind: CollectionKind::Playlist,
            title,
            subtitle: owner,
            description,
            thumbnail_url,
            tracks,
        })
    }

    /// Fetches user's library saved albums (`FEmusic_liked_albums`).
    pub async fn fetch_library_albums(&self) -> Result<Vec<ShelfItem>> {
        let raw = self
            .post_innertube(
                "browse",
                &PROFILE_WEB_REMIX,
                json!({ "browseId": "FEmusic_liked_albums" }),
            )
            .await?;
        Ok(parse_library_items(&raw))
    }

    /// Fetches user's subscribed/library artists (`FEmusic_library_corpus_track_artists`).
    pub async fn fetch_library_artists(&self) -> Result<Vec<ShelfItem>> {
        let raw = self
            .post_innertube(
                "browse",
                &PROFILE_WEB_REMIX,
                json!({ "browseId": "FEmusic_library_corpus_track_artists" }),
            )
            .await?;
        let mut items = parse_library_items(&raw);
        if items.is_empty() {
            if let Ok(fb) = self
                .post_innertube(
                    "browse",
                    &PROFILE_WEB_REMIX,
                    json!({ "browseId": "FEmusic_library_corpus_artists" }),
                )
                .await
            {
                items = parse_library_items(&fb);
            }
        }
        Ok(items)
    }

    /// Fetches recently played tracks from YouTube Music history (`FEmusic_history`).
    pub async fn fetch_ytm_history(&self) -> Result<Vec<Track>> {
        let raw = self
            .post_innertube(
                "browse",
                &PROFILE_WEB_REMIX,
                json!({ "browseId": "FEmusic_history" }),
            )
            .await?;
        Ok(parse_library_items(&raw)
            .into_iter()
            .filter_map(|it| match it {
                ShelfItem::Track(t) => Some(t),
                _ => None,
            })
            .collect())
    }

    /// Syncs all YTM Library tabs concurrently, returning best-effort results.
    pub async fn fetch_library_snapshot(&self) -> Result<YtmLibrarySnapshot> {
        if !self.is_authenticated() {
            bail!("Not signed in to YouTube Music");
        }

        let (pl_res, liked_res, alb_res, art_res, hist_res) = tokio::join!(
            self.fetch_library_playlists(),
            self.fetch_liked_songs(),
            self.fetch_library_albums(),
            self.fetch_library_artists(),
            self.fetch_ytm_history(),
        );

        let all_failed = pl_res.is_err()
            && liked_res.is_err()
            && alb_res.is_err()
            && art_res.is_err()
            && hist_res.is_err();
        if all_failed {
            return Err(pl_res
                .err()
                .unwrap_or_else(|| anyhow::anyhow!("Library sync failed")));
        }

        Ok(YtmLibrarySnapshot {
            playlists: pl_res.unwrap_or_default(),
            liked_songs: liked_res.unwrap_or_default(),
            albums: alb_res.unwrap_or_default(),
            artists: art_res.unwrap_or_default(),
            history: hist_res.unwrap_or_default(),
        })
    }

    /// Likes or removes like on a YouTube Music video ID (with YouTube Data API v3 fallback for OAuth2).
    pub async fn set_like_status(&self, video_id: &str, liked: bool) -> Result<()> {
        if !self.is_authenticated() {
            return Ok(());
        }
        let endpoint = if liked {
            "like/like"
        } else {
            "like/removelike"
        };
        let res = self
            .post_innertube(
                endpoint,
                &PROFILE_WEB_REMIX,
                json!({
                    "target": {
                        "videoId": video_id,
                    }
                }),
            )
            .await;

        if res.is_err() && self.is_oauth() {
            let rating = if liked { "like" } else { "none" };
            let url = format!(
                "{YT_DATA_API_BASE}/videos/rate?id={}&rating={rating}",
                percent_encode(video_id)
            );
            return self.yt_api_post_empty(&url).await;
        }
        res.map(|_| ())
    }

    /// Creates a private playlist on the user's YouTube / YouTube Music account and populates tracks.
    pub async fn create_ytm_playlist(
        &self,
        title: &str,
        description: &str,
        video_ids: &[String],
    ) -> Result<String> {
        if !self.is_authenticated() {
            bail!("Sign in to Google / YouTube Music first to save playlists.");
        }
        let body = json!({
            "title": title,
            "description": description,
            "privacyStatus": "PRIVATE",
            "videoIds": video_ids,
        });
        let res = self
            .post_innertube("playlist/create", &PROFILE_WEB_REMIX, body)
            .await;

        if let Ok(resp) = &res {
            if let Some(id) = resp.get("playlistId").and_then(Value::as_str) {
                return Ok(id.to_string());
            }
        }

        if self.is_oauth() {
            let created = self
                .yt_api_post_json(
                    &format!("{YT_DATA_API_BASE}/playlists?part=snippet,status"),
                    &json!({
                        "snippet": {
                            "title": title,
                            "description": description,
                        },
                        "status": {
                            "privacyStatus": "private"
                        }
                    }),
                )
                .await?;
            let id = created
                .get("id")
                .and_then(Value::as_str)
                .context("YouTube API playlists.insert did not return id")?
                .to_string();

            for vid in video_ids.iter().take(50) {
                let _ = self
                    .yt_api_post_json(
                        &format!("{YT_DATA_API_BASE}/playlistItems?part=snippet"),
                        &json!({
                            "snippet": {
                                "playlistId": id,
                                "resourceId": {
                                    "kind": "youtube#video",
                                    "videoId": vid,
                                }
                            }
                        }),
                    )
                    .await;
            }
            return Ok(id);
        }

        match res {
            Ok(_) => bail!("InnerTube playlist/create did not return playlistId"),
            Err(err) => Err(err),
        }
    }
}

fn clean_channel_artist(raw: &str) -> String {
    raw.trim()
        .strip_suffix(" - Topic")
        .unwrap_or(raw.trim())
        .to_string()
}

fn extract_yt_api_thumbnail(thumbs: Option<&Value>) -> Option<String> {
    let t = thumbs?;
    for key in ["high", "medium", "standard", "maxres", "default"] {
        if let Some(url) = t.pointer(&format!("/{key}/url")).and_then(Value::as_str) {
            return Some(url.to_string());
        }
    }
    None
}

fn find_active_account_header(val: &Value) -> Option<&Value> {
    match val {
        Value::Object(map) => {
            if let Some(h) = map.get("activeAccountHeaderRenderer") {
                return Some(h);
            }
            for child in map.values() {
                if let Some(found) = find_active_account_header(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for child in arr {
                if let Some(found) = find_active_account_header(child) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iso8601_youtube_duration() {
        assert_eq!(parse_iso8601_duration_secs("PT3M45S"), Some(225));
        assert_eq!(parse_iso8601_duration_secs("PT1H2M10S"), Some(3730));
        assert_eq!(parse_iso8601_duration_secs("PT45S"), Some(45));
        assert_eq!(parse_iso8601_duration_secs("PT4M"), Some(240));
        assert_eq!(parse_iso8601_duration_secs("invalid"), None);
    }
}
