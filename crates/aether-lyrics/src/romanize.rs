use pinyin::ToPinyin;

use crate::model::LyricsDocument;

/// Romanizes Japanese (Kana/Kanji via kakasi), Korean (Hangul Revised Romanization),
/// and Chinese (Hanzi via pinyin). Returns `None` for Latin/non-CJK lines.
pub fn romanize_line(text: &str) -> Option<String> {
    let mut has_kana = false;
    let mut has_hangul = false;
    let mut has_han = false;

    for ch in text.chars() {
        if is_kana(ch) {
            has_kana = true;
        } else if is_hangul_syllable(ch) {
            has_hangul = true;
        } else if is_cjk_ideograph(ch) {
            has_han = true;
        }
    }

    if !has_kana && !has_hangul && !has_han {
        return None;
    }

    let raw = if has_kana {
        romanize_japanese(text)
    } else if has_hangul {
        romanize_korean(text)
    } else {
        romanize_chinese(text)
    };

    let cleaned = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() || cleaned == text.trim() {
        None
    } else {
        Some(cleaned)
    }
}

/// Attaches romanized text to all CJK/JP/KR lines inside a `LyricsDocument`.
pub fn romanize_document(doc: &mut LyricsDocument) {
    for line in &mut doc.lines {
        if line.romanized.is_none() {
            line.romanized = romanize_line(&line.text);
        }
    }
}

fn romanize_japanese(text: &str) -> String {
    // Run kakasi per whitespace/phrase segment to preserve natural word boundaries.
    let mut out = String::new();
    for part in text.split_whitespace() {
        let converted = kakasi::convert(part).romaji;
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(converted.trim());
    }
    out
}

fn romanize_chinese(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if let Some(py) = ch.to_pinyin() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            out.push_str(py.with_tone());
        } else if ch.is_whitespace() {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn romanize_korean(text: &str) -> String {
    const INITIALS: [&str; 19] = [
        "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t",
        "p", "h",
    ];
    const MEDIALS: [&str; 21] = [
        "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo",
        "we", "wi", "yu", "eu", "ui", "i",
    ];
    const FINALS: [&str; 28] = [
        "", "k", "k", "ks", "n", "nj", "nh", "t", "l", "lk", "lm", "lb", "ls", "lt", "lp", "lh",
        "m", "p", "ps", "t", "t", "ng", "t", "t", "k", "t", "p", "t",
    ];

    let mut out = String::new();
    for ch in text.chars() {
        let code = ch as u32;
        if (0xAC00..=0xD7A3).contains(&code) {
            let offset = code - 0xAC00;
            let initial = (offset / 588) as usize;
            let medial = ((offset % 588) / 28) as usize;
            let final_idx = (offset % 28) as usize;
            out.push_str(INITIALS[initial]);
            out.push_str(MEDIALS[medial]);
            out.push_str(FINALS[final_idx]);
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_kana(ch: char) -> bool {
    let c = ch as u32;
    (0x3040..=0x309F).contains(&c) || (0x30A0..=0x30FF).contains(&c)
}

fn is_hangul_syllable(ch: char) -> bool {
    let c = ch as u32;
    (0xAC00..=0xD7A3).contains(&c)
}

fn is_cjk_ideograph(ch: char) -> bool {
    let c = ch as u32;
    (0x4E00..=0x9FFF).contains(&c) || (0x3400..=0x4DBF).contains(&c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_latin_and_romanizes_jp_kr_cn() {
        assert_eq!(romanize_line("Never gonna give you up"), None);

        let jp = romanize_line("夜に駆ける").expect("jp romanization");
        assert!(jp.to_ascii_lowercase().contains("yoru"));

        let kr = romanize_line("사랑해").expect("kr romanization");
        assert_eq!(kr, "saranghae");

        let cn = romanize_line("你好").expect("cn romanization");
        assert!(cn.contains("nǐ") && cn.contains("hǎo"));
    }
}
