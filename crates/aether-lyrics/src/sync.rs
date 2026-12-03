use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use aether_ytm::YtmLyricsLine;
use anyhow::Context;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::model::{LyricsDocument, SyncLevel};

/// Audio source descriptor used for optional center-channel vocal DSP alignment.
#[derive(Debug, Clone)]
pub enum AudioSyncSource {
    LocalFile(PathBuf),
    RemoteUrl { url: String, user_agent: String },
}

/// Source that determined an automatic lyrics sync offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoSyncOrigin {
    YtmReference,
    VocalAudio,
    AlreadyAligned,
}

/// Outcome of automatic audio-to-lyrics alignment (`offset_ms = lyric_ms - audio_ms`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoSyncResult {
    pub offset_ms: i64,
    pub origin: AutoSyncOrigin,
    pub confidence: f32,
}

/// Stage 1: Aligns external synced lyrics against YouTube Music's `video_id`-locked timed lines.
pub fn align_with_ytm_reference(
    doc: &LyricsDocument,
    ytm_lines: &[YtmLyricsLine],
) -> Option<AutoSyncResult> {
    if doc.sync_level == SyncLevel::Plain || doc.lines.len() < 4 || ytm_lines.len() < 4 {
        return None;
    }

    let norm_ytm: Vec<(u64, String)> = ytm_lines
        .iter()
        .map(|l| (l.start_ms, normalize_lyric_text(&l.text)))
        .filter(|(_, t)| !t.is_empty())
        .collect();
    if norm_ytm.len() < 4 {
        return None;
    }

    let mut deltas: Vec<i64> = Vec::new();
    for line in &doc.lines {
        let lt = normalize_lyric_text(&line.text);
        if lt.len() < 3 {
            continue;
        }
        let mut best_match: Option<(f32, i64)> = None;
        for (yt_ms, yt_text) in &norm_ytm {
            let delta = line.start_ms as i64 - *yt_ms as i64;
            if delta.abs() > 15_000 {
                continue;
            }
            let sim = text_similarity(&lt, yt_text);
            if sim < 0.72 {
                continue;
            }
            let take = match best_match {
                None => true,
                Some((best_sim, best_delta)) => {
                    sim > best_sim + 0.01
                        || ((sim - best_sim).abs() <= 0.01 && delta.abs() < best_delta.abs())
                }
            };
            if take {
                best_match = Some((sim, delta));
            }
        }
        if let Some((_, delta)) = best_match {
            deltas.push(delta);
        }
    }

    if deltas.len() < 4 {
        return None;
    }

    // Consensus cluster: maximize inliers within +/-350ms, tie-breaking toward smaller |median|.
    let mut best_cluster: Option<(usize, i64, Vec<i64>)> = None;
    for &center in &deltas {
        let mut inliers: Vec<i64> = deltas
            .iter()
            .copied()
            .filter(|&d| (d - center).abs() <= 350)
            .collect();
        inliers.sort_unstable();
        if inliers.is_empty() {
            continue;
        }
        let median = inliers[inliers.len() / 2];
        let take = match &best_cluster {
            None => true,
            Some((cnt, best_med, _)) => {
                inliers.len() > *cnt || (inliers.len() == *cnt && median.abs() < best_med.abs())
            }
        };
        if take {
            best_cluster = Some((inliers.len(), median, inliers));
        }
    }

    let (count, median, inliers) = best_cluster?;
    if count < 4 || count * 2 < deltas.len() {
        return None;
    }

    let mut abs_devs: Vec<i64> = inliers.iter().map(|&d| (d - median).abs()).collect();
    abs_devs.sort_unstable();
    let mad = abs_devs[abs_devs.len() / 2];
    if mad > 250 {
        return None;
    }

    let rounded = ((median as f64 / 50.0).round() as i64 * 50).clamp(-15_000, 15_000);
    if rounded.abs() < 150 {
        return Some(AutoSyncResult {
            offset_ms: 0,
            origin: AutoSyncOrigin::AlreadyAligned,
            confidence: 0.95,
        });
    }

    let ratio = count as f32 / deltas.len() as f32;
    Some(AutoSyncResult {
        offset_ms: rounded,
        origin: AutoSyncOrigin::YtmReference,
        confidence: ratio.clamp(0.6, 0.99),
    })
}

/// Stage 2a: Streams 8 kHz stereo PCM through `ffmpeg` bandpass (280-3400 Hz) and computes a compact
/// 50 ms-hop center-channel vocal energy envelope in streaming chunks without buffering raw PCM.
pub async fn extract_vocal_envelope_ffmpeg(source: &AudioSyncSource) -> anyhow::Result<Vec<f32>> {
    const FRAME_SAMPLES: usize = 400; // 50 ms at 8000 Hz
    const FRAME_BYTES: usize = FRAME_SAMPLES * 2 * std::mem::size_of::<f32>(); // 3200 bytes

    let mut cmd = Command::new("ffmpeg");
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .args(["-nostdin", "-v", "error"]);

    match source {
        AudioSyncSource::LocalFile(path) => {
            cmd.args(["-t", "180", "-i"]).arg(path);
        }
        AudioSyncSource::RemoteUrl { url, user_agent } => {
            cmd.args(["-user_agent", user_agent, "-reconnect", "1", "-reconnect_streamed", "1", "-t", "90", "-i", url]);
        }
    }

    cmd.args([
        "-vn",
        "-sn",
        "-dn",
        "-af",
        "highpass=f=280,lowpass=f=3400",
        "-ar",
        "8000",
        "-ac",
        "2",
        "-f",
        "f32le",
        "pipe:1",
    ]);

    let mut child = cmd.spawn().context("failed to spawn ffmpeg for vocal envelope extraction")?;
    let mut stdout = child
        .stdout
        .take()
        .context("ffmpeg stdout pipe unavailable")?;

    let mut envelope = Vec::with_capacity(3600);
    let mut ring = Vec::with_capacity(8192);
    let mut read_buf = [0u8; 4096];

    let read_result = tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let n = stdout.read(&mut read_buf).await?;
            if n == 0 {
                break;
            }
            ring.extend_from_slice(&read_buf[..n]);
            while ring.len() >= FRAME_BYTES {
                let mut mid_sq = 0.0f64;
                let mut side_sq = 0.0f64;
                for pair in ring[..FRAME_BYTES].chunks_exact(8) {
                    let l = f32::from_le_bytes([pair[0], pair[1], pair[2], pair[3]]) as f64;
                    let r = f32::from_le_bytes([pair[4], pair[5], pair[6], pair[7]]) as f64;
                    let mid = 0.5 * (l + r);
                    let side = 0.5 * (l - r);
                    mid_sq += mid * mid;
                    side_sq += side * side;
                }
                ring.drain(..FRAME_BYTES);
                let mid_rms = (mid_sq / FRAME_SAMPLES as f64).sqrt();
                let side_rms = (side_sq / FRAME_SAMPLES as f64).sqrt();
                let vocal = (mid_rms - 0.55 * side_rms).max(0.0);
                envelope.push((1.0 + 40.0 * vocal).ln() as f32);
            }
        }
        Ok::<(), std::io::Error>(())
    })
    .await;

    match read_result {
        Ok(Ok(())) => {
            let status = child.wait().await?;
            if !status.success() && envelope.len() < 100 {
                anyhow::bail!("ffmpeg exited with status {status}");
            }
        }
        Ok(Err(e)) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            if envelope.len() < 100 {
                return Err(e.into());
            }
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            if envelope.len() < 100 {
                anyhow::bail!("ffmpeg vocal envelope extraction timed out");
            }
        }
    }

    Ok(envelope)
}

/// Stage 2b: Cross-correlates synced lyrics activity & onset curves against a vocal energy envelope.
pub fn align_lyrics_to_envelope(
    doc: &LyricsDocument,
    raw_envelope: &[f32],
    hop_ms: u64,
    max_lag_ms: i64,
    manual_trigger: bool,
) -> AutoSyncResult {
    let aligned_fallback = AutoSyncResult {
        offset_ms: 0,
        origin: AutoSyncOrigin::AlreadyAligned,
        confidence: 0.0,
    };
    if hop_ms == 0 || raw_envelope.len() < 100 || doc.sync_level == SyncLevel::Plain || doc.lines.len() < 3 {
        return aligned_fallback;
    }

    // Robust percentile normalization of raw vocal log-loudness envelope.
    let mut sorted = raw_envelope.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let p20 = sorted[(sorted.len() * 20 / 100).min(sorted.len() - 1)];
    let p90 = sorted[(sorted.len() * 90 / 100).min(sorted.len() - 1)];
    let span = p90 - p20;
    if !span.is_finite() || span < 1e-4 {
        return aligned_fallback;
    }

    let norm: Vec<f32> = raw_envelope
        .iter()
        .map(|&v| ((v - p20) / span).clamp(0.0, 1.2))
        .collect();

    // 3-tap smoothing [0.25, 0.5, 0.25] -> vocal activity
    let n_env = norm.len();
    let mut activity = Vec::with_capacity(n_env);
    for i in 0..n_env {
        let prev = if i > 0 { norm[i - 1] } else { norm[i] };
        let next = if i + 1 < n_env { norm[i + 1] } else { norm[i] };
        activity.push(0.25 * prev + 0.5 * norm[i] + 0.25 * next);
    }

    // Positive onset flux relative to trailing 200ms baseline (4 frames at 50ms)
    let mut onset = Vec::with_capacity(n_env);
    for i in 0..n_env {
        let start = i.saturating_sub(4);
        let baseline = if i > start {
            activity[start..i].iter().sum::<f32>() / (i - start) as f32
        } else {
            activity[i]
        };
        onset.push((activity[i] - baseline).max(0.0));
    }

    let max_lag_frames = (max_lag_ms.abs() / hop_ms as i64) as isize;
    let last_lyric_end_ms = doc
        .lines
        .iter()
        .map(|l| l.end_ms.max(l.start_ms + 300))
        .max()
        .unwrap_or(0);
    let last_lyric_frame = (last_lyric_end_ms / hop_ms) as usize;
    let lyric_len = n_env
        .max(last_lyric_frame)
        .saturating_add(max_lag_frames as usize + 16);

    let mut l_act = vec![0.0f32; lyric_len];
    let mut l_ons = vec![0.0f32; lyric_len];

    // Pre-first-line intro silence penalty (-0.8)
    let first_start_f = (doc.lines[0].start_ms / hop_ms) as usize;
    for slot in l_act.iter_mut().take(first_start_f.saturating_sub(2).min(lyric_len)) {
        *slot = -0.8;
    }

    for (idx, line) in doc.lines.iter().enumerate() {
        let line_start_f = (line.start_ms / hop_ms) as usize;
        if line.words.is_empty() {
            let line_end_f = (line.end_ms.max(line.start_ms + 250) / hop_ms) as usize;
            for f in line_start_f..=line_end_f.min(lyric_len - 1) {
                l_act[f] = 1.0;
            }
        } else {
            for w in &line.words {
                let ws = (w.start_ms / hop_ms) as usize;
                let we = (w.end_ms.max(w.start_ms + 80) / hop_ms) as usize;
                for f in ws..=we.min(lyric_len - 1) {
                    l_act[f] = 1.0;
                }
            }
        }

        let gap_ms = if idx == 0 {
            line.start_ms
        } else {
            line.start_ms.saturating_sub(doc.lines[idx - 1].end_ms)
        };
        if idx > 0 && gap_ms >= 900 {
            let prev_end_f = (doc.lines[idx - 1].end_ms / hop_ms) as usize;
            let gap_start = (prev_end_f + 2).min(lyric_len);
            let gap_end = line_start_f.saturating_sub(2).min(lyric_len);
            for slot in &mut l_act[gap_start..gap_end] {
                *slot = -0.8;
            }
        }

        let weight = if idx == 0 && line.start_ms >= 1500 {
            3.0
        } else if gap_ms >= 1500 {
            2.2
        } else if gap_ms >= 500 {
            1.2
        } else {
            0.6
        };

        for d in -3isize..=3 {
            let pos = line_start_f as isize + d;
            if pos >= 0 && (pos as usize) < lyric_len {
                let gauss = (-0.5 * (d as f32 / 1.4).powi(2)).exp();
                l_ons[pos as usize] += weight * gauss;
            }
        }
    }

    let mut scores: Vec<(isize, f32)> = Vec::with_capacity((2 * max_lag_frames + 1) as usize);
    let mut best: Option<(isize, f32)> = None;
    let mut score_at_zero = 0.0f32;

    for lag in -max_lag_frames..=max_lag_frames {
        let k_start = (-lag).max(0) as usize;
        let max_by_last_lyric = (last_lyric_frame as isize + 60 - lag).max(0) as usize;
        let max_by_lyric_buf = lyric_len.saturating_sub(lag.max(0) as usize);
        let k_end = n_env.min(max_by_last_lyric).min(max_by_lyric_buf);
        if k_end.saturating_sub(k_start) < 80 {
            continue;
        }
        let l_start = (k_start as isize + lag) as usize;
        let l_end = (k_end as isize + lag) as usize;

        let corr_a = pearson_corr(&activity[k_start..k_end], &l_act[l_start..l_end]);
        let corr_o = pearson_corr(&onset[k_start..k_end], &l_ons[l_start..l_end]);
        let score = 0.55 * corr_a + 0.45 * corr_o;

        if lag == 0 {
            score_at_zero = score;
        }
        if best.map(|(_, bs)| score > bs).unwrap_or(true) {
            best = Some((lag, score));
        }
        scores.push((lag, score));
    }

    let Some((best_lag, best_score)) = best else {
        return aligned_fallback;
    };

    let excl_frames = (500 / hop_ms as isize).max(1);
    let bg_scores: Vec<f32> = scores
        .iter()
        .filter(|&&(lag, _)| (lag - best_lag).abs() > excl_frames)
        .map(|&(_, s)| s)
        .collect();
    if bg_scores.is_empty() {
        return aligned_fallback;
    }

    let bg_mean = bg_scores.iter().sum::<f32>() / bg_scores.len() as f32;
    let bg_var = bg_scores
        .iter()
        .map(|&s| (s - bg_mean).powi(2))
        .sum::<f32>()
        / bg_scores.len() as f32;
    let bg_std = bg_var.sqrt().max(1e-4);
    let z = (best_score - bg_mean) / bg_std;
    let gain_over_zero = best_score - score_at_zero;

    let best_offset_ms = best_lag as i64 * hop_ms as i64;
    let accepted = if manual_trigger {
        best_offset_ms.abs() >= 100
            && best_score >= 0.10
            && z >= 1.8
            && gain_over_zero >= 0.02
    } else {
        best_offset_ms.abs() >= 150
            && best_score >= 0.14
            && z >= 2.2
            && gain_over_zero >= 0.035
    };

    if accepted {
        AutoSyncResult {
            offset_ms: best_offset_ms,
            origin: AutoSyncOrigin::VocalAudio,
            confidence: (z / 6.0).clamp(0.5, 0.99),
        }
    } else {
        AutoSyncResult {
            offset_ms: 0,
            origin: AutoSyncOrigin::AlreadyAligned,
            confidence: score_at_zero.clamp(0.0, 1.0),
        }
    }
}

fn pearson_corr(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    if n < 2 {
        return 0.0;
    }
    let nf = n as f64;
    let mean_a = a[..n].iter().map(|&v| v as f64).sum::<f64>() / nf;
    let mean_b = b[..n].iter().map(|&v| v as f64).sum::<f64>() / nf;
    let mut num = 0.0f64;
    let mut den_a = 0.0f64;
    let mut den_b = 0.0f64;
    for i in 0..n {
        let da = a[i] as f64 - mean_a;
        let db = b[i] as f64 - mean_b;
        num += da * db;
        den_a += da * da;
        den_b += db * db;
    }
    let denom = (den_a * den_b).sqrt();
    if denom < 1e-9 || !denom.is_finite() {
        0.0
    } else {
        (num / denom) as f32
    }
}

fn normalize_lyric_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

fn text_similarity(a: &str, b: &str) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    if a.contains(b) || b.contains(a) {
        let min_len = a.chars().count().min(b.chars().count());
        let max_len = a.chars().count().max(b.chars().count()).max(1);
        if min_len >= 6 && (min_len as f32 / max_len as f32) >= 0.65 {
            return 0.90;
        }
    }
    let wa: HashSet<&str> = a.split_whitespace().collect();
    let wb: HashSet<&str> = b.split_whitespace().collect();
    if wa.len() >= 2 && wb.len() >= 2 {
        let inter = wa.intersection(&wb).count() as f32;
        let union = wa.union(&wb).count().max(1) as f32;
        return inter / union;
    }
    let ca: Vec<char> = a.chars().filter(|c| !c.is_whitespace()).collect();
    let cb: Vec<char> = b.chars().filter(|c| !c.is_whitespace()).collect();
    if ca.len() < 2 || cb.len() < 2 {
        return 0.0;
    }
    let ba: HashSet<(char, char)> = ca.windows(2).map(|w| (w[0], w[1])).collect();
    let bb: HashSet<(char, char)> = cb.windows(2).map(|w| (w[0], w[1])).collect();
    let inter = ba.intersection(&bb).count() as f32;
    let union = ba.union(&bb).count().max(1) as f32;
    inter / union
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::LyricLine;

    fn mk_doc(spans: &[(u64, u64, &str)]) -> LyricsDocument {
        LyricsDocument {
            sync_level: SyncLevel::Line,
            provider: "Apple Music".to_string(),
            lines: spans
                .iter()
                .map(|&(s, e, t)| LyricLine {
                    start_ms: s,
                    end_ms: e,
                    text: t.to_string(),
                    romanized: None,
                    is_background: false,
                    words: Vec::new(),
                })
                .collect(),
        }
    }

    fn mk_ytm(spans: &[(u64, u64, &str)]) -> Vec<YtmLyricsLine> {
        spans
            .iter()
            .map(|&(s, e, t)| YtmLyricsLine {
                start_ms: s,
                end_ms: e,
                text: t.to_string(),
            })
            .collect()
    }

    #[test]
    fn ytm_reference_alignment_computes_robust_median_offset() {
        let ytm = mk_ytm(&[
            (10_000, 14_000, "Neon lights across the bay"),
            (15_000, 19_000, "Echoes fading into gray"),
            (20_000, 24_000, "Running fast we lose control"),
            (25_000, 29_000, "Midnight fire inside my soul"),
            (40_000, 44_000, "Neon lights across the bay"),
            (45_000, 49_000, "Hold me close until the dawn"),
        ]);

        // Delayed lyrics (+1850 ms late relative to YTM reference) with one outlier chorus line
        let doc_late = mk_doc(&[
            (11_850, 15_850, "Neon lights across the bay!"),
            (16_850, 20_850, "Echoes fading into gray"),
            (21_840, 25_840, "Running fast, we lose control"),
            (26_860, 30_860, "Midnight fire inside my soul"),
            (48_000, 52_000, "Neon lights across the bay"), // outlier shifted by chorus repeat
            (46_850, 50_850, "Hold me close until the dawn"),
        ]);

        let res_late = align_with_ytm_reference(&doc_late, &ytm).expect("expected YTM alignment");
        assert_eq!(res_late.origin, AutoSyncOrigin::YtmReference);
        assert_eq!(res_late.offset_ms, 1850);

        // Early lyrics (-1400 ms early relative to YTM reference)
        let doc_early = mk_doc(&[
            (8_600, 12_600, "Neon lights across the bay"),
            (13_600, 17_600, "Echoes fading into gray"),
            (18_600, 22_600, "Running fast we lose control"),
            (23_600, 27_600, "Midnight fire inside my soul"),
            (43_600, 47_600, "Hold me close until the dawn"),
        ]);
        let res_early = align_with_ytm_reference(&doc_early, &ytm).expect("expected early alignment");
        assert_eq!(res_early.origin, AutoSyncOrigin::YtmReference);
        assert_eq!(res_early.offset_ms, -1400);
    }

    #[test]
    fn acoustic_envelope_alignment_detects_delayed_and_early_lyrics() {
        // Synthetic 90s vocal track @ 50ms hop (1800 frames) with distinct vocal phrases & gaps
        let hop_ms = 50u64;
        let audio_phrases: &[(u64, u64)] = &[
            (6_000, 9_500),
            (10_200, 13_800),
            (16_500, 20_000),
            (20_800, 24_500),
            (29_000, 33_500),
            (35_200, 39_000),
            (42_000, 46_000),
        ];
        let mut envelope = vec![0.08f32; 1800];
        for &(s, e) in audio_phrases {
            let sf = (s / hop_ms) as usize;
            let ef = (e / hop_ms) as usize;
            for f in sf..=ef.min(envelope.len() - 1) {
                envelope[f] = 0.85;
            }
        }

        // Delayed lyrics (+1350ms relative to audio phrases)
        let delayed_spans: Vec<(u64, u64, &str)> = audio_phrases
            .iter()
            .map(|&(s, e)| (s + 1350, e + 1350, "Vocal line"))
            .collect();
        let doc_delayed = mk_doc(&delayed_spans);
        let res_delayed = align_lyrics_to_envelope(&doc_delayed, &envelope, hop_ms, 6_000, false);
        assert_eq!(res_delayed.origin, AutoSyncOrigin::VocalAudio);
        assert!(
            (res_delayed.offset_ms - 1350).abs() <= 100,
            "expected ~+1350ms, got {}ms",
            res_delayed.offset_ms
        );

        // Early lyrics (-950ms relative to audio phrases)
        let early_spans: Vec<(u64, u64, &str)> = audio_phrases
            .iter()
            .map(|&(s, e)| (s - 950, e - 950, "Vocal line"))
            .collect();
        let doc_early = mk_doc(&early_spans);
        let res_early = align_lyrics_to_envelope(&doc_early, &envelope, hop_ms, 6_000, false);
        assert_eq!(res_early.origin, AutoSyncOrigin::VocalAudio);
        assert!(
            (res_early.offset_ms - (-950)).abs() <= 100,
            "expected ~-950ms, got {}ms",
            res_early.offset_ms
        );
    }

    #[test]
    fn acoustic_alignment_rejects_flat_noise_without_false_shift() {
        let envelope = vec![0.42f32; 1000];
        let doc = mk_doc(&[
            (3_000, 6_000, "Line 1"),
            (7_000, 10_000, "Line 2"),
            (12_000, 15_000, "Line 3"),
            (18_000, 21_000, "Line 4"),
        ]);
        let res = align_lyrics_to_envelope(&doc, &envelope, 50, 6_000, false);
        assert_eq!(res.origin, AutoSyncOrigin::AlreadyAligned);
        assert_eq!(res.offset_ms, 0);
    }

    #[tokio::test]
    async fn ffmpeg_pipeline_decodes_synthetic_wav_and_aligns() {
        if std::process::Command::new("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_err()
        {
            return;
        }

        // Write a tiny 20s 8kHz stereo PCM WAV with center-panned 600 Hz vocal tone bursts.
        let sample_rate = 8000u32;
        let total_samples = (sample_rate * 20) as usize;
        let bursts_ms: &[(u64, u64)] = &[(3_500, 6_500), (8_000, 11_000), (12_500, 15_500)];

        let mut wav = Vec::with_capacity(44 + total_samples * 4);
        let data_bytes = (total_samples * 4) as u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes()); // Stereo
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());

        for i in 0..total_samples {
            let ms = (i as u64 * 1000) / sample_rate as u64;
            let active = bursts_ms.iter().any(|&(s, e)| ms >= s && ms <= e);
            let t = i as f32 / sample_rate as f32;
            let vocal = if active {
                0.35 * (2.0 * std::f32::consts::PI * 600.0 * t).sin()
            } else {
                0.0
            };
            // Quiet opposite-phase 140 Hz side-channel hum below speech band
            let side = 0.04 * (2.0 * std::f32::consts::PI * 140.0 * t).sin();
            let l = ((vocal + side).clamp(-0.99, 0.99) * 32767.0) as i16;
            let r = ((vocal - side).clamp(-0.99, 0.99) * 32767.0) as i16;
            wav.extend_from_slice(&l.to_le_bytes());
            wav.extend_from_slice(&r.to_le_bytes());
        }

        let tmp_wav = std::env::temp_dir().join(format!("aether_sync_test_{}.wav", std::process::id()));
        std::fs::write(&tmp_wav, &wav).expect("write temp wav");

        let env_res = extract_vocal_envelope_ffmpeg(&AudioSyncSource::LocalFile(tmp_wav.clone())).await;
        let _ = std::fs::remove_file(&tmp_wav);

        let envelope = env_res.expect("ffmpeg extract_vocal_envelope_ffmpeg");
        let lyric_spans: Vec<(u64, u64, &str)> = bursts_ms
            .iter()
            .map(|&(s, e)| (s + 1200, e + 1200, "Synthetic vocal burst"))
            .collect();
        let doc = mk_doc(&lyric_spans);
        let aligned = align_lyrics_to_envelope(&doc, &envelope, 50, 6_000, false);
        assert_eq!(aligned.origin, AutoSyncOrigin::VocalAudio);
        assert!(
            (aligned.offset_ms - 1200).abs() <= 150,
            "expected ~+1200ms from ffmpeg WAV, got {}ms",
            aligned.offset_ms
        );
    }
}
