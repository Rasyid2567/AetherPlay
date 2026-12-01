use serde::{Deserialize, Serialize};

/// Precision level of synchronized lyrics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncLevel {
    Syllable,
    Word,
    Line,
    Plain,
}

impl SyncLevel {
    pub fn badge(&self) -> &'static str {
        match self {
            Self::Syllable => "Syllable Sync",
            Self::Word => "Word Sync",
            Self::Line => "Line Sync",
            Self::Plain => "Plain Lyrics",
        }
    }
}

/// Single timed word or syllable span inside a lyric line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricWord {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// A single lyric line with optional syllable/word spans and CJK/JP/KR romanization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub romanized: Option<String>,
    pub is_background: bool,
    pub words: Vec<LyricWord>,
}

/// Normalized lyrics document ready for Apple Music-style rendering and caching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsDocument {
    pub sync_level: SyncLevel,
    pub provider: String,
    pub lines: Vec<LyricLine>,
}

impl LyricsDocument {
    /// Returns the index of the active line at `pos_ms` (or `None` for plain lyrics / before start).
    pub fn active_line_index(&self, pos_ms: u64) -> Option<usize> {
        if self.sync_level == SyncLevel::Plain || self.lines.is_empty() {
            return None;
        }
        let mut active = None;
        for (idx, line) in self.lines.iter().enumerate() {
            if line.start_ms <= pos_ms {
                active = Some(idx);
            } else {
                break;
            }
        }
        active
    }

    /// Detects an instrumental interlude (`>= 4000ms` before first line or between lines)
    /// and returns normalized `0.0..=1.0` progress toward the upcoming line.
    pub fn interlude_progress(&self, pos_ms: u64) -> Option<f32> {
        if self.sync_level == SyncLevel::Plain || self.lines.is_empty() {
            return None;
        }

        const MIN_GAP_MS: u64 = 4000;

        let first = &self.lines[0];
        if pos_ms < first.start_ms && first.start_ms >= MIN_GAP_MS {
            return Some((pos_ms as f32 / first.start_ms as f32).clamp(0.0, 1.0));
        }

        for pair in self.lines.windows(2) {
            let prev_end = pair[0].end_ms.max(pair[0].start_ms + 1500);
            let next_start = pair[1].start_ms;
            if next_start > prev_end
                && next_start - prev_end >= MIN_GAP_MS
                && pos_ms > prev_end
                && pos_ms < next_start
            {
                let progress = (pos_ms - prev_end) as f32 / (next_start - prev_end) as f32;
                return Some(progress.clamp(0.0, 1.0));
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_line_and_interlude_detection() {
        let doc = LyricsDocument {
            sync_level: SyncLevel::Line,
            provider: "Test".into(),
            lines: vec![
                LyricLine {
                    start_ms: 8_000,
                    end_ms: 10_000,
                    text: "Line 1".into(),
                    romanized: None,
                    is_background: false,
                    words: vec![],
                },
                LyricLine {
                    start_ms: 18_000,
                    end_ms: 21_000,
                    text: "Line 2".into(),
                    romanized: None,
                    is_background: false,
                    words: vec![],
                },
            ],
        };

        assert_eq!(doc.active_line_index(4_000), None);
        assert!(doc.interlude_progress(4_000).is_some());
        assert_eq!(doc.active_line_index(9_000), Some(0));
        assert!(doc.interlude_progress(9_000).is_none());
        assert!(doc.interlude_progress(14_000).is_some());
        assert_eq!(doc.active_line_index(19_000), Some(1));
    }
}
