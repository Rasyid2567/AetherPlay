use anyhow::{Context, Result};
use serde_json::{json, Value};

use crate::auth::{percent_encode, random_url_token};
use crate::client::{YtmClient, PROFILE_WEB_REMIX};

/// Per-playback YouTube Music telemetry session used to record play History and Recap watchtime.
#[derive(Debug, Clone)]
pub struct PlaybackTrackingSession {
    pub video_id: String,
    pub cpn: String,
    pub playback_url: String,
    pub watchtime_url: Option<String>,
    pub length_secs: Option<f64>,
}

/// Generates a 16-character URL-safe Client Playback Nonce (`cpn`) matching YouTube's CPNA alphabet.
pub fn generate_cpn() -> String {
    let token = random_url_token(12);
    token.chars().take(16).collect()
}

/// Appends query string cleanly onto `base_url` (handling `?` vs `&`).
fn append_query(base_url: &str, query: &str) -> String {
    let sep = if base_url.contains('?') { '&' } else { '?' };
    format!("{base_url}{sep}{query}")
}

/// Builds the initial `videostatsPlaybackUrl` (`s.youtube.com/api/stats/playback`) ping URL.
pub fn build_playback_ping_url(
    base_url: &str,
    cpn: &str,
    cmt_secs: f64,
    volume_pct: u8,
    muted: bool,
) -> String {
    let cmt = cmt_secs.max(0.0);
    let vol = volume_pct.min(100);
    let m = u8::from(muted);
    let q = format!(
        "ver=2&c={}&cver={}&cpn={}&cmt={cmt:.3}&state=playing&muted={m}&volume={vol}",
        PROFILE_WEB_REMIX.name,
        percent_encode(PROFILE_WEB_REMIX.version),
        percent_encode(cpn),
    );
    append_query(base_url, &q)
}

/// Builds a `videostatsWatchtimeUrl` (`s.youtube.com/api/stats/watchtime`) segment URL for Recap/History.
#[allow(clippy::too_many_arguments)]
pub fn build_watchtime_ping_url(
    base_url: &str,
    cpn: &str,
    st_secs: f64,
    et_secs: f64,
    cmt_secs: f64,
    rt_secs: f64,
    length_secs: Option<f64>,
    playing: bool,
    is_final: bool,
    volume_pct: u8,
    muted: bool,
) -> String {
    let st = st_secs.max(0.0);
    let et = et_secs.max(st);
    let cmt = cmt_secs.max(0.0);
    let rt = rt_secs.max(0.0);
    let vol = volume_pct.min(100);
    let m = u8::from(muted);
    let state = if playing { "playing" } else { "paused" };

    let mut q = format!(
        "ver=2&c={}&cver={}&cpn={}&st={st:.3}&et={et:.3}&cmt={cmt:.3}&rt={rt:.3}&state={state}&muted={m}&volume={vol}",
        PROFILE_WEB_REMIX.name,
        percent_encode(PROFILE_WEB_REMIX.version),
        percent_encode(cpn),
    );

    if let Some(len) = length_secs.filter(|l| *l > 0.0) {
        if !base_url.contains("?len=") && !base_url.contains("&len=") {
            q.push_str(&format!("&len={len:.3}"));
        }
    }
    if is_final {
        q.push_str("&final=1");
    }

    append_query(base_url, &q)
}

impl YtmClient {
    /// Fetches authenticated `playbackTracking` endpoints (`videostatsPlaybackUrl` + `videostatsWatchtimeUrl`)
    /// for `video_id` so local/remote plays count toward YouTube Music History & Recap.
    pub async fn fetch_playback_tracking(
        &self,
        video_id: &str,
    ) -> Result<Option<PlaybackTrackingSession>> {
        if !self.is_authenticated() {
            return Ok(None);
        }

        let resp = self
            .post_innertube(
                "player",
                &PROFILE_WEB_REMIX,
                json!({
                    "videoId": video_id,
                    "racyCheckOk": true,
                    "contentCheckOk": true,
                }),
            )
            .await?;

        let Some(playback_url) = resp
            .pointer("/playbackTracking/videostatsPlaybackUrl/baseUrl")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
        else {
            return Ok(None);
        };

        let watchtime_url = resp
            .pointer("/playbackTracking/videostatsWatchtimeUrl/baseUrl")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let length_secs = resp
            .pointer("/videoDetails/lengthSeconds")
            .and_then(|v| {
                v.as_str()
                    .and_then(|s| s.parse::<f64>().ok())
                    .or_else(|| v.as_f64())
            })
            .filter(|l| *l > 0.0);

        Ok(Some(PlaybackTrackingSession {
            video_id: video_id.to_string(),
            cpn: generate_cpn(),
            playback_url,
            watchtime_url,
            length_secs,
        }))
    }

    /// Sends the initial playback milestone ping (`videostatsPlaybackUrl`).
    pub async fn report_playback_start(
        &self,
        session: &PlaybackTrackingSession,
        cmt_secs: f64,
        volume_pct: u8,
        muted: bool,
    ) -> Result<u16> {
        let url = build_playback_ping_url(
            &session.playback_url,
            &session.cpn,
            cmt_secs,
            volume_pct,
            muted,
        );
        self.get_with_ytm_auth(&url)
            .await
            .context("report_playback_start failed")
    }

    /// Sends a watchtime segment ping (`videostatsWatchtimeUrl`) so listening time accrues in YTM Recap.
    #[allow(clippy::too_many_arguments)]
    pub async fn report_watchtime(
        &self,
        session: &PlaybackTrackingSession,
        st_secs: f64,
        et_secs: f64,
        cmt_secs: f64,
        rt_secs: f64,
        playing: bool,
        is_final: bool,
        volume_pct: u8,
        muted: bool,
    ) -> Result<u16> {
        let Some(base) = session.watchtime_url.as_deref() else {
            return Ok(204);
        };
        let url = build_watchtime_ping_url(
            base,
            &session.cpn,
            st_secs,
            et_secs,
            cmt_secs,
            rt_secs,
            session.length_secs,
            playing,
            is_final,
            volume_pct,
            muted,
        );
        self.get_with_ytm_auth(&url)
            .await
            .context("report_watchtime failed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_16_char_cpn_and_builds_playback_and_watchtime_urls() {
        let cpn = generate_cpn();
        assert_eq!(cpn.len(), 16);
        assert!(cpn
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));

        let pb_base = "https://s.youtube.com/api/stats/playback?docid=abc123&len=214";
        let pb_url = build_playback_ping_url(pb_base, &cpn, 2.5, 85, false);
        assert!(pb_url.contains("docid=abc123"));
        assert!(pb_url.contains("&ver=2"));
        assert!(pb_url.contains("&c=WEB_REMIX"));
        assert!(pb_url.contains(&format!("&cpn={cpn}")));
        assert!(pb_url.contains("&cmt=2.500"));
        assert!(pb_url.contains("&volume=85&") || pb_url.ends_with("&volume=85"));
        assert!(pb_url.contains("&muted=0"));

        let wt_base = "https://s.youtube.com/api/stats/watchtime?docid=abc123&len=214";
        let wt_url = build_watchtime_ping_url(
            wt_base,
            &cpn,
            2.5,
            32.5,
            32.5,
            30.0,
            Some(214.0),
            false,
            true,
            85,
            false,
        );
        assert!(wt_url.contains("&ver=2"));
        assert!(wt_url.contains("&c=WEB_REMIX"));
        assert!(wt_url.contains("&st=2.500"));
        assert!(wt_url.contains("&et=32.500"));
        assert!(wt_url.contains("&cmt=32.500"));
        assert!(wt_url.contains("&rt=30.000"));
        assert!(wt_url.contains("&state=paused"));
        assert!(wt_url.contains("&final=1"));
        // Base URL already has len=214, so no duplicate len= parameter should be appended
        assert_eq!(wt_url.matches("len=").count(), 1);

        let wt_no_len = "https://s.youtube.com/api/stats/watchtime?docid=abc123";
        let wt_with_len = build_watchtime_ping_url(
            wt_no_len,
            &cpn,
            10.0,
            5.0, // inverted et clamps to st=10.0
            10.0,
            10.0,
            Some(214.0),
            true,
            false,
            50,
            true,
        );
        assert!(wt_with_len.contains("&st=10.000&et=10.000"));
        assert!(wt_with_len.contains("&len=214.000"));
        assert!(wt_with_len.contains("&state=playing"));
        assert!(wt_with_len.contains("&muted=1"));
        assert!(!wt_with_len.contains("final=1"));
    }
}
