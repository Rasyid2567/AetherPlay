use anyhow::Result;
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use serde_json::Value;

use crate::model::{LyricLine, LyricWord, LyricsDocument, SyncLevel};

/// Parses Apple Music TTML XML (`<p begin="..." end="...">` and nested `<span begin="..." end="...">`).
pub fn parse_ttml(xml: &str, provider: &str) -> Result<LyricsDocument> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut lines: Vec<LyricLine> = Vec::new();
    let mut in_p = false;
    let mut p_start = 0u64;
    let mut p_end = 0u64;
    let mut p_is_bg = false;
    let mut p_text = String::new();
    let mut p_words: Vec<LyricWord> = Vec::new();

    let mut in_span = false;
    let mut span_start = 0u64;
    let mut span_end = 0u64;
    let mut span_is_bg = false;
    let mut span_text = String::new();

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name_bytes = e.name();
                let local = local_tag_name(name_bytes.as_ref());
                if local == "p" {
                    in_p = true;
                    p_start = 0;
                    p_end = 0;
                    p_is_bg = false;
                    p_text.clear();
                    p_words.clear();
                    for attr in e.attributes().flatten() {
                        let k = local_tag_name(attr.key.as_ref());
                        let v = attr
                            .normalized_value(XmlVersion::Implicit1_0)
                            .unwrap_or_default();
                        match k {
                            "begin" => p_start = parse_ttml_time(&v).unwrap_or(0),
                            "end" => p_end = parse_ttml_time(&v).unwrap_or(0),
                            "role" if v.contains("x-bg") => p_is_bg = true,
                            _ => {}
                        }
                    }
                } else if local == "span" && in_p {
                    let mut begin = None;
                    let mut end = None;
                    let mut bg = false;
                    for attr in e.attributes().flatten() {
                        let k = local_tag_name(attr.key.as_ref());
                        let v = attr
                            .normalized_value(XmlVersion::Implicit1_0)
                            .unwrap_or_default();
                        match k {
                            "begin" => begin = parse_ttml_time(&v),
                            "end" => end = parse_ttml_time(&v),
                            "role" if v.contains("x-bg") => bg = true,
                            _ => {}
                        }
                    }
                    if let (Some(b), Some(en)) = (begin, end) {
                        in_span = true;
                        span_start = b;
                        span_end = en.max(b + 50);
                        span_is_bg = bg;
                        span_text.clear();
                    }
                }
            }
            Ok(Event::Text(e)) => {
                let t = e.xml10_content();
                if in_span {
                    span_text.push_str(&t);
                } else if in_p {
                    p_text.push_str(&t);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                let decoded = e
                    .resolve_char_ref()
                    .ok()
                    .flatten()
                    .map(|c| c.to_string())
                    .or_else(|| {
                        quick_xml::escape::resolve_xml_entity(&e)
                            .map(ToString::to_string)
                    })
                    .unwrap_or_default();
                if in_span {
                    span_text.push_str(&decoded);
                } else if in_p {
                    p_text.push_str(&decoded);
                }
            }
            Ok(Event::End(ref e)) => {
                let name_bytes = e.name();
                let local = local_tag_name(name_bytes.as_ref());
                if local == "span" && in_span {
                    if !span_text.is_empty() {
                        p_text.push_str(&span_text);
                        if !span_is_bg {
                            p_words.push(LyricWord {
                                start_ms: span_start,
                                end_ms: span_end,
                                text: span_text.clone(),
                            });
                        }
                    }
                    in_span = false;
                    span_text.clear();
                } else if local == "p" && in_p {
                    let normalized_text = normalize_whitespace(&p_text);
                    if !normalized_text.is_empty() {
                        let end_ms = if p_end > p_start {
                            p_end
                        } else {
                            p_words
                                .last()
                                .map(|w| w.end_ms)
                                .unwrap_or(p_start + 3000)
                        };
                        lines.push(LyricLine {
                            start_ms: p_start,
                            end_ms,
                            text: normalized_text,
                            romanized: None,
                            is_background: p_is_bg,
                            words: std::mem::take(&mut p_words),
                        });
                    }
                    in_p = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => anyhow::bail!("TTML XML parse error: {err}"),
            _ => {}
        }
        buf.clear();
    }

    let has_words = lines.iter().any(|l| !l.words.is_empty());
    let sync_level = if has_words {
        SyncLevel::Syllable
    } else if !lines.is_empty() {
        SyncLevel::Line
    } else {
        SyncLevel::Plain
    };

    Ok(LyricsDocument {
        sync_level,
        provider: provider.to_string(),
        lines,
    })
}

/// Parses standard LRC (`[mm:ss.xx]line`) and Enhanced LRC (`<mm:ss.xx>word`).
pub fn parse_lrc(lrc: &str, provider: &str) -> LyricsDocument {
    let mut lines: Vec<LyricLine> = Vec::new();
    let mut any_word_sync = false;
    let mut offset_ms: i64 = 0;

    for raw_line in lrc.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let mut rest = trimmed;
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else { break };
            let tag = &rest[1..close];
            if let Some(ms) = parse_bracket_time(tag) {
                timestamps.push(ms);
                rest = &rest[close + 1..];
            } else {
                // Metadata tag like [ar:...], [ti:...], or [offset:500]
                if let Some((key, val)) = tag.split_once(':') {
                    if key.trim().eq_ignore_ascii_case("offset") {
                        if let Ok(parsed) = val.trim().parse::<i64>() {
                            offset_ms = parsed;
                        }
                    }
                }
                rest = "";
                break;
            }
        }

        if timestamps.is_empty() {
            continue;
        }

        let content = rest.trim();
        if content.is_empty() {
            continue;
        }

        let (plain_text, words) = parse_enhanced_words(content);
        if !words.is_empty() {
            any_word_sync = true;
        }

        for ts in timestamps {
            lines.push(LyricLine {
                start_ms: ts,
                end_ms: ts + 4000,
                text: plain_text.clone(),
                romanized: None,
                is_background: false,
                words: words.clone(),
            });
        }
    }

    if offset_ms != 0 {
        for line in &mut lines {
            line.start_ms = apply_lrc_offset(line.start_ms, offset_ms);
            line.end_ms = apply_lrc_offset(line.end_ms, offset_ms).max(line.start_ms + 500);
            for w in &mut line.words {
                w.start_ms = apply_lrc_offset(w.start_ms, offset_ms);
                w.end_ms = apply_lrc_offset(w.end_ms, offset_ms).max(w.start_ms + 30);
            }
        }
    }

    lines.sort_by_key(|l| l.start_ms);
    for i in 0..lines.len() {
        let next_start = lines.get(i + 1).map(|l| l.start_ms);
        if let Some(ns) = next_start {
            lines[i].end_ms = ns.max(lines[i].start_ms + 500);
        } else if let Some(last_w) = lines[i].words.last() {
            lines[i].end_ms = last_w.end_ms.max(lines[i].start_ms + 1500);
        }
    }

    let sync_level = if any_word_sync {
        SyncLevel::Word
    } else if !lines.is_empty() {
        SyncLevel::Line
    } else {
        SyncLevel::Plain
    };

    LyricsDocument {
        sync_level,
        provider: provider.to_string(),
        lines,
    }
}

/// Converts plain lyrics text into a `Plain` `LyricsDocument`.
pub fn parse_plain_lyrics(text: &str, provider: &str) -> LyricsDocument {
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| LyricLine {
            start_ms: 0,
            end_ms: 0,
            text: l.to_string(),
            romanized: None,
            is_background: false,
            words: Vec::new(),
        })
        .collect();

    LyricsDocument {
        sync_level: SyncLevel::Plain,
        provider: provider.to_string(),
        lines,
    }
}

/// Parses LyricsPlus / KPOE v2 JSON payloads (`lyrics` or `lines` arrays, plus embedded TTML).
pub fn parse_kpoe_json(val: &Value) -> Option<LyricsDocument> {
    let source_name = val
        .pointer("/metadata/source")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let provider = match source_name {
        Some(s) if s.eq_ignore_ascii_case("apple") => "Apple Music".to_string(),
        Some(s) => format!("LyricsPlus ({s})"),
        None => "LyricsPlus".to_string(),
    };

    if let Some(ttml) = val.get("ttml").and_then(Value::as_str) {
        if let Ok(doc) = parse_ttml(ttml, &provider) {
            if !doc.lines.is_empty() {
                return Some(doc);
            }
        }
    }

    let arr = val
        .get("lyrics")
        .or_else(|| val.get("lines"))
        .and_then(Value::as_array)?;
    if arr.is_empty() {
        return None;
    }

    let sync_type = val
        .get("type")
        .or_else(|| val.get("syncType"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut lines = Vec::new();
    let mut has_words = false;

    for item in arr {
        let start_ms = read_ms(item.get("time"))
            .or_else(|| read_ms(item.get("startTimeMs")))
            .unwrap_or(0);
        let duration_ms = read_ms(item.get("duration")).unwrap_or(0);
        let end_ms = read_ms(item.get("endTimeMs"))
            .unwrap_or_else(|| if duration_ms > 0 { start_ms + duration_ms } else { start_ms + 3000 });

        let syllabus_arr = item
            .get("syllabus")
            .or_else(|| item.get("words"))
            .and_then(Value::as_array);

        let mut words = Vec::new();
        let mut built_text = String::new();
        if let Some(syls) = syllabus_arr {
            for syl in syls {
                let w_text = syl
                    .get("text")
                    .or_else(|| syl.get("word"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if w_text.is_empty() {
                    continue;
                }
                let w_start = read_ms(syl.get("time"))
                    .or_else(|| read_ms(syl.get("startTimeMs")))
                    .unwrap_or(start_ms);
                let w_dur = read_ms(syl.get("duration")).unwrap_or(250);
                let w_end = read_ms(syl.get("endTimeMs")).unwrap_or(w_start + w_dur);
                built_text.push_str(w_text);
                words.push(LyricWord {
                    start_ms: w_start,
                    end_ms: w_end.max(w_start + 30),
                    text: w_text.to_string(),
                });
            }
        }

        if !words.is_empty() {
            has_words = true;
        }

        let text = item
            .get("text")
            .or_else(|| item.get("words").filter(|w| w.is_string()))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| normalize_whitespace(&built_text));

        if text.is_empty() {
            continue;
        }

        let is_background = item
            .pointer("/element/isBackground")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        lines.push(LyricLine {
            start_ms,
            end_ms: end_ms.max(start_ms + 300),
            text,
            romanized: None,
            is_background,
            words,
        });
    }

    if lines.is_empty() {
        return None;
    }

    let sync_level = if has_words {
        if sync_type.contains("syllable") {
            SyncLevel::Syllable
        } else {
            SyncLevel::Word
        }
    } else if sync_type.contains("unsynced") || sync_type.contains("plain") {
        SyncLevel::Plain
    } else {
        SyncLevel::Line
    };

    Some(LyricsDocument {
        sync_level,
        provider,
        lines,
    })
}

fn read_ms(val: Option<&Value>) -> Option<u64> {
    let v = val?;
    if let Some(n) = v.as_u64() {
        return Some(n);
    }
    if let Some(f) = v.as_f64() {
        return Some(f.round().max(0.0) as u64);
    }
    if let Some(s) = v.as_str() {
        if let Ok(n) = s.trim().parse::<u64>() {
            return Some(n);
        }
        if let Ok(f) = s.trim().parse::<f64>() {
            return Some(f.round().max(0.0) as u64);
        }
    }
    None
}

fn parse_enhanced_words(content: &str) -> (String, Vec<LyricWord>) {
    let mut words = Vec::new();
    let mut plain = String::new();
    let mut rest = content;

    while let Some(open) = rest.find('<') {
        let prefix = &rest[..open];
        if !prefix.is_empty() {
            plain.push_str(prefix);
            if let Some(last) = words.last_mut() {
                let lw: &mut LyricWord = last;
                lw.text.push_str(prefix);
            }
        }
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('>') else {
            plain.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let tag = &after_open[..close];
        if let Some(ms) = parse_bracket_time(tag) {
            if let Some(prev) = words.last_mut() {
                let pw: &mut LyricWord = prev;
                pw.end_ms = ms.max(pw.start_ms + 30);
            }
            words.push(LyricWord {
                start_ms: ms,
                end_ms: ms + 400,
                text: String::new(),
            });
        } else {
            plain.push('<');
            plain.push_str(tag);
            plain.push('>');
        }
        rest = &after_open[close + 1..];
    }

    if !rest.is_empty() {
        plain.push_str(rest);
        if let Some(last) = words.last_mut() {
            last.text.push_str(rest);
        }
    }

    let cleaned_words: Vec<LyricWord> = words
        .into_iter()
        .filter(|w| !w.text.is_empty())
        .collect();
    (normalize_whitespace(&plain), cleaned_words)
}

fn apply_lrc_offset(ms: u64, offset_ms: i64) -> u64 {
    (ms as i64 - offset_ms).max(0) as u64
}

fn parse_bracket_time(tag: &str) -> Option<u64> {
    let mut parts = tag.trim().split(':');
    let mins: u64 = parts.next()?.parse().ok()?;
    let sec_part = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let (secs, frac_ms) = if let Some((s, f)) = sec_part.split_once('.') {
        let s_num: u64 = s.parse().ok()?;
        let ms = match f.len() {
            0 => 0,
            1 => f.parse::<u64>().ok()? * 100,
            2 => f.parse::<u64>().ok()? * 10,
            _ => f[..3].parse::<u64>().ok()?,
        };
        (s_num, ms)
    } else {
        (sec_part.parse::<u64>().ok()?, 0)
    };
    Some(mins * 60_000 + secs * 1_000 + frac_ms)
}

fn parse_ttml_time(raw: &str) -> Option<u64> {
    let s = raw.trim().trim_end_matches('s');
    let parts: Vec<&str> = s.split(':').collect();
    match parts.len() {
        1 => parse_sec_millis(parts[0]),
        2 => {
            let mins: u64 = parts[0].parse().ok()?;
            let ms = parse_sec_millis(parts[1])?;
            Some(mins * 60_000 + ms)
        }
        3 => {
            let hours: u64 = parts[0].parse().ok()?;
            let mins: u64 = parts[1].parse().ok()?;
            let ms = parse_sec_millis(parts[2])?;
            Some(hours * 3_600_000 + mins * 60_000 + ms)
        }
        _ => None,
    }
}

fn parse_sec_millis(raw: &str) -> Option<u64> {
    if let Some((s, f)) = raw.split_once('.') {
        let secs: u64 = s.parse().ok()?;
        let ms = match f.len() {
            0 => 0,
            1 => f.parse::<u64>().ok()? * 100,
            2 => f.parse::<u64>().ok()? * 10,
            _ => f[..3].parse::<u64>().ok()?,
        };
        Some(secs * 1_000 + ms)
    } else {
        Some(raw.parse::<u64>().ok()? * 1_000)
    }
}

fn local_tag_name(raw: &str) -> &str {
    match raw.rsplit_once(':') {
        Some((_, local)) => local,
        None => raw,
    }
}

fn normalize_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_ttml_syllable_spans() {
        let xml = r#"
        <tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">
          <body><div>
            <p begin="00:10.500" end="00:13.200">
              <span begin="00:10.500" end="00:11.100">Hel</span><span begin="00:11.100" end="00:11.700">lo </span><span begin="00:11.700" end="00:13.000">world</span>
            </p>
          </div></body>
        </tt>"#;

        let doc = parse_ttml(xml, "Apple").unwrap();
        assert_eq!(doc.sync_level, SyncLevel::Syllable);
        assert_eq!(doc.lines.len(), 1);
        assert_eq!(doc.lines[0].text, "Hello world");
        assert_eq!(doc.lines[0].words.len(), 3);
        assert_eq!(doc.lines[0].words[0].start_ms, 10_500);
    }

    #[test]
    fn parses_standard_and_enhanced_lrc() {
        let lrc = "[00:05.10] <00:05.10>Nev<00:05.40>er <00:05.90>gonna\n[00:10.00] Give you up";
        let doc = parse_lrc(lrc, "LRCLIB");
        assert_eq!(doc.sync_level, SyncLevel::Word);
        assert_eq!(doc.lines.len(), 2);
        assert_eq!(doc.lines[0].words.len(), 3);
        assert_eq!(doc.lines[0].text, "Never gonna");
        assert_eq!(doc.lines[0].end_ms, 10_000);
    }

    #[test]
    fn parses_lrc_offset_tag() {
        let positive = "[offset:500]\n[00:00.30] <00:00.30>Ear<00:00.70>ly\n[00:05.00] Line two";
        let doc_pos = parse_lrc(positive, "LRCLIB");
        // [offset:+500] shifts 500ms earlier, clamping at 0
        assert_eq!(doc_pos.lines[0].start_ms, 0);
        assert_eq!(doc_pos.lines[0].words[0].start_ms, 0);
        assert_eq!(doc_pos.lines[0].words[1].start_ms, 200);
        assert_eq!(doc_pos.lines[1].start_ms, 4_500);

        let negative = "[offset:-750]\n[00:02.00] <00:02.00>Late<00:02.50>r\n[00:04.00] End";
        let doc_neg = parse_lrc(negative, "LRCLIB");
        // [offset:-750] shifts 750ms later
        assert_eq!(doc_neg.lines[0].start_ms, 2_750);
        assert_eq!(doc_neg.lines[0].words[0].start_ms, 2_750);
        assert_eq!(doc_neg.lines[0].words[1].start_ms, 3_250);
        assert_eq!(doc_neg.lines[1].start_ms, 4_750);
    }

    #[test]
    fn parses_kpoe_syllable_json() {
        let v = json!({
            "type": "Syllable",
            "lyrics": [{
                "time": 1200,
                "duration": 2000,
                "text": "夜に駆ける",
                "syllabus": [
                    { "time": 1200, "duration": 400, "text": "夜" },
                    { "time": 1600, "duration": 400, "text": "に" },
                    { "time": 2000, "duration": 800, "text": "駆ける" }
                ]
            }]
        });
        let doc = parse_kpoe_json(&v).unwrap();
        assert_eq!(doc.sync_level, SyncLevel::Syllable);
        assert_eq!(doc.lines[0].words.len(), 3);
    }
}
