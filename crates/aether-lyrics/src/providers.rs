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
    track_name: Option<String>,
    artist_name: Option<String>,
    duration: Option<f64>,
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
                    if let Some((mut upgraded, dur)) = self.fetch_kpoe(track).await {
                        let mismatched = duration_diff_secs(track.duration_secs, dur)
                            .is_some_and(|diff| diff > 8.0);
                        if !mismatched
                            && matches!(upgraded.sync_level, SyncLevel::Syllable | SyncLevel::Word)
                        {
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

        let mut best_pair: Option<(LyricsDocument, Option<f64>)> = self.fetch_kpoe(track).await;
        let kpoe_mismatch = best_pair
            .as_ref()
            .and_then(|(_, d)| duration_diff_secs(track.duration_secs, *d))
            .is_some_and(|diff| diff > 8.0);

        // If LyricsPlus failed, only returned Plain lyrics, or has a duration mismatch (>8s), check LRCLIB.
        let should_check_lrclib = best_pair
            .as_ref()
            .map(|(doc, _)| doc.sync_level == SyncLevel::Plain)
            .unwrap_or(true)
            || kpoe_mismatch;
        if should_check_lrclib {
            if let Some((lrc_doc, lrc_dur)) = self.fetch_lrclib(track).await {
                let lrc_diff = duration_diff_secs(track.duration_secs, lrc_dur);
                let replace = match best_pair.as_ref() {
                    None => true,
                    Some((cur_doc, _)) => {
                        (kpoe_mismatch
                            && lrc_doc.sync_level != SyncLevel::Plain
                            && lrc_diff.is_some_and(|d| d <= 4.0))
                            || (cur_doc.sync_level == SyncLevel::Plain
                                && lrc_doc.sync_level != SyncLevel::Plain)
                    }
                };
                if replace {
                    best_pair = Some((lrc_doc, lrc_dur));
                }
            }
        }

        // If external providers missed or still mismatch duration by > 8s, prefer YouTube Music timed lyrics
        // (which always match this exact video_id's audio timeline).
        let best_mismatch = best_pair
            .as_ref()
            .and_then(|(_, d)| duration_diff_secs(track.duration_secs, *d))
            .is_some_and(|diff| diff > 8.0);
        if best_pair.is_none() || best_mismatch {
            if let Ok(Some(raw)) = self.ytm.fetch_ytm_lyrics(&track.video_id).await {
                let is_timed = matches!(&raw, YtmRawLyrics::Timed(_));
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
                if !doc.lines.is_empty() && (is_timed || best_pair.is_none()) {
                    best_pair = Some((doc, track.duration_secs.map(|d| d as f64)));
                }
            }
        }

        let found = best_pair.map(|(doc, _)| doc);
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

    async fn fetch_kpoe(&self, track: &Track) -> Option<(LyricsDocument, Option<f64>)> {
        let title = clean_query_title(&track.title);
        let artist = clean_query_artist(track.primary_artist());
        let album = track.album.as_ref().map(|a| a.title.as_str()).unwrap_or("");
        let dur_str = track
            .duration_secs
            .map(|d| d.to_string())
            .unwrap_or_default();

        for base in KPOE_ENDPOINTS {
            let mut req = self.http.get(base).query(&[
                ("title", title.as_str()),
                ("artist", artist.as_str()),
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
                let dur = extract_kpoe_duration_secs(&val);
                return Some((doc, dur));
            }
        }
        None
    }

    async fn fetch_lrclib(&self, track: &Track) -> Option<(LyricsDocument, Option<f64>)> {
        let title = clean_query_title(&track.title);
        let artist = clean_query_artist(track.primary_artist());
        let mut req = self.http.get("https://lrclib.net/api/get").query(&[
            ("track_name", title.as_str()),
            ("artist_name", artist.as_str()),
        ]);
        if let Some(album) = &track.album {
            req = req.query(&[("album_name", album.title.as_str())]);
        }
        if let Some(dur) = track.duration_secs {
            req = req.query(&[("duration", &dur.to_string())]);
        }

        let mut get_fallback: Option<(LyricsDocument, Option<f64>)> = None;
        if let Ok(resp) = req.send().await {
            if resp.status().is_success() {
                if let Ok(item) = resp.json::<LrclibResponse>().await {
                    let item_dur = item.duration;
                    if let Some(doc) = lrclib_item_to_doc(item) {
                        let too_far = duration_diff_secs(track.duration_secs, item_dur)
                            .is_some_and(|d| d > 10.0);
                        if !too_far && doc.sync_level != SyncLevel::Plain {
                            return Some((doc, item_dur));
                        }
                        get_fallback = Some((doc, item_dur));
                    }
                }
            }
        }

        // Fallback to LRCLIB search query with duration + title/artist candidate scoring
        let q = format!("{artist} {title}");
        if let Ok(resp) = self
            .http
            .get("https://lrclib.net/api/search")
            .query(&[("q", q.as_str())])
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(items) = resp.json::<Vec<LrclibResponse>>().await {
                    if let Some(best) =
                        select_best_lrclib_candidate(items, &title, &artist, track.duration_secs)
                    {
                        if best.0.sync_level != SyncLevel::Plain || get_fallback.is_none() {
                            return Some(best);
                        }
                    }
                }
            }
        }
        get_fallback
    }

    /// Runs the 2-stage audio-to-lyrics alignment pipeline:
    /// - Background automatic (`!manual_trigger`): Stage 1 YTM `video_id`-locked timed reference only (0% CPU).
    /// - Manual (`manual_trigger`): Stage 1 YTM reference if available, else local `faster-whisper` word alignment.
    pub async fn auto_align_lyrics(
        &self,
        video_id: &str,
        doc: &LyricsDocument,
        audio_source: Option<&crate::sync::AudioSyncSource>,
        manual_trigger: bool,
    ) -> crate::sync::AutoSyncResult {
        use crate::sync::{
            align_lyrics_with_whisper_words, align_with_ytm_reference, AutoSyncOrigin,
            AutoSyncResult,
        };

        if doc.lines.len() < 3 {
            return AutoSyncResult {
                offset_ms: 0,
                origin: AutoSyncOrigin::Unavailable,
                confidence: 0.0,
                matched_lines: 0,
                retimed_doc: None,
                note: Some("Too few lyric lines to align".to_string()),
            };
        }

        // Stage 1: YTM reference anchor (instant, zero CPU) for external synced lyrics.
        if doc.sync_level != SyncLevel::Plain && doc.provider != "YouTube Music" {
            if let Ok(Some(YtmRawLyrics::Timed(ytm_lines))) =
                self.ytm.fetch_ytm_lyrics(video_id).await
            {
                if let Some(res) = align_with_ytm_reference(doc, &ytm_lines) {
                    if res.origin == AutoSyncOrigin::YtmReference
                        || !manual_trigger
                        || audio_source.is_none()
                    {
                        return res;
                    }
                }
            }
        }

        // Never run Whisper automatically in the background on every track skip.
        if !manual_trigger {
            return AutoSyncResult {
                offset_ms: 0,
                origin: AutoSyncOrigin::AlreadyAligned,
                confidence: 0.0,
                matched_lines: 0,
                retimed_doc: None,
                note: None,
            };
        }

        // Stage 2: Out-of-process local faster-whisper word alignment.
        let Some(src) = audio_source else {
            return AutoSyncResult {
                offset_ms: 0,
                origin: AutoSyncOrigin::Unavailable,
                confidence: 0.0,
                matched_lines: 0,
                retimed_doc: None,
                note: Some("Audio stream not ready yet".to_string()),
            };
        };

        let max_secs = if doc.sync_level == SyncLevel::Plain {
            300
        } else {
            90
        };
        match crate::whisper::transcribe_audio_with_whisper(src, max_secs).await {
            Ok(words) => align_lyrics_with_whisper_words(doc, &words),
            Err(err) => {
                tracing::warn!("Whisper AI sync failed for {video_id}: {err}");
                AutoSyncResult {
                    offset_ms: 0,
                    origin: AutoSyncOrigin::Unavailable,
                    confidence: 0.0,
                    matched_lines: 0,
                    retimed_doc: None,
                    note: Some(format!("AI Sync failed: {err}")),
                }
            }
        }
    }
}

/// Strips noisy YouTube tags (`(Official Music Video)`, `[Lyrics]`, etc.) while keeping meaningful
/// edition markers like `(Remix)`, `(Acoustic)`, `(Live)`, `(Slowed)`, `(Sped Up)`.
pub fn clean_query_title(raw: &str) -> String {
    let mut s = strip_bracketed_noise(raw, '(', ')');
    s = strip_bracketed_noise(&s, '[', ']');

    for sep in [" - ", " | "] {
        if let Some(idx) = s.rfind(sep) {
            let tail = s[idx + sep.len()..]
                .trim()
                .to_ascii_lowercase()
                .replace(['-', '_'], " ");
            let compact_tail: String = tail.split_whitespace().collect::<Vec<_>>().join(" ");
            if compact_tail.starts_with("official")
                || matches!(
                    compact_tail.as_str(),
                    "lyrics" | "lyric video" | "music video" | "audio"
                )
            {
                s.truncate(idx);
            }
        }
    }

    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        raw.trim().to_string()
    } else {
        collapsed
    }
}

/// Strips YouTube's auto-generated `" - Topic"` channel suffix from artist names.
pub fn clean_query_artist(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 8 && trimmed[trimmed.len() - 8..].eq_ignore_ascii_case(" - topic") {
        trimmed[..trimmed.len() - 8].trim().to_string()
    } else {
        trimmed.to_string()
    }
}

fn strip_bracketed_noise(input: &str, open: char, close: char) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == open {
            let after_open = idx + ch.len_utf8();
            if let Some(rel_end) = input[after_open..].find(close) {
                let inner = &input[after_open..after_open + rel_end];
                if !inner.contains(open) && is_noise_tag(inner) {
                    let skip_until = after_open + rel_end + close.len_utf8();
                    while let Some(&(next_i, _)) = chars.peek() {
                        if next_i < skip_until {
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    out.push(' ');
                    continue;
                }
            }
        }
        out.push(ch);
    }
    out
}

fn is_noise_tag(inner: &str) -> bool {
    let norm = inner
        .trim()
        .to_ascii_lowercase()
        .replace(['-', '_'], " ");
    let compact: String = norm.split_whitespace().collect::<Vec<_>>().join(" ");
    matches!(
        compact.as_str(),
        "official"
            | "official video"
            | "official music video"
            | "official audio"
            | "official lyric video"
            | "official lyrics"
            | "official visualizer"
            | "official visualiser"
            | "official mv"
            | "official m/v"
            | "music video"
            | "lyric video"
            | "lyrics video"
            | "lyrics"
            | "lyric"
            | "audio"
            | "visualizer"
            | "visualiser"
            | "mv"
            | "m/v"
            | "hd"
            | "4k"
            | "hq"
            | "topic"
    ) || compact.starts_with("official ")
}

fn duration_diff_secs(track_dur: Option<u64>, candidate_dur: Option<f64>) -> Option<f64> {
    match (track_dur, candidate_dur.filter(|d| d.is_finite() && *d > 0.0)) {
        (Some(t), Some(c)) if t > 0 => Some((t as f64 - c).abs()),
        _ => None,
    }
}

fn extract_kpoe_duration_secs(val: &Value) -> Option<f64> {
    let raw = val
        .pointer("/metadata/duration")
        .or_else(|| val.pointer("/metadata/songDuration"))
        .or_else(|| val.get("duration"))
        .and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
        })?;
    if !raw.is_finite() || raw <= 0.0 {
        return None;
    }
    Some(if raw > 1000.0 { raw / 1000.0 } else { raw })
}

fn select_best_lrclib_candidate(
    items: Vec<LrclibResponse>,
    clean_title: &str,
    clean_artist: &str,
    target_duration_secs: Option<u64>,
) -> Option<(LyricsDocument, Option<f64>)> {
    let title_lower = clean_title.trim().to_ascii_lowercase();
    let artist_lower = clean_artist.trim().to_ascii_lowercase();
    let title_tokens: Vec<&str> = title_lower.split_whitespace().collect();
    let artist_tokens: Vec<&str> = artist_lower.split_whitespace().collect();

    let mut best: Option<(i64, LyricsDocument, Option<f64>)> = None;
    for item in items {
        let item_title = item.track_name.clone().unwrap_or_default();
        let item_artist = item.artist_name.clone().unwrap_or_default();
        let item_dur = item.duration;
        let Some(doc) = lrclib_item_to_doc(item) else {
            continue;
        };

        let mut score: i64 = if doc.sync_level != SyncLevel::Plain {
            10_000
        } else {
            0
        };

        if let Some(diff) = duration_diff_secs(target_duration_secs, item_dur) {
            if diff <= 2.0 {
                score += 5_000;
            } else if diff <= 5.0 {
                score += 3_500;
            } else if diff <= 8.0 {
                score += 1_500;
            } else if diff <= 12.0 {
                score -= 500;
            } else {
                score -= 8_000 + ((diff - 12.0) * 100.0) as i64;
            }
        }

        let it_lower = item_title.trim().to_ascii_lowercase();
        if !title_lower.is_empty() && !it_lower.is_empty() {
            if it_lower == title_lower {
                score += 2_000;
            } else if it_lower.contains(&title_lower) || title_lower.contains(&it_lower) {
                score += 1_000;
            } else {
                let hits = title_tokens
                    .iter()
                    .filter(|tok| !tok.is_empty() && it_lower.contains(**tok))
                    .count() as i64;
                score += hits * 250;
            }
        }

        let ia_lower = item_artist.trim().to_ascii_lowercase();
        if !artist_lower.is_empty() && !ia_lower.is_empty() {
            if ia_lower == artist_lower {
                score += 1_500;
            } else if ia_lower.contains(&artist_lower) || artist_lower.contains(&ia_lower) {
                score += 800;
            } else {
                let hits = artist_tokens
                    .iter()
                    .filter(|tok| !tok.is_empty() && ia_lower.contains(**tok))
                    .count() as i64;
                score += hits * 200;
            }
        }

        let take = best.as_ref().map(|(s, _, _)| score > *s).unwrap_or(true);
        if take {
            best = Some((score, doc, item_dur));
        }
    }

    best.map(|(_, doc, dur)| (doc, dur))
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

    #[test]
    fn cleans_youtube_title_and_artist_noise() {
        assert_eq!(
            clean_query_title("Blinding Lights (Official Music Video) [4K]"),
            "Blinding Lights"
        );
        assert_eq!(
            clean_query_title("As It Was (Official Audio) (Remix)"),
            "As It Was (Remix)"
        );
        assert_eq!(
            clean_query_title("Nights - Acoustic (Live) - Official Lyric Video"),
            "Nights - Acoustic (Live)"
        );
        assert_eq!(clean_query_title("After Hours [M/V]"), "After Hours");
        assert_eq!(clean_query_artist("The Weeknd - Topic"), "The Weeknd");
        assert_eq!(clean_query_artist("Frank Ocean"), "Frank Ocean");
    }

    #[test]
    fn lrclib_picks_closest_duration_synced_candidate() {
        let candidates = vec![
            // MV version with long intro (230s vs target 199s) listed first
            LrclibResponse {
                track_name: Some("Stop The Wedding!".into()),
                artist_name: Some("Ashe".into()),
                duration: Some(230.0),
                synced_lyrics: Some("[00:35.00] MV intro late line".into()),
                plain_lyrics: None,
            },
            // Plain lyrics with exact duration should lose to duration-matched synced lyrics
            LrclibResponse {
                track_name: Some("Stop The Wedding!".into()),
                artist_name: Some("Ashe".into()),
                duration: Some(199.0),
                synced_lyrics: None,
                plain_lyrics: Some("Exact plain lyrics".into()),
            },
            // Album version matching duration (200s vs 199s) with synced lyrics
            LrclibResponse {
                track_name: Some("Stop The Wedding!".into()),
                artist_name: Some("Ashe".into()),
                duration: Some(200.0),
                synced_lyrics: Some("[00:05.00] Exact album line".into()),
                plain_lyrics: None,
            },
        ];

        let (doc, dur) =
            select_best_lrclib_candidate(candidates, "Stop The Wedding!", "Ashe", Some(199))
                .expect("expected winning candidate");
        assert_eq!(doc.sync_level, SyncLevel::Line);
        assert_eq!(doc.lines[0].text, "Exact album line");
        assert_eq!(dur, Some(200.0));
    }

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
