use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use aether_ytm::YtmLyricsLine;

use crate::model::{LyricLine, LyricsDocument, SyncLevel};
use crate::whisper::WhisperWord;

/// Audio source descriptor used for out-of-process local Whisper alignment.
#[derive(Debug, Clone)]
pub enum AudioSyncSource {
    LocalFile(PathBuf),
    RemoteUrl { url: String, user_agent: String },
}

/// Source that determined an automatic or AI-assisted lyrics sync result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoSyncOrigin {
    YtmReference,
    WhisperOffset,
    WhisperRetimed,
    AlreadyAligned,
    Unavailable,
}

/// Outcome of automatic audio-to-lyrics alignment (`offset_ms = lyric_ms - audio_ms`).
#[derive(Debug, Clone)]
pub struct AutoSyncResult {
    pub offset_ms: i64,
    pub origin: AutoSyncOrigin,
    pub confidence: f32,
    pub matched_lines: usize,
    pub retimed_doc: Option<LyricsDocument>,
    pub note: Option<String>,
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

    let (count, median, mad) = consensus_cluster(&deltas, 350)?;
    if count < 4 || count * 2 < deltas.len() || mad > 250 {
        return None;
    }

    let rounded = ((median as f64 / 50.0).round() as i64 * 50).clamp(-15_000, 15_000);
    if rounded.abs() < 150 {
        return Some(AutoSyncResult {
            offset_ms: 0,
            origin: AutoSyncOrigin::AlreadyAligned,
            confidence: 0.95,
            matched_lines: count,
            retimed_doc: None,
            note: None,
        });
    }

    let ratio = count as f32 / deltas.len() as f32;
    Some(AutoSyncResult {
        offset_ms: rounded,
        origin: AutoSyncOrigin::YtmReference,
        confidence: ratio.clamp(0.6, 0.99),
        matched_lines: count,
        retimed_doc: None,
        note: None,
    })
}

#[derive(Debug, Clone)]
struct CleanWhisperWord {
    eff_start_ms: u64,
    end_ms: u64,
    was_stretched: bool,
    norm: String,
}

#[derive(Debug, Clone)]
struct LyricToken {
    line_idx: usize,
    word_idx_in_line: usize,
    doc_start_ms: Option<u64>,
    norm: String,
}

#[derive(Debug, Clone, Copy)]
struct LineAnchor {
    line_idx: usize,
    audio_start_ms: u64,
}

/// Stage 2: Fuzzy monotonic alignment of `faster-whisper` word timestamps against lyric lines.
/// For already-synced lyrics (`Word`, `Syllable`, `Line`), always preserves studio relative timing
/// and computes a single robust global `offset_ms` without warping individual lines.
pub fn align_lyrics_with_whisper_words(
    doc: &LyricsDocument,
    raw_words: &[WhisperWord],
) -> AutoSyncResult {
    let cw = clean_whisper_words(raw_words);
    if doc.lines.len() < 3 || cw.len() < 6 {
        return AutoSyncResult {
            offset_ms: 0,
            origin: AutoSyncOrigin::Unavailable,
            confidence: 0.0,
            matched_lines: 0,
            retimed_doc: None,
            note: Some("Insufficient vocal words detected for alignment".to_string()),
        };
    }

    let cw_slice = if cw.len() > 1600 { &cw[..1600] } else { &cw };

    // Case B1: Word/Syllable-synced lyrics -> coalesce syllables into word tokens with exact
    // studio `start_ms` and align via word-level consensus cluster.
    let has_word_spans = doc.sync_level != SyncLevel::Plain
        && doc.lines.iter().any(|l| !l.words.is_empty());
    if has_word_spans {
        let word_tokens = build_doc_word_tokens(doc, 900);
        if word_tokens.len() >= 10 {
            let matched = monotonic_word_dp(&word_tokens, cw_slice);
            let mut word_deltas: Vec<i64> = Vec::new();
            let mut matched_lines_set: HashSet<usize> = HashSet::new();
            for (tok_idx, w_idx, sim) in matched {
                let ww = &cw_slice[w_idx];
                if ww.was_stretched || sim < 0.75 {
                    continue;
                }
                let tok = &word_tokens[tok_idx];
                let Some(doc_ms) = tok.doc_start_ms else {
                    continue;
                };
                let delta = doc_ms as i64 - ww.eff_start_ms as i64;
                if delta.abs() <= 20_000 {
                    word_deltas.push(delta);
                    matched_lines_set.insert(tok.line_idx);
                }
            }

            if word_deltas.len() >= 10 && matched_lines_set.len() >= 3 {
                if let Some((inliers, median, mad)) = consensus_cluster(&word_deltas, 500) {
                    if inliers >= 8 && inliers * 2 >= word_deltas.len() && mad <= 350 {
                        let rounded =
                            ((median as f64 / 50.0).round() as i64 * 50).clamp(-20_000, 20_000);
                        let conf = (inliers as f32 / word_deltas.len() as f32).clamp(0.6, 0.99);
                        if rounded.abs() < 300 {
                            return AutoSyncResult {
                                offset_ms: 0,
                                origin: AutoSyncOrigin::AlreadyAligned,
                                confidence: conf,
                                matched_lines: matched_lines_set.len(),
                                retimed_doc: None,
                                note: None,
                            };
                        }
                        return AutoSyncResult {
                            offset_ms: rounded,
                            origin: AutoSyncOrigin::WhisperOffset,
                            confidence: conf,
                            matched_lines: matched_lines_set.len(),
                            retimed_doc: None,
                            note: None,
                        };
                    }
                }
            }
        }
    }

    // Flatten lyric lines into normalized word tokens (capped at 900 for bounded DP cost).
    let mut tokens: Vec<LyricToken> = Vec::new();
    let mut line_word_counts: Vec<usize> = vec![0; doc.lines.len()];
    for (line_idx, line) in doc.lines.iter().enumerate() {
        let words = tokenize_lyric_words(&line.text);
        line_word_counts[line_idx] = words.len();
        for (w_idx, norm) in words.into_iter().enumerate() {
            if tokens.len() >= 900 {
                break;
            }
            tokens.push(LyricToken {
                line_idx,
                word_idx_in_line: w_idx,
                doc_start_ms: None,
                norm,
            });
        }
        if tokens.len() >= 900 {
            break;
        }
    }

    if tokens.len() < 6 {
        return AutoSyncResult {
            offset_ms: 0,
            origin: AutoSyncOrigin::Unavailable,
            confidence: 0.0,
            matched_lines: 0,
            retimed_doc: None,
            note: Some("Not enough lyric words to align".to_string()),
        };
    }

    let matched_pairs = monotonic_word_dp(&tokens, cw_slice);

    // Group matched word pairs by lyric line to build per-line audio anchors.
    let mut by_line: BTreeMap<usize, Vec<(usize, usize, f32)>> = BTreeMap::new();
    for (tok_idx, w_idx, sim) in matched_pairs {
        let tok = &tokens[tok_idx];
        by_line
            .entry(tok.line_idx)
            .or_default()
            .push((tok.word_idx_in_line, w_idx, sim));
    }

    let mut anchors: Vec<LineAnchor> = Vec::new();
    for (line_idx, matches) in by_line {
        let line_wc = line_word_counts[line_idx];
        let accepted = if doc.sync_level == SyncLevel::Plain {
            matches.len() >= 2
                || (matches.len() == 1 && line_wc <= 3 && {
                    let (w_in_line, _, sim) = matches[0];
                    let wlen = tokens
                        .iter()
                        .find(|t| t.line_idx == line_idx && t.word_idx_in_line == w_in_line)
                        .map(|t| t.norm.chars().count())
                        .unwrap_or(0);
                    wlen >= 5 && sim >= 0.85
                })
        } else {
            // For already-synced lyrics, require >= 2 matched words per line to avoid noisy 1-word hits.
            matches.len() >= 2
        };
        if !accepted {
            continue;
        }

        let (w0_in_line, w0_idx, _) = matches[0];
        let audio_start_ms = if w0_in_line == 0 {
            let mut est = cw_slice[w0_idx].eff_start_ms;
            if let Some(&(w1_in_line, w1_idx, _)) = matches.get(1) {
                if w1_in_line == 1 && cw_slice[w1_idx].eff_start_ms > est + 900 {
                    est = cw_slice[w1_idx].eff_start_ms.saturating_sub(600);
                }
            }
            est
        } else {
            let line = &doc.lines[line_idx];
            if let Some(dw) = line.words.get(w0_in_line) {
                let rel = dw.start_ms.saturating_sub(line.start_ms);
                cw_slice[w0_idx].eff_start_ms.saturating_sub(rel)
            } else {
                cw_slice[w0_idx]
                    .eff_start_ms
                    .saturating_sub(w0_in_line as u64 * 320)
            }
        };

        anchors.push(LineAnchor {
            line_idx,
            audio_start_ms,
        });
    }

    // Keep strictly monotonic anchors in audio_start_ms.
    let mut mono_anchors: Vec<LineAnchor> = Vec::with_capacity(anchors.len());
    for a in anchors {
        if let Some(prev) = mono_anchors.last() {
            if a.audio_start_ms <= prev.audio_start_ms {
                continue;
            }
        }
        mono_anchors.push(a);
    }

    // Case A: Plain lyrics -> build Line-synced LyricsDocument directly from Whisper anchors.
    if doc.sync_level == SyncLevel::Plain {
        if mono_anchors.len() < 4 {
            return AutoSyncResult {
                offset_ms: 0,
                origin: AutoSyncOrigin::Unavailable,
                confidence: 0.0,
                matched_lines: mono_anchors.len(),
                retimed_doc: None,
                note: Some("Not enough matched vocal lines for plain lyrics".to_string()),
            };
        }
        let synced_doc = build_plain_synced_doc(doc, &mono_anchors);
        let conf = (mono_anchors.len() as f32 / doc.lines.len().max(1) as f32).clamp(0.5, 0.98);
        return AutoSyncResult {
            offset_ms: 0,
            origin: AutoSyncOrigin::WhisperRetimed,
            confidence: conf,
            matched_lines: mono_anchors.len(),
            retimed_doc: Some(synced_doc),
            note: None,
        };
    }

    // Case B2: Line-synced (or fallback) -> single robust global consensus offset; never warp lines.
    let valid: Vec<(LineAnchor, i64)> = mono_anchors
        .into_iter()
        .filter_map(|a| {
            let delta = doc.lines[a.line_idx].start_ms as i64 - a.audio_start_ms as i64;
            (delta.abs() <= 20_000).then_some((a, delta))
        })
        .collect();

    if valid.len() < 4 {
        return AutoSyncResult {
            offset_ms: 0,
            origin: AutoSyncOrigin::AlreadyAligned,
            confidence: 0.0,
            matched_lines: valid.len(),
            retimed_doc: None,
            note: Some("Too few confident vocal line matches".to_string()),
        };
    }

    let deltas: Vec<i64> = valid.iter().map(|&(_, d)| d).collect();
    if let Some((inliers, median, mad)) = consensus_cluster(&deltas, 500) {
        if inliers >= 4 && inliers * 2 >= valid.len() && mad <= 350 {
            let rounded = ((median as f64 / 50.0).round() as i64 * 50).clamp(-20_000, 20_000);
            let conf = (inliers as f32 / valid.len() as f32).clamp(0.6, 0.99);
            if rounded.abs() < 300 {
                return AutoSyncResult {
                    offset_ms: 0,
                    origin: AutoSyncOrigin::AlreadyAligned,
                    confidence: conf,
                    matched_lines: inliers,
                    retimed_doc: None,
                    note: None,
                };
            }
            return AutoSyncResult {
                offset_ms: rounded,
                origin: AutoSyncOrigin::WhisperOffset,
                confidence: conf,
                matched_lines: inliers,
                retimed_doc: None,
                note: None,
            };
        }
    }

    AutoSyncResult {
        offset_ms: 0,
        origin: AutoSyncOrigin::AlreadyAligned,
        confidence: 0.0,
        matched_lines: valid.len(),
        retimed_doc: None,
        note: None,
    }
}

fn build_doc_word_tokens(doc: &LyricsDocument, cap: usize) -> Vec<LyricToken> {
    let mut tokens = Vec::new();
    for (line_idx, line) in doc.lines.iter().enumerate() {
        let mut cur_norm = String::new();
        let mut cur_start_ms = line.start_ms;
        let mut prev_ended_with_space = true;
        let mut word_idx_in_line = 0usize;

        for (w_idx, w) in line.words.iter().enumerate() {
            let starts_new = w_idx == 0 || prev_ended_with_space || w.text.starts_with(' ');
            if starts_new && !cur_norm.is_empty() {
                if tokens.len() >= cap {
                    return tokens;
                }
                tokens.push(LyricToken {
                    line_idx,
                    word_idx_in_line,
                    doc_start_ms: Some(cur_start_ms),
                    norm: std::mem::take(&mut cur_norm),
                });
                word_idx_in_line += 1;
            }
            if starts_new || cur_norm.is_empty() {
                cur_start_ms = w.start_ms;
            }
            cur_norm.push_str(&normalize_word(&w.text));
            prev_ended_with_space = w.text.ends_with(' ');
        }

        if !cur_norm.is_empty() {
            if tokens.len() >= cap {
                return tokens;
            }
            tokens.push(LyricToken {
                line_idx,
                word_idx_in_line,
                doc_start_ms: Some(cur_start_ms),
                norm: cur_norm,
            });
        }
    }
    tokens
}

fn clean_whisper_words(raw_words: &[WhisperWord]) -> Vec<CleanWhisperWord> {
    let mut non_empty: Vec<(&WhisperWord, String)> = Vec::with_capacity(raw_words.len());
    for w in raw_words {
        let norm = normalize_word(&w.text);
        if !norm.is_empty() {
            non_empty.push((w, norm));
        }
    }

    // Drop hallucinated zero-duration bursts (>= 4 consecutive words with duration <= 25ms).
    let mut keep = vec![true; non_empty.len()];
    let mut i = 0;
    while i < non_empty.len() {
        let dur = non_empty[i].0.end_ms.saturating_sub(non_empty[i].0.start_ms);
        if dur <= 25 {
            let mut j = i + 1;
            while j < non_empty.len()
                && non_empty[j].0.end_ms.saturating_sub(non_empty[j].0.start_ms) <= 25
            {
                j += 1;
            }
            if j - i >= 4 {
                for slot in &mut keep[i..j] {
                    *slot = false;
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }

    let mut out: Vec<CleanWhisperWord> = Vec::with_capacity(non_empty.len());
    for (idx, (w, norm)) in non_empty.into_iter().enumerate() {
        if !keep[idx] {
            continue;
        }
        let prev_end = out.last().map(|p| p.end_ms);
        let dur = w.end_ms.saturating_sub(w.start_ms);
        let was_stretched = dur > 900
            && prev_end.map_or(true, |pe| w.start_ms.saturating_sub(pe) >= 400);
        let eff_start_ms = if was_stretched {
            w.end_ms.saturating_sub(550)
        } else {
            w.start_ms
        };
        out.push(CleanWhisperWord {
            eff_start_ms,
            end_ms: w.end_ms.max(eff_start_ms),
            was_stretched,
            norm,
        });
    }
    out
}

fn monotonic_word_dp(tokens: &[LyricToken], words: &[CleanWhisperWord]) -> Vec<(usize, usize, f32)> {
    let n = tokens.len();
    let m = words.len();
    const SKIP_LYRIC: f32 = -0.22;
    const SKIP_WHISPER: f32 = -0.12;

    let cols = m + 1;
    let mut back = vec![0u8; (n + 1) * cols];
    let mut prev = vec![0.0f32; cols];
    let mut curr = vec![0.0f32; cols];

    for j in 1..=m {
        prev[j] = prev[j - 1] + SKIP_WHISPER;
        back[j] = 1; // skip whisper
    }

    for i in 1..=n {
        curr[0] = prev[0] + SKIP_LYRIC;
        back[i * cols] = 0; // skip lyric
        let tok = &tokens[i - 1].norm;

        for j in 1..=m {
            let mut best = prev[j] + SKIP_LYRIC;
            let mut dir = 0u8;

            let skip_w = curr[j - 1] + SKIP_WHISPER;
            if skip_w > best {
                best = skip_w;
                dir = 1;
            }

            let sim = word_sim(tok, &words[j - 1].norm);
            let max_len = tok.chars().count().max(words[j - 1].norm.chars().count());
            let thresh = if max_len <= 3 { 0.80 } else { 0.68 };
            if sim >= thresh {
                let m_score = prev[j - 1] + 2.0 * sim;
                if m_score > best {
                    best = m_score;
                    dir = 2;
                }
            }

            curr[j] = best;
            back[i * cols + j] = dir;
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    let mut pairs = Vec::new();
    let mut i = n;
    let mut j = m;
    while i > 0 || j > 0 {
        if i == 0 {
            j -= 1;
            continue;
        }
        if j == 0 {
            i -= 1;
            continue;
        }
        match back[i * cols + j] {
            2 => {
                let sim = word_sim(&tokens[i - 1].norm, &words[j - 1].norm);
                pairs.push((i - 1, j - 1, sim));
                i -= 1;
                j -= 1;
            }
            1 => {
                j -= 1;
            }
            _ => {
                i -= 1;
            }
        }
    }
    pairs.reverse();
    pairs
}

fn build_plain_synced_doc(doc: &LyricsDocument, anchors: &[LineAnchor]) -> LyricsDocument {
    let mut out_lines: Vec<LyricLine> = Vec::with_capacity(doc.lines.len());
    let first = anchors[0];
    let last = anchors[anchors.len() - 1];

    for (i, orig) in doc.lines.iter().enumerate() {
        let start_ms = if i <= first.line_idx {
            let diff = (first.line_idx - i) as i64 * 3_500;
            (first.audio_start_ms as i64 - diff).max(0) as u64
        } else if i >= last.line_idx {
            let diff = (i - last.line_idx) as u64 * 3_500;
            last.audio_start_ms + diff
        } else {
            let pos = anchors.partition_point(|a| a.line_idx <= i);
            let left = anchors[pos - 1];
            if left.line_idx == i {
                left.audio_start_ms
            } else {
                let right = anchors[pos];
                let span_lines = (right.line_idx - left.line_idx).max(1) as f64;
                let frac = (i - left.line_idx) as f64 / span_lines;
                let span_ms = right.audio_start_ms.saturating_sub(left.audio_start_ms) as f64;
                left.audio_start_ms + (frac * span_ms).round() as u64
            }
        };

        let mut line = orig.clone();
        line.start_ms = start_ms;
        line.end_ms = start_ms + 3_500;
        line.words.clear();
        out_lines.push(line);
    }

    for i in 0..out_lines.len() {
        if i > 0 && out_lines[i].start_ms <= out_lines[i - 1].start_ms {
            out_lines[i].start_ms = out_lines[i - 1].start_ms + 250;
        }
    }
    for i in 0..out_lines.len() {
        if let Some(next_start) = out_lines.get(i + 1).map(|l| l.start_ms) {
            out_lines[i].end_ms = next_start.max(out_lines[i].start_ms + 800);
        } else {
            out_lines[i].end_ms = out_lines[i].start_ms + 3_500;
        }
    }

    LyricsDocument {
        sync_level: SyncLevel::Line,
        provider: if doc.provider.contains("Whisper") {
            doc.provider.clone()
        } else {
            format!("{} · Whisper", doc.provider)
        },
        lines: out_lines,
    }
}

fn consensus_cluster(deltas: &[i64], window_ms: i64) -> Option<(usize, i64, i64)> {
    let mut best: Option<(usize, i64, i64)> = None;
    for &center in deltas {
        let mut inliers: Vec<i64> = deltas
            .iter()
            .copied()
            .filter(|&d| (d - center).abs() <= window_ms)
            .collect();
        if inliers.is_empty() {
            continue;
        }
        inliers.sort_unstable();
        let median = inliers[inliers.len() / 2];
        let mut abs_devs: Vec<i64> = inliers.iter().map(|&d| (d - median).abs()).collect();
        abs_devs.sort_unstable();
        let mad = abs_devs[abs_devs.len() / 2];

        let take = match best {
            None => true,
            Some((cnt, best_med, _)) => {
                inliers.len() > cnt || (inliers.len() == cnt && median.abs() < best_med.abs())
            }
        };
        if take {
            best = Some((inliers.len(), median, mad));
        }
    }
    best
}

fn tokenize_lyric_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(normalize_word)
        .filter(|w| !w.is_empty())
        .collect()
}

fn normalize_word(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn word_sim(a: &str, b: &str) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let ca: Vec<char> = a.chars().collect();
    let cb: Vec<char> = b.chars().collect();
    let min_len = ca.len().min(cb.len());
    let max_len = ca.len().max(cb.len()).max(1);
    if min_len >= 4 && (a.contains(b) || b.contains(a)) {
        return 0.85;
    }
    let dist = levenshtein_chars(&ca, &cb);
    1.0 - (dist as f32 / max_len as f32)
}

fn levenshtein_chars(a: &[char], b: &[char]) -> usize {
    let m = b.len();
    let mut prev: Vec<usize> = (0..=m).collect();
    let mut curr = vec![0usize; m + 1];
    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[m]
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

    fn mk_whisper_from_lines(lines: &[(u64, &str)]) -> Vec<WhisperWord> {
        let mut out = Vec::new();
        for &(start, text) in lines {
            let mut t = start;
            for w in text.split_whitespace() {
                out.push(WhisperWord {
                    start_ms: t,
                    end_ms: t + 280,
                    text: w.to_string(),
                    prob: 0.9,
                });
                t += 320;
            }
        }
        out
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

        let doc_late = mk_doc(&[
            (11_850, 15_850, "Neon lights across the bay!"),
            (16_850, 20_850, "Echoes fading into gray"),
            (21_840, 25_840, "Running fast, we lose control"),
            (26_860, 30_860, "Midnight fire inside my soul"),
            (48_000, 52_000, "Neon lights across the bay"),
            (46_850, 50_850, "Hold me close until the dawn"),
        ]);

        let res_late = align_with_ytm_reference(&doc_late, &ytm).expect("expected YTM alignment");
        assert_eq!(res_late.origin, AutoSyncOrigin::YtmReference);
        assert_eq!(res_late.offset_ms, 1850);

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
    fn whisper_aligner_recovers_global_offset_and_ignores_hallucination_burst() {
        let mut words = vec![
            // Stretched leading word (0ms..10550ms) simulating intro bleed into first syllable
            WhisperWord {
                start_ms: 0,
                end_ms: 10_550,
                text: "Terkadang".into(),
                prob: 0.7,
            },
            WhisperWord {
                start_ms: 10_550,
                end_ms: 10_950,
                text: "sendu".into(),
                prob: 0.9,
            },
            WhisperWord {
                start_ms: 11_000,
                end_ms: 11_300,
                text: "selalu".into(),
                prob: 0.9,
            },
        ];
        words.extend(mk_whisper_from_lines(&[
            (15_000, "Ia juga mengisyaratkan bahagia"),
            (20_000, "Seperti saat itu kala kulihat dia"),
            (25_000, "Menggandeng tanganmu dengan penuh mesra"),
        ]));
        // Hallucinated zero-duration burst (5 words at 29980..29980) must be discarded
        for w in ["Kepadamu", "dulu", "aku", "jatuh", "cinta"] {
            words.push(WhisperWord {
                start_ms: 29_980,
                end_ms: 29_980,
                text: w.into(),
                prob: 0.1,
            });
        }
        words.extend(mk_whisper_from_lines(&[
            (35_000, "Kepadamu dulu aku jatuh cinta"),
            (40_000, "Menanam asa bisa bersama sepanjang usia"),
        ]));

        // Delayed lyrics (+1450 ms late relative to audio)
        let doc_late = mk_doc(&[
            (11_450, 15_450, "Terkadang sendu tak selalu merakit luka"),
            (16_450, 20_450, "Ia juga mengisyaratkan bahagia"),
            (21_450, 25_450, "Seperti saat itu kala kulihat dia"),
            (26_450, 30_450, "Menggandeng tanganmu dengan penuh mesra"),
            (36_450, 40_450, "Kepadamu dulu aku jatuh cinta"),
            (41_450, 45_450, "Menanam asa bisa bersama sepanjang usia"),
        ]);
        let res_late = align_lyrics_with_whisper_words(&doc_late, &words);
        assert_eq!(res_late.origin, AutoSyncOrigin::WhisperOffset);
        assert!(
            (res_late.offset_ms - 1450).abs() <= 150,
            "expected ~+1450ms, got {}ms",
            res_late.offset_ms
        );

        // Early lyrics (-1100 ms early relative to audio)
        let doc_early = mk_doc(&[
            (8_900, 12_900, "Terkadang sendu tak selalu merakit luka"),
            (13_900, 17_900, "Ia juga mengisyaratkan bahagia"),
            (18_900, 22_900, "Seperti saat itu kala kulihat dia"),
            (23_900, 27_900, "Menggandeng tanganmu dengan penuh mesra"),
            (33_900, 37_900, "Kepadamu dulu aku jatuh cinta"),
            (38_900, 42_900, "Menanam asa bisa bersama sepanjang usia"),
        ]);
        let res_early = align_lyrics_with_whisper_words(&doc_early, &words);
        assert_eq!(res_early.origin, AutoSyncOrigin::WhisperOffset);
        assert!(
            (res_early.offset_ms - (-1100)).abs() <= 150,
            "expected ~-1100ms, got {}ms",
            res_early.offset_ms
        );
    }

    #[test]
    fn whisper_aligner_preserves_synced_lyrics_against_noisy_outliers() {
        // Simulates Bunga Maaf scenario: 9 lines closely aligned (~0ms) + 2 noisy Whisper outliers
        // (-1950ms on a 1-word line and +790ms later). Synced lyrics must NEVER be warped per-line.
        let mut words = mk_whisper_from_lines(&[
            (10_000, "Hai masihkah luka itu"),
            (15_000, "Ada di sana yang ku"),
            (18_050, "Tinggalkan"), // -1950ms noisy early outlier vs 20_000
            (25_000, "Saat kita masih bersama"),
            (30_000, "Kini waktu terasa berbeda"),
            (35_000, "Tanpa hadirmu di sini"),
            (40_000, "Andai angin mengulang masa"),
            (44_210, "Sebuah masa yang telah usang"), // +790ms outlier vs 45_000
            (50_000, "Kan ku telan isi bumi"),
            (55_000, "Terima bunga maafku ini"),
        ]);
        // Ensure monotonic Whisper timestamps
        words.sort_by_key(|w| w.start_ms);

        let lines_spec: &[(u64, &str)] = &[
            (10_000, "Hai masihkah luka itu"),
            (15_000, "Ada di sana yang ku"),
            (20_000, "Tinggalkan"),
            (25_000, "Saat kita masih bersama"),
            (30_000, "Kini waktu terasa berbeda"),
            (35_000, "Tanpa hadirmu di sini"),
            (40_000, "Andai angin mengulang masa"),
            (45_000, "Sebuah masa yang telah usang"),
            (50_000, "Kan ku telan isi bumi"),
            (55_000, "Terima bunga maafku ini"),
        ];

        let mut doc = LyricsDocument {
            sync_level: SyncLevel::Word,
            provider: "Apple Music".to_string(),
            lines: lines_spec
                .iter()
                .map(|&(start, txt)| {
                    let mut t = start;
                    let w_vec = txt
                        .split_whitespace()
                        .map(|w| {
                            let lw = crate::model::LyricWord {
                                start_ms: t,
                                end_ms: t + 280,
                                text: format!("{w} "),
                            };
                            t += 320;
                            lw
                        })
                        .collect();
                    LyricLine {
                        start_ms: start,
                        end_ms: start + 4_000,
                        text: txt.to_string(),
                        romanized: None,
                        is_background: false,
                        words: w_vec,
                    }
                })
                .collect(),
        };

        let res = align_lyrics_with_whisper_words(&doc, &words);
        assert_eq!(res.origin, AutoSyncOrigin::AlreadyAligned);
        assert_eq!(res.offset_ms, 0);
        assert!(res.retimed_doc.is_none());

        // Plain lyrics -> still upgraded to SyncLevel::Line cleanly
        doc.sync_level = SyncLevel::Plain;
        for l in &mut doc.lines {
            l.words.clear();
        }
        let res_plain = align_lyrics_with_whisper_words(&doc, &words);
        assert_eq!(res_plain.origin, AutoSyncOrigin::WhisperRetimed);
        let plain_synced = res_plain.retimed_doc.expect("expected plain->synced doc");
        assert_eq!(plain_synced.sync_level, SyncLevel::Line);
        assert!((plain_synced.lines[0].start_ms as i64 - 10_000).abs() <= 150);
        assert!((plain_synced.lines[9].start_ms as i64 - 55_000).abs() <= 150);
    }

    #[tokio::test]
    #[ignore = "real cached Kill Bill Whisper verification"]
    async fn real_kill_bill_whisper_alignment() {
        let audio_path = PathBuf::from("/home/syid/.cache/aetherplay/audio/AdEKgwUqPKI.webm");
        if !audio_path.exists() {
            return;
        }
        let paths = aether_core::AppPaths::discover().expect("AppPaths::discover");
        let db = aether_core::Database::open(&paths.db_path).expect("Database::open");
        let cached = db
            .get_lyrics("AdEKgwUqPKI")
            .expect("get_lyrics")
            .expect("cached Kill Bill lyrics");
        let doc: LyricsDocument =
            serde_json::from_str(&cached.payload_json).expect("parse cached lyrics");

        let words = crate::whisper::transcribe_audio_with_whisper(
            &AudioSyncSource::LocalFile(audio_path),
            90,
        )
        .await
        .expect("transcribe_audio_with_whisper");

        let unshifted = align_lyrics_with_whisper_words(&doc, &words);
        println!(
            "Kill Bill unshifted -> origin={:?} offset={}ms matched={} conf={:.2}",
            unshifted.origin, unshifted.offset_ms, unshifted.matched_lines, unshifted.confidence
        );
        assert_eq!(unshifted.origin, AutoSyncOrigin::AlreadyAligned);
        assert_eq!(unshifted.offset_ms, 0);

        let mut shifted_doc = doc.clone();
        for l in &mut shifted_doc.lines {
            l.start_ms += 2500;
            l.end_ms += 2500;
            for w in &mut l.words {
                w.start_ms += 2500;
                w.end_ms += 2500;
            }
        }
        let shifted = align_lyrics_with_whisper_words(&shifted_doc, &words);
        println!(
            "Kill Bill +2500ms -> origin={:?} offset={}ms matched={} conf={:.2}",
            shifted.origin, shifted.offset_ms, shifted.matched_lines, shifted.confidence
        );
        assert_eq!(shifted.origin, AutoSyncOrigin::WhisperOffset);
        assert!(
            (shifted.offset_ms - 2500).abs() <= 350,
            "expected +2500ms +/- 350ms, got {}ms",
            shifted.offset_ms
        );
    }
}
