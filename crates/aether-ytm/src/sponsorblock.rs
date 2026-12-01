use std::time::Duration;

use aether_core::SponsorSegment;
use anyhow::Result;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct ApiSegment {
    category: String,
    segment: [f64; 2],
}

/// Fetches SponsorBlock segments for music tracks (`music_offtopic`, `sponsor`, `intro`, `outro`, `selfpromo`).
/// Returns an empty vector cleanly on 404 (no segments submitted).
pub async fn fetch_sponsor_segments(
    http: &reqwest::Client,
    video_id: &str,
) -> Result<Vec<SponsorSegment>> {
    let url = format!(
        "https://sponsor.ajay.app/api/skipSegments?videoID={video_id}&categories=[\"music_offtopic\",\"sponsor\",\"intro\",\"outro\",\"selfpromo\"]"
    );

    let resp = http
        .get(url)
        .timeout(Duration::from_millis(2500))
        .send()
        .await?;

    if resp.status().as_u16() == 404 {
        return Ok(Vec::new());
    }
    if !resp.status().is_success() {
        anyhow::bail!("SponsorBlock returned HTTP {}", resp.status());
    }

    let raw: Vec<ApiSegment> = resp.json().await?;
    let mut out: Vec<SponsorSegment> = raw
        .into_iter()
        .filter(|s| s.segment[1] > s.segment[0])
        .map(|s| SponsorSegment {
            category: s.category,
            start_secs: s.segment[0],
            end_secs: s.segment[1],
        })
        .collect();
    out.sort_by(|a, b| {
        a.start_secs
            .partial_cmp(&b.start_secs)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(out)
}
