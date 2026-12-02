use aether_core::{
    CollectionDetail, CollectionKind, HomeSection, SearchFilter, SearchResults, ShelfItem, Track,
};
use anyhow::Result;
use serde_json::{json, Value};

use crate::client::YtmClient;
use crate::parser::{
    extract_best_thumbnail, extract_runs_text, parse_home_sections, parse_playlist_panel_video,
    parse_responsive_list_item, parse_search_results,
};

/// Raw lyrics payload returned by YouTube Music's own `MPLYt_...` browse endpoint.
#[derive(Debug, Clone)]
pub enum YtmRawLyrics {
    Timed(Vec<YtmLyricsLine>),
    Plain(String),
}

#[derive(Debug, Clone)]
pub struct YtmLyricsLine {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

impl YtmClient {
    /// Fetches YouTube Music's Home feed (merging Explore shelves if logged out and sparse).
    pub async fn fetch_home(&self) -> Result<Vec<HomeSection>> {
        let home = self
            .post_web_remix_or_public("browse", json!({ "browseId": "FEmusic_home" }))
            .await?;
        let mut sections = parse_home_sections(&home);

        if sections.len() < 2 {
            if let Ok(explore) = self
                .post_web_remix_or_public("browse", json!({ "browseId": "FEmusic_explore" }))
                .await
            {
                for sec in parse_home_sections(&explore) {
                    if !sections.iter().any(|s| s.title == sec.title) {
                        sections.push(sec);
                    }
                }
            }
        }
        Ok(sections)
    }

    /// Searches YouTube Music with an optional category filter.
    pub async fn search(&self, query: &str, filter: SearchFilter) -> Result<SearchResults> {
        let mut body = json!({ "query": query });
        let params = match filter {
            SearchFilter::All => None,
            SearchFilter::Songs => Some("EgWKAQIIAWoKEAMQBBAJEAoQBQ=="),
            SearchFilter::Videos => Some("EgWKAQIQAWoKEAMQBBAJEAoQBQ=="),
            SearchFilter::Albums => Some("EgWKAQIYAWoKEAMQBBAJEAoQBQ=="),
            SearchFilter::Artists => Some("EgWKAQIgAWoKEAMQBBAJEAoQBQ=="),
            SearchFilter::Playlists => Some("EgWKAQIoAWoKEAMQBBAJEAoQBQ=="),
        };
        if let Some(p) = params {
            body["params"] = json!(p);
        }

        let raw = self.post_web_remix_or_public("search", body).await?;
        Ok(parse_search_results(&raw))
    }

    /// Fetches album, playlist, or artist details and track listing.
    pub async fn browse_collection(&self, browse_id: &str) -> Result<CollectionDetail> {
        let raw_res = self
            .post_web_remix_or_public("browse", json!({ "browseId": browse_id }))
            .await;

        let raw = match raw_res {
            Ok(val) => val,
            Err(err) => {
                if self.is_oauth() && (browse_id.starts_with("VL") || browse_id.starts_with("PL"))
                {
                    return self.fetch_oauth_playlist_detail(browse_id).await;
                }
                return Err(err);
            }
        };

        let kind = if browse_id.starts_with("MPREb_") {
            CollectionKind::Album
        } else if browse_id.starts_with("UC") {
            CollectionKind::Artist
        } else {
            CollectionKind::Playlist
        };

        let header = raw
            .pointer("/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicResponsiveHeaderRenderer")
            .or_else(|| raw.pointer("/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicEditablePlaylistDetailHeaderRenderer/header/musicResponsiveHeaderRenderer"))
            .or_else(|| raw.pointer("/header/musicEditablePlaylistDetailHeaderRenderer/header/musicDetailHeaderRenderer"))
            .or_else(|| raw.pointer("/header/musicEditablePlaylistDetailHeaderRenderer/header/musicResponsiveHeaderRenderer"))
            .or_else(|| raw.pointer("/header/musicDetailHeaderRenderer"))
            .or_else(|| raw.pointer("/header/musicImmersiveHeaderRenderer"))
            .or_else(|| raw.pointer("/header/musicVisualHeaderRenderer"));

        let title = header
            .and_then(|h| h.get("title"))
            .and_then(extract_runs_text)
            .unwrap_or_else(|| "Collection".to_string());
        let subtitle = header
            .and_then(|h| h.get("subtitle").or_else(|| h.get("straplineTextOne")))
            .and_then(extract_runs_text)
            .unwrap_or_default();
        let description = header
            .and_then(|h| h.pointer("/description/musicDescriptionShelfRenderer/description"))
            .and_then(extract_runs_text);
        let thumbnail_url = header.and_then(extract_best_thumbnail);

        let sections = raw
            .pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents")
            .or_else(|| {
                raw.pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
            })
            .and_then(Value::as_array);

        let mut tracks = Vec::new();
        if let Some(sec_arr) = sections {
            for sec in sec_arr {
                let items = sec
                    .pointer("/musicShelfRenderer/contents")
                    .or_else(|| sec.pointer("/musicPlaylistShelfRenderer/contents"))
                    .and_then(Value::as_array);
                if let Some(arr) = items {
                    for it in arr {
                        if let Some(ShelfItem::Track(mut t)) =
                            parse_responsive_list_item(it, thumbnail_url.as_deref())
                        {
                            if t.thumbnail_url.is_none() {
                                t.thumbnail_url = thumbnail_url.clone();
                            }
                            if t.artists.is_empty() && !subtitle.is_empty() {
                                t.artists.push(aether_core::ArtistRef {
                                    name: subtitle.clone(),
                                    browse_id: None,
                                });
                            }
                            tracks.push(t);
                        }
                    }
                }
            }
        }

        if tracks.is_empty()
            && self.is_oauth()
            && (browse_id.starts_with("VLPL") || browse_id.starts_with("PL"))
        {
            if let Ok(api_detail) = self.fetch_oauth_playlist_detail(browse_id).await {
                if !api_detail.tracks.is_empty() {
                    return Ok(api_detail);
                }
            }
        }

        Ok(CollectionDetail {
            browse_id: browse_id.to_string(),
            kind,
            title,
            subtitle,
            description,
            thumbnail_url,
            tracks,
        })
    }

    /// Fetches Autoplay / Radio tracks for a seed video ID.
    pub async fn fetch_radio_next(
        &self,
        video_id: &str,
        playlist_id: Option<&str>,
    ) -> Result<Vec<Track>> {
        let radio_id = playlist_id
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("RDAMVM{video_id}"));

        let raw = self
            .post_web_remix_or_public(
                "next",
                json!({
                    "videoId": video_id,
                    "playlistId": radio_id,
                    "isAudioOnly": true,
                    "enablePersistentPlaylistPanel": true
                }),
            )
            .await?;

        let mut tracks = Vec::new();
        let queue_items = raw
            .pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs/0/tabRenderer/content/musicQueueRenderer/content/playlistPanelRenderer/contents")
            .and_then(Value::as_array);

        if let Some(items) = queue_items {
            for item in items {
                if let Some(t) = parse_playlist_panel_video(item) {
                    if t.video_id != video_id {
                        tracks.push(t);
                    }
                }
            }
        }
        Ok(tracks)
    }

    /// Fetches timed or plain lyrics directly from YouTube Music's `MPLYt_...` endpoint.
    pub async fn fetch_ytm_lyrics(&self, video_id: &str) -> Result<Option<YtmRawLyrics>> {
        let next = self
            .post_web_remix_or_public(
                "next",
                json!({
                    "videoId": video_id,
                    "isAudioOnly": true
                }),
            )
            .await?;

        let Some(tabs) = next
            .pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs")
            .and_then(Value::as_array)
        else {
            return Ok(None);
        };

        let lyrics_browse_id = tabs.iter().find_map(|tab| {
            let tr = tab.get("tabRenderer")?;
            let browse_id = tr.pointer("/endpoint/browseEndpoint/browseId")?.as_str()?;
            let title = tr.get("title").and_then(Value::as_str).unwrap_or("");
            if browse_id.starts_with("MPLYt") || title.eq_ignore_ascii_case("Lyrics") {
                Some(browse_id.to_string())
            } else {
                None
            }
        });

        let Some(browse_id) = lyrics_browse_id else {
            return Ok(None);
        };

        let browse = self
            .post_web_remix_or_public("browse", json!({ "browseId": browse_id }))
            .await?;

        let Some(sections) = browse
            .pointer("/contents/sectionListRenderer/contents")
            .and_then(Value::as_array)
        else {
            return Ok(None);
        };

        for sec in sections {
            if let Some(timed) = sec.pointer("/musicTimedLyricsRenderer/timedLyricsData").and_then(Value::as_array) {
                let mut lines = Vec::new();
                for line in timed {
                    let Some(text) = line.get("lyricLine").and_then(Value::as_str) else {
                        continue;
                    };
                    let start_ms = line
                        .pointer("/cueRange/startTimeMilliseconds")
                        .and_then(Value::as_str)
                        .and_then(|s| s.parse::<u64>().ok())
                        .or_else(|| line.pointer("/cueRange/startTimeMilliseconds").and_then(Value::as_u64))
                        .unwrap_or(0);
                    let end_ms = line
                        .pointer("/cueRange/endTimeMilliseconds")
                        .and_then(Value::as_str)
                        .and_then(|s| s.parse::<u64>().ok())
                        .or_else(|| line.pointer("/cueRange/endTimeMilliseconds").and_then(Value::as_u64))
                        .unwrap_or(start_ms + 3000);
                    lines.push(YtmLyricsLine {
                        start_ms,
                        end_ms,
                        text: text.to_string(),
                    });
                }
                if !lines.is_empty() {
                    return Ok(Some(YtmRawLyrics::Timed(lines)));
                }
            }

            if let Some(desc) = sec.pointer("/musicDescriptionShelfRenderer/description") {
                if let Some(plain) = extract_runs_text(desc) {
                    return Ok(Some(YtmRawLyrics::Plain(plain)));
                }
            }
        }

        Ok(None)
    }
}
