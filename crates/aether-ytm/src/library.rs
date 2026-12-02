use aether_core::{ShelfItem, Track, YtmAccountInfo, YtmLibrarySnapshot};
use anyhow::{bail, Result};
use serde_json::{json, Value};

use crate::client::{YtmClient, PROFILE_WEB_REMIX};
use crate::parser::{extract_best_thumbnail, extract_runs_text, parse_library_items};

impl YtmClient {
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

        // Fallback for Google OAuth 2.0 Bearer sessions when account_menu omits header.
        if let Some(token) = self.current_oauth_token() {
            if let Ok(resp) = self
                .http()
                .get("https://www.googleapis.com/youtube/v3/channels?part=snippet&mine=true")
                .bearer_auth(&token)
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(val) = resp.json::<Value>().await {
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
                } else {
                    let st = resp.status();
                    bail!("Google OAuth token verification failed ({st}). Ensure YouTube Data API v3 is enabled and your Google account is added as a Test User if the app is in Testing mode.");
                }
            }
        }

        if let Err(err) = menu_res {
            return Err(err);
        }

        bail!(
            "YouTube Music returned no signed-in account header. Your session may be expired or logged out."
        )
    }

    /// Fetches user's saved & created playlists from `FEmusic_liked_playlists`.
    pub async fn fetch_library_playlists(&self) -> Result<Vec<ShelfItem>> {
        let raw = self
            .post_innertube(
                "browse",
                &PROFILE_WEB_REMIX,
                json!({ "browseId": "FEmusic_liked_playlists" }),
            )
            .await?;
        Ok(parse_library_items(&raw)
            .into_iter()
            .filter(|item| match item {
                ShelfItem::Playlist { browse_id, .. } => {
                    !browse_id.is_empty() && browse_id != "VLSE" && browse_id != "SE"
                }
                _ => false,
            })
            .collect())
    }

    /// Fetches user's YouTube Music Liked Songs (`LM`, with `VLLM` fallback).
    pub async fn fetch_liked_songs(&self) -> Result<Vec<Track>> {
        let detail = self.browse_collection("LM").await?;
        if !detail.tracks.is_empty() {
            return Ok(detail.tracks);
        }
        let fallback = self.browse_collection("VLLM").await?;
        Ok(fallback.tracks)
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
            return Err(pl_res.err().unwrap_or_else(|| anyhow::anyhow!("Library sync failed")));
        }

        Ok(YtmLibrarySnapshot {
            playlists: pl_res.unwrap_or_default(),
            liked_songs: liked_res.unwrap_or_default(),
            albums: alb_res.unwrap_or_default(),
            artists: art_res.unwrap_or_default(),
            history: hist_res.unwrap_or_default(),
        })
    }

    /// Likes or removes like on a YouTube Music video ID for the signed-in account.
    pub async fn set_like_status(&self, video_id: &str, liked: bool) -> Result<()> {
        if !self.is_authenticated() {
            return Ok(());
        }
        let endpoint = if liked {
            "like/like"
        } else {
            "like/removelike"
        };
        let _ = self
            .post_innertube(
                endpoint,
                &PROFILE_WEB_REMIX,
                json!({
                    "target": {
                        "videoId": video_id,
                    }
                }),
            )
            .await?;
        Ok(())
    }

    /// Creates a private playlist on the user's YouTube Music account and populates tracks.
    pub async fn create_ytm_playlist(
        &self,
        title: &str,
        description: &str,
        video_ids: &[String],
    ) -> Result<String> {
        if !self.is_authenticated() {
            bail!("Sign in to YouTube Music first to export playlists.");
        }
        let body = json!({
            "title": title,
            "description": description,
            "privacyStatus": "PRIVATE",
            "videoIds": video_ids,
        });
        let resp = self
            .post_innertube("playlist/create", &PROFILE_WEB_REMIX, body)
            .await?;

        let id = resp
            .get("playlistId")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .ok_or_else(|| anyhow::anyhow!("InnerTube playlist/create did not return playlistId"))?;
        Ok(id)
    }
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
