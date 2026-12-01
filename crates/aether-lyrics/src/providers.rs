use std::sync::Arc;
use std::time::Duration;

use aether_core::{Database, Track};
use aether_ytm::{YtmClient, YtmRawLyrics};
use anyhow::Result;
use serde::Deserialize;
use serde_json::Value;

use crate::model::{LyricLine, LyricsDocument, SyncLevel};
use crate::parser::{parse_kpoe_json, parse_lrc, parse_plain_lyrics};
use crate::romanize::romanize_document;

const KPOE_ENDPOINTS: [&str; 3] = [
    "https://lyricsplus.binimum.org/v2/lyrics/get",
    "https://lyricsplus.prjktla.workers.dev/v2/lyrics/get",
    "https://lyrics-plus-backend.vercel.app/v2/lyrics/get",
];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibResponse {
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

/// Multi-provider lyrics resolver prioritizing syllable/word sync, cached in SQLite.
pub struct LyricsService {
    http: reqwest::Client,
    db: Arc<Database>,
    ytm: Arc<YtmClient>,
}

impl LyricsService {
    pub fn new(db: Arc<Database>, ytm: Arc<YtmClient>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .connect_timeout(Duration::from_secs(3))
            .user_agent("AetherPlay/0.1.0 (https://github.com/aetherplay)")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self { http, db, ytm }
    }

    /// Fetches lyrics via SQLite cache (auto-upgrading legacy Line/Plain caches once via LyricsPlus),
    /// then LyricsPlus (Apple Music Syllable/Word), LRCLIB, and YTM fallback.
    pub async fn fetch_lyrics(&self, track: &Track) -> Result<Option<LyricsDocument>> {
        if let Ok(Some(cached)) = self.db.get_lyrics(&track.video_id) {
            if let Ok(mut doc) = serde_json::from_str::<LyricsDocument>(&cached.payload_json) {
                let needs_upgrade = matches!(doc.sync_level, SyncLevel::Line | SyncLevel::Plain)
                    && !cached.provider.contains("Apple")
                    && !cached.provider.contains("LyricsPlus")
                    && !cached.provider.ends_with(" · checked");
                if needs_upgrade {
                    if let Some(mut upgraded) = self.fetch_kpoe(track).await {
                        if matches!(upgraded.sync_level, SyncLevel::Syllable | SyncLevel::Word) {
                            romanize_document(&mut upgraded);
                            if let Ok(json) = serde_json::to_string(&upgraded) {
                                let _ = self.db.put_lyrics(
                                    &track.video_id,
                                    upgraded.sync_level.badge(),
                                    &upgraded.provider,
                                    &json,
                                );
                            }
                            return Ok(Some(upgraded));
                        }
                    }
                    let checked_provider = format!("{} · checked", cached.provider);
                    let _ = self.db.put_lyrics(
                        &track.video_id,
                        doc.sync_level.badge(),
                        &checked_provider,
                        &cached.payload_json,
                    );
                }
                romanize_document(&mut doc);
                return Ok(Some(doc));
            }
        }

        let mut found: Option<LyricsDocument> = None;

        if let Some(doc) = self.fetch_kpoe(track).await {
            found = Some(doc);
        }

        // If LyricsPlus had no word/syllable sync or failed, check LRCLIB.
        if found
            .as_ref()
            .map(|d| d.sync_level == SyncLevel::Plain)
            .unwrap_or(true)
        {
            if let Some(lrc_doc) = self.fetch_lrclib(track).await {
                if found.is_none() || lrc_doc.sync_level != SyncLevel::Plain {
                    found = Some(lrc_doc);
                }
            }
        }

        // Final fallback: YouTube Music native lyrics.
        if found.is_none() {
            if let Ok(Some(raw)) = self.ytm.fetch_ytm_lyrics(&track.video_id).await {
                let doc = match raw {
                    YtmRawLyrics::Timed(lines) => LyricsDocument {
                        sync_level: SyncLevel::Line,
                        provider: "YouTube Music".to_string(),
                        lines: lines
                            .into_iter()
                            .map(|l| LyricLine {
                                start_ms: l.start_ms,
                                end_ms: l.end_ms,
                                text: l.text,
                                romanized: None,
                                is_background: false,
                                words: Vec::new(),
                            })
                            .collect(),
                    },
                    YtmRawLyrics::Plain(txt) => parse_plain_lyrics(&txt, "YouTube Music"),
                };
                if !doc.lines.is_empty() {
                    found = Some(doc);
                }
            }
        }

        if let Some(mut doc) = found {
            romanize_document(&mut doc);
            if let Ok(json) = serde_json::to_string(&doc) {
                let _ = self.db.put_lyrics(
                    &track.video_id,
                    doc.sync_level.badge(),
                    &doc.provider,
                    &json,
                );
            }
            return Ok(Some(doc));
        }

        Ok(None)
    }

    async fn fetch_kpoe(&self, track: &Track) -> Option<LyricsDocument> {
        let artist = track.primary_artist();
        let album = track.album.as_ref().map(|a| a.title.as_str()).unwrap_or("");
        let dur_str = track
            .duration_secs
            .map(|d| d.to_string())
            .unwrap_or_default();

        for base in KPOE_ENDPOINTS {
            let mut req = self.http.get(base).query(&[
                ("title", track.title.as_str()),
                ("artist", artist),
                ("source", "apple,lyricsplus,musixmatch,spotify,musixmatch-word"),
            ]);
            if !album.is_empty() {
                req = req.query(&[("album", album)]);
            }
            if !dur_str.is_empty() {
                req = req.query(&[("duration", dur_str.as_str())]);
            }

            let Ok(resp) = req.timeout(Duration::from_secs(4)).send().await else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(val) = resp.json::<Value>().await else {
                continue;
            };
            if let Some(doc) = parse_kpoe_json(&val) {
                return Some(doc);
            }
        }
        None
    }

    async fn fetch_lrclib(&self, track: &Track) -> Option<LyricsDocument> {
        let artist = track.primary_artist();
        let mut req = self.http.get("https://lrclib.net/api/get").query(&[
            ("track_name", track.title.as_str()),
            ("artist_name", artist),
        ]);
        if let Some(album) = &track.album {
            req = req.query(&[("album_name", album.title.as_str())]);
        }
        if let Some(dur) = track.duration_secs {
            req = req.query(&[("duration", &dur.to_string())]);
        }

        if let Ok(resp) = req.send().await {
            if resp.status().is_success() {
                if let Ok(item) = resp.json::<LrclibResponse>().await {
                    if let Some(doc) = lrclib_item_to_doc(item) {
                        return Some(doc);
                    }
                }
            }
        }

        // Fallback to LRCLIB search query
        let q = format!("{} {}", artist, track.title);
        let resp = self
            .http
            .get("https://lrclib.net/api/search")
            .query(&[("q", q.as_str())])
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let items: Vec<LrclibResponse> = resp.json().await.ok()?;
        for item in items {
            if let Some(doc) = lrclib_item_to_doc(item) {
                return Some(doc);
            }
        }
        None
    }
}

fn lrclib_item_to_doc(item: LrclibResponse) -> Option<LyricsDocument> {
    if let Some(synced) = item.synced_lyrics {
        let doc = parse_lrc(&synced, "LRCLIB");
        if !doc.lines.is_empty() {
            return Some(doc);
        }
    }
    if let Some(plain) = item.plain_lyrics {
        let doc = parse_plain_lyrics(&plain, "LRCLIB");
        if !doc.lines.is_empty() {
            return Some(doc);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_core::ArtistRef;

    #[tokio::test]
    #[ignore = "live lyricsplus word-sync check"]
    async fn live_fetches_apple_word_sync_lyrics() {
        let db = Arc::new(Database::open_in_memory().expect("in-memory db"));
        let ytm = Arc::new(YtmClient::new().expect("ytm client"));
        let svc = LyricsService::new(db, ytm);
        let track = Track {
            video_id: "BVR3k32x9h0".to_string(),
            title: "Stop The Wedding!".to_string(),
            artists: vec![ArtistRef {
                name: "Ashe".to_string(),
                browse_id: None,
            }],
            album: None,
            duration_secs: Some(199),
            thumbnail_url: None,
            is_explicit: false,
        };
        let doc = svc
            .fetch_lyrics(&track)
            .await
            .expect("fetch_lyrics")
            .expect("expected lyrics doc");
        let lines_with_words = doc.lines.iter().filter(|l| !l.words.is_empty()).count();
        println!(
            "provider={} sync={:?} lines={} with_words={}",
            doc.provider,
            doc.sync_level,
            doc.lines.len(),
            lines_with_words
        );
        assert!(matches!(
            doc.sync_level,
            SyncLevel::Syllable | SyncLevel::Word
        ));
        assert!(
            lines_with_words > 20,
            "expected > 20 word-synced lines, got {lines_with_words}"
        );
    }
}
