use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::sync::OnceLock;

use aether_core::AudioQuality;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use tokio::process::Command;

use crate::client::{
    ClientProfile, YtmClient, PROFILE_ANDROID, PROFILE_ANDROID_MUSIC, PROFILE_ANDROID_VR,
    PROFILE_IOS, PROFILE_VISIONOS,
};

/// Resolved direct audio-only stream URL and playback metadata.
#[derive(Debug, Clone)]
pub struct ResolvedStream {
    pub url: String,
    pub mime_type: String,
    pub bitrate: u64,
    pub user_agent: String,
    pub client_used: String,
}

#[derive(Debug, Clone)]
struct AudioCandidate {
    itag: u64,
    url: String,
    mime_type: String,
    bitrate: u64,
}

fn find_ytdlp_bin() -> Option<&'static Path> {
    static BIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    BIN.get_or_init(|| {
        let mut candidates = vec![PathBuf::from("yt-dlp")];
        if let Ok(home) = std::env::var("HOME") {
            candidates.push(Path::new(&home).join(".local/bin/yt-dlp"));
        }
        candidates.push(PathBuf::from("/usr/bin/yt-dlp"));

        for bin in candidates {
            let runnable = StdCommand::new(&bin)
                .arg("--version")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if runnable {
                return Some(bin);
            }
        }
        None
    })
    .as_deref()
}

/// Checks once whether `yt-dlp` binary is installed in PATH or standard user bin paths.
pub fn is_ytdlp_available() -> bool {
    find_ytdlp_bin().is_some()
}

impl YtmClient {
    /// Resolves a verified, playable audio-only stream URL using InnerTube clients,
    /// falling back optionally to `yt-dlp` if installed.
    pub async fn resolve_audio_stream(
        &self,
        video_id: &str,
        quality: AudioQuality,
    ) -> Result<ResolvedStream> {
        let _ = self.ensure_visitor_data().await;

        let mut errors = Vec::new();
        if self.is_authenticated() && matches!(quality, AudioQuality::Auto | AudioQuality::High) {
            match self
                .try_profile_stream(video_id, quality, &PROFILE_ANDROID_MUSIC, true)
                .await
            {
                Ok(stream) if stream.bitrate >= 200_000 => return Ok(stream),
                Ok(stream) => {
                    tracing::debug!(
                        "Authenticated ANDROID_MUSIC returned {} bps (<200kbps), continuing standard waterfall",
                        stream.bitrate
                    );
                }
                Err(err) => {
                    tracing::debug!("Authenticated ANDROID_MUSIC probe failed: {err}");
                }
            }
        }

        let profiles: [&ClientProfile; 5] = [
            &PROFILE_VISIONOS,
            &PROFILE_ANDROID,
            &PROFILE_ANDROID_VR,
            &PROFILE_IOS,
            &PROFILE_ANDROID_MUSIC,
        ];

        for profile in profiles {
            match self
                .try_profile_stream(video_id, quality, profile, false)
                .await
            {
                Ok(stream) => return Ok(stream),
                Err(err) => {
                    tracing::debug!("Stream resolve failed via {}: {err}", profile.name);
                    errors.push(format!("{}: {err}", profile.name));
                }
            }
        }

        if is_ytdlp_available() {
            tracing::info!("All InnerTube profiles failed for {video_id}, trying yt-dlp fallback");
            match resolve_via_ytdlp(video_id, quality).await {
                Ok(stream) => return Ok(stream),
                Err(err) => {
                    errors.push(format!("yt-dlp: {err}"));
                }
            }
        }

        anyhow::bail!(
            "Could not resolve audio stream for {video_id} ({})",
            errors.join("; ")
        )
    }

    async fn try_profile_stream(
        &self,
        video_id: &str,
        quality: AudioQuality,
        profile: &ClientProfile,
        send_auth: bool,
    ) -> Result<ResolvedStream> {
        let body = json!({
            "videoId": video_id,
            "racyCheckOk": true,
            "contentCheckOk": true,
        });

        let resp = self
            .post_innertube_with_auth("player", profile, body, send_auth)
            .await?;
        let status = resp
            .pointer("/playabilityStatus/status")
            .and_then(Value::as_str)
            .unwrap_or("UNKNOWN");
        if status != "OK" {
            let reason = resp
                .pointer("/playabilityStatus/reason")
                .and_then(Value::as_str)
                .unwrap_or("Unplayable");
            anyhow::bail!("playability={status}: {reason}");
        }

        let adaptive = resp
            .pointer("/streamingData/adaptiveFormats")
            .and_then(Value::as_array)
            .context("Missing adaptiveFormats")?;

        let candidates = extract_audio_candidates(adaptive);
        let chosen = select_audio_candidate(&candidates, quality)
            .context("No direct audio-only adaptive format returned")?;

        // Verify the stream URL is actually readable before handing it to libmpv
        // (catches HTTP 403 PO-token traps on IOS/ANDROID_VR immediately).
        let probe = self
            .http()
            .head(&chosen.url)
            .header("User-Agent", profile.user_agent)
            .header("Connection", "close")
            .send()
            .await
            .context("Stream playability probe failed")?;
        if !probe.status().is_success() {
            anyhow::bail!("Stream URL rejected with HTTP {}", probe.status());
        }

        Ok(ResolvedStream {
            url: chosen.url.clone(),
            mime_type: chosen.mime_type.clone(),
            bitrate: chosen.bitrate,
            user_agent: profile.user_agent.to_string(),
            client_used: profile.name.to_string(),
        })
    }
}

fn extract_audio_candidates(formats: &[Value]) -> Vec<AudioCandidate> {
    formats
        .iter()
        .filter_map(|fmt| {
            let mime = fmt.get("mimeType").and_then(Value::as_str)?;
            // Strict audio-only guard: never pick muxed video/mp4 or video/webm streams.
            if !mime.starts_with("audio/") {
                return None;
            }
            let url = fmt.get("url").and_then(Value::as_str)?;
            let itag = fmt.get("itag").and_then(Value::as_u64).unwrap_or(0);
            let bitrate = fmt.get("bitrate").and_then(Value::as_u64).unwrap_or(0);
            Some(AudioCandidate {
                itag,
                url: url.to_string(),
                mime_type: mime.to_string(),
                bitrate,
            })
        })
        .collect()
}

/// Selects the best audio-only candidate matching the user's quality preference.
pub fn select_audio_candidate_from_json(
    formats: &[Value],
    quality: AudioQuality,
) -> Option<(u64, String, String, u64)> {
    let candidates = extract_audio_candidates(formats);
    let picked = select_audio_candidate(&candidates, quality)?;
    Some((
        picked.itag,
        picked.url.clone(),
        picked.mime_type.clone(),
        picked.bitrate,
    ))
}

fn select_audio_candidate<'a>(
    candidates: &'a [AudioCandidate],
    quality: AudioQuality,
) -> Option<&'a AudioCandidate> {
    if candidates.is_empty() {
        return None;
    }
    match quality {
        AudioQuality::Auto | AudioQuality::High => {
            // Prefer 256kbps AAC (itag 141) if Premium unlocked it, else Opus 251 or highest bitrate.
            candidates
                .iter()
                .max_by_key(|c| {
                    let codec_bonus = if c.itag == 141 {
                        300_000
                    } else if c.mime_type.contains("opus") || c.itag == 251 {
                        120_000
                    } else if c.mime_type.contains("mp4a") {
                        40_000
                    } else {
                        0
                    };
                    c.bitrate + codec_bonus
                })
        }
        AudioQuality::Medium => {
            let target = 128_000i64;
            candidates.iter().min_by_key(|c| {
                let diff = (c.bitrate as i64 - target).abs();
                let opus_bonus = if c.mime_type.contains("opus") { 0 } else { 15_000 };
                diff + opus_bonus
            })
        }
        AudioQuality::Low => candidates.iter().min_by_key(|c| c.bitrate),
    }
}

async fn resolve_via_ytdlp(video_id: &str, quality: AudioQuality) -> Result<ResolvedStream> {
    let bin = find_ytdlp_bin().context("yt-dlp not found")?;
    let fmt = match quality {
        AudioQuality::Low => "worstaudio[ext=webm]/worstaudio/bestaudio",
        _ => "bestaudio[ext=webm]/bestaudio/best",
    };
    let watch_url = format!("https://music.youtube.com/watch?v={video_id}");
    let output = Command::new(bin)
        .args(["-f", fmt, "--no-playlist", "--no-warnings", "-g", &watch_url])
        .output()
        .await?;

    if !output.status.success() {
        anyhow::bail!(
            "yt-dlp failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }

    let url = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if url.is_empty() {
        anyhow::bail!("yt-dlp returned empty URL");
    }

    Ok(ResolvedStream {
        url,
        mime_type: "audio/webm".to_string(),
        bitrate: 160_000,
        user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36".to_string(),
        client_used: "yt-dlp".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn filters_out_video_streams_and_picks_opus_or_low() {
        let formats = vec![
            json!({ "itag": 137, "mimeType": "video/mp4; codecs=\"avc1\"", "bitrate": 2_000_000, "url": "https://v" }),
            json!({ "itag": 249, "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 52_000, "url": "https://low" }),
            json!({ "itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 129_000, "url": "https://med" }),
            json!({ "itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 160_000, "url": "https://high" }),
        ];

        let auto = select_audio_candidate_from_json(&formats, AudioQuality::Auto).unwrap();
        assert_eq!(auto.0, 251);

        let med = select_audio_candidate_from_json(&formats, AudioQuality::Medium).unwrap();
        assert_eq!(med.0, 140);

        let low = select_audio_candidate_from_json(&formats, AudioQuality::Low).unwrap();
        assert_eq!(low.0, 249);
    }

    #[tokio::test]
    #[ignore = "live network stream verification"]
    async fn live_resolves_and_probes_playable_audio_stream() {
        let client = YtmClient::new().expect("YtmClient::new");
        let stream = client
            .resolve_audio_stream("BVR3k32x9h0", AudioQuality::Auto)
            .await
            .expect("resolve_audio_stream");

        println!(
            "Resolved via {} | mime={} | bitrate={}",
            stream.client_used, stream.mime_type, stream.bitrate
        );
        assert!(stream.mime_type.starts_with("audio/"));

        let head = client
            .http()
            .head(&stream.url)
            .header("User-Agent", &stream.user_agent)
            .header("Connection", "close")
            .send()
            .await
            .expect("HEAD stream");
        assert!(
            head.status().as_u16() == 200 || head.status().as_u16() == 206,
            "expected HTTP 200/206, got {}",
            head.status()
        );
    }
}
