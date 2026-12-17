use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LyricsParseError {
    #[error("XML parse error: {0}")]
    Xml(#[from] quick_xml::Error),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LyricsKind {
    Syllable,
    Line,
    Static,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LyricsWord {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub is_background: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LyricsLine {
    pub text: String,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub words: Vec<LyricsWord>,
    pub background_words: Vec<LyricsWord>,
    pub romanized: Option<String>,
    pub is_background: bool,
    pub alignment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpicyLyrics {
    pub kind: LyricsKind,
    pub source: String,
    pub lines: Vec<LyricsLine>,
    pub raw: String,
    #[serde(default)]
    pub start_time_ms: Option<i64>,
    #[serde(default)]
    pub end_time_ms: Option<i64>,
    #[serde(default)]
    pub song_writers: Vec<String>,
    #[serde(default)]
    pub uploader_name: Option<String>,
}

pub struct SpicyLyricsParser;

impl SpicyLyricsParser {
    /// Auto-detects Spicy JSON, TTML, LRC (standard or enhanced), or plain text lyrics.
    pub fn parse_auto(raw: &str, source: &str) -> SpicyLyrics {
        let trimmed = raw.trim();
        if trimmed.starts_with('{') {
            if let Some(parsed) = Self::parse_spicy_json(trimmed, source) {
                if !parsed.lines.is_empty() {
                    return parsed;
                }
            }
        }
        if trimmed.contains("<tt") && trimmed.contains("</tt>")
            || (trimmed.starts_with('<') && (trimmed.contains("<tt") || trimmed.contains("<p ")))
        {
            if let Ok(parsed) = Self::parse_ttml(trimmed, source) {
                if !parsed.lines.is_empty() {
                    return parsed;
                }
            }
        }
        if has_lrc_timestamps(trimmed) {
            let parsed = Self::parse_lrc(trimmed, source);
            if !parsed.lines.is_empty() {
                return parsed;
            }
        }
        Self::parse_plain(raw, source)
    }

    /// Parses a Spicy Lyrics v1 API JSON response (`Body.Type`, `Body.Content`, `Lead`, `Background`, `Syllables`, `Words`).
    pub fn parse_spicy_json(json: &str, default_source: &str) -> Option<SpicyLyrics> {
        let trimmed = json.trim();
        if trimmed.is_empty() {
            return None;
        }
        let root: serde_json::Value = serde_json::from_str(trimmed).ok()?;
        let root_obj = root.as_object()?;
        let body = root_obj
            .get("Body")
            .and_then(|v| v.as_object())
            .unwrap_or(root_obj);

        let source = root_obj
            .get("source")
            .or_else(|| root_obj.get("Source"))
            .or_else(|| body.get("source"))
            .or_else(|| body.get("Source"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_source)
            .to_string();

        let raw_type = body
            .get("Type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let kind = match raw_type.as_str() {
            "syllable" | "word" => LyricsKind::Syllable,
            "line" => LyricsKind::Line,
            "static" => LyricsKind::Static,
            _ => LyricsKind::Static,
        };

        let body_start_ms = seconds_to_ms(body.get("StartTime"));
        let body_end_ms = seconds_to_ms(body.get("EndTime"));
        let song_writers: Vec<String> = body
            .get("SongWriters")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let uploader_name = body
            .get("UploadAttribution")
            .and_then(|v| v.as_object())
            .and_then(|ua| ua.get("Uploader"))
            .and_then(|v| v.as_object())
            .and_then(|u| u.get("username").or_else(|| u.get("Username")))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        let raw_content = body.get("Content").and_then(|v| v.as_array())?;
        let mut parsed_lines: Vec<LyricsLine> = Vec::new();
        for item in raw_content {
            if let Some(obj) = item.as_object() {
                if let Some(line) = parse_spicy_content_item(obj, kind, false) {
                    parsed_lines.push(line);
                }
            }
        }

        if parsed_lines.is_empty() {
            return None;
        }

        if kind != LyricsKind::Static {
            parsed_lines.sort_by_key(|l| l.start_ms.unwrap_or(0));
        }

        let start_time_ms = if kind == LyricsKind::Static {
            body_start_ms
        } else {
            body_start_ms.or_else(|| parsed_lines.first().and_then(|l| l.start_ms))
        };
        let end_time_ms = if kind == LyricsKind::Static {
            body_end_ms
        } else {
            body_end_ms.or_else(|| parsed_lines.iter().filter_map(|l| l.end_ms).max())
        };

        Some(SpicyLyrics {
            kind,
            source,
            lines: parsed_lines,
            raw: json.to_string(),
            start_time_ms,
            end_time_ms,
            song_writers,
            uploader_name,
        })
    }

    /// Parses TTML lyrics (line-level & word-level `<span>` timestamps, `ttm:role="x-bg"`
    /// background vocals, and `ttm:role="x-roman"` romanized lines).
    pub fn parse_ttml(xml: &str, source: &str) -> Result<SpicyLyrics, LyricsParseError> {
        let mut reader = Reader::from_str(xml);
        reader.config_mut().trim_text(false);

        let mut lines: Vec<LyricsLine> = Vec::new();
        let mut current_p: Option<TtmlParagraph> = None;
        let mut span_stack: Vec<TtmlSpan> = Vec::new();
        let mut has_syllables = false;

        let mut buf = Vec::new();
        loop {
            match reader.read_event_into(&mut buf)? {
                Event::Start(e) => {
                    let name_bytes = e.name().as_ref().to_vec();
                    let local = local_name(&name_bytes);
                    if local == b"p" {
                        let mut p = TtmlParagraph::default();
                        for attr in e.attributes().flatten() {
                            let k = local_name(attr.key.as_ref());
                            let val = String::from_utf8_lossy(&attr.value).to_string();
                            match k {
                                b"begin" => p.begin_ms = parse_timestamp_ms(&val),
                                b"end" => p.end_ms = parse_timestamp_ms(&val),
                                b"role" => {
                                    if val == "x-bg" {
                                        p.is_background = true;
                                    }
                                }
                                b"agent" => {
                                    let trimmed = val.trim();
                                    if trimmed.eq_ignore_ascii_case("v1") {
                                        p.alignment = Some("left".to_string());
                                    } else if !trimmed.is_empty() {
                                        p.alignment = Some("right".to_string());
                                    }
                                }
                                _ => {}
                            }
                        }
                        current_p = Some(p);
                    } else if local == b"span" && current_p.is_some() {
                        let mut span = TtmlSpan::default();
                        for attr in e.attributes().flatten() {
                            let k = local_name(attr.key.as_ref());
                            let val = String::from_utf8_lossy(&attr.value).to_string();
                            match k {
                                b"begin" => span.begin_ms = parse_timestamp_ms(&val),
                                b"end" => span.end_ms = parse_timestamp_ms(&val),
                                b"role" => span.role = Some(val),
                                _ => {}
                            }
                        }
                        span_stack.push(span);
                    }
                }
                Event::Text(e) => {
                    if let Some(ref mut p) = current_p {
                        let text = e.unescape().map(|s| s.to_string()).unwrap_or_default();
                        if !text.is_empty() {
                            if let Some(top) = span_stack.last_mut() {
                                if top.role.as_deref() == Some("x-bg")
                                    && text.chars().any(|c| c.is_whitespace())
                                    && !p.background_words.is_empty()
                                {
                                    if let Some(last_bg) = p.background_words.last_mut() {
                                        if !last_bg.text.ends_with(' ') {
                                            last_bg.text.push(' ');
                                        }
                                    }
                                }
                                top.text.push_str(&text);
                            } else {
                                if text.chars().any(|c| c.is_whitespace()) && !p.words.is_empty() {
                                    if let Some(last_word) = p.words.last_mut() {
                                        if !last_word.text.ends_with(' ') {
                                            last_word.text.push(' ');
                                        }
                                    }
                                }
                                p.plain_text.push_str(&text);
                            }
                        }
                    }
                }
                Event::End(e) => {
                    let name_bytes = e.name().as_ref().to_vec();
                    let local = local_name(&name_bytes);
                    if local == b"span" {
                        if let Some(span) = span_stack.pop() {
                            if let Some(ref mut p) = current_p {
                                let in_bg = p.is_background
                                    || span.role.as_deref() == Some("x-bg")
                                    || span_stack.iter().any(|s| s.role.as_deref() == Some("x-bg"));
                                let in_roman = span.role.as_deref() == Some("x-roman")
                                    || span_stack
                                        .iter()
                                        .any(|s| s.role.as_deref() == Some("x-roman"));

                                if in_roman {
                                    let trimmed = span.text.trim();
                                    if !trimmed.is_empty() {
                                        match p.romanized {
                                            Some(ref mut r) => {
                                                r.push(' ');
                                                r.push_str(trimmed);
                                            }
                                            None => p.romanized = Some(trimmed.to_string()),
                                        }
                                    }
                                } else if let (Some(b), Some(end)) = (span.begin_ms, span.end_ms) {
                                    if !span.text.is_empty() {
                                        has_syllables = true;
                                        let word = LyricsWord {
                                            text: span.text.clone(),
                                            start_ms: b,
                                            end_ms: end,
                                            is_background: in_bg,
                                        };
                                        if in_bg && !p.is_background {
                                            p.background_words.push(word);
                                        } else {
                                            p.words.push(word);
                                        }
                                    }
                                } else if !span.text.trim().is_empty() {
                                    if in_bg && !p.is_background {
                                        let bg_start = p.begin_ms.unwrap_or(0);
                                        let bg_end = p.end_ms.unwrap_or(bg_start);
                                        p.background_words.push(LyricsWord {
                                            text: span.text.trim().to_string(),
                                            start_ms: bg_start,
                                            end_ms: bg_end,
                                            is_background: true,
                                        });
                                    } else {
                                        p.plain_text.push_str(&span.text);
                                    }
                                }
                            }
                        }
                    } else if local == b"p" {
                        if let Some(mut p) = current_p.take() {
                            span_stack.clear();
                            if let Some(last) = p.words.last_mut() {
                                let trimmed = last.text.trim_end().to_string();
                                last.text = trimmed;
                            }
                            if let Some(last_bg) = p.background_words.last_mut() {
                                let trimmed = last_bg.text.trim_end().to_string();
                                last_bg.text = trimmed;
                            }
                            let text = if !p.words.is_empty() {
                                p.words.iter().map(|w| w.text.as_str()).collect::<String>()
                            } else {
                                p.plain_text.trim().to_string()
                            };
                            let text = text.trim().to_string();
                            if !text.is_empty() || !p.background_words.is_empty() {
                                lines.push(LyricsLine {
                                    text,
                                    start_ms: p.begin_ms,
                                    end_ms: p.end_ms,
                                    words: p.words,
                                    background_words: p.background_words,
                                    romanized: p.romanized,
                                    is_background: p.is_background,
                                    alignment: p.alignment,
                                });
                            }
                        }
                    }
                }
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }

        let kind = if has_syllables {
            LyricsKind::Syllable
        } else if lines.iter().any(|l| l.start_ms.is_some()) {
            LyricsKind::Line
        } else {
            LyricsKind::Static
        };

        let start_time_ms = lines.first().and_then(|l| l.start_ms);
        let end_time_ms = lines.iter().filter_map(|l| l.end_ms).max();

        Ok(SpicyLyrics {
            kind,
            source: source.to_string(),
            lines,
            raw: xml.to_string(),
            start_time_ms,
            end_time_ms,
            song_writers: Vec::new(),
            uploader_name: None,
        })
    }

    /// Parses standard (`[mm:ss.xx]`) and enhanced (`<mm:ss.xx>`) LRC lyrics with `[offset:+/-ms]`.
    pub fn parse_lrc(lrc: &str, source: &str) -> SpicyLyrics {
        let mut offset_ms: i64 = 0;
        for raw_line in lrc.lines() {
            if let Some(parsed_off) = parse_lrc_offset_ms(raw_line) {
                offset_ms = parsed_off;
                break;
            }
        }

        let mut parsed_lines: Vec<LyricsLine> = Vec::new();
        let mut has_words = false;

        for raw_line in lrc.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }

            let mut rest = line;
            let mut timestamps: Vec<i64> = Vec::new();
            while rest.starts_with('[') {
                let Some(close_idx) = rest.find(']') else {
                    break;
                };
                let tag = &rest[1..close_idx];
                if let Some(ms) = parse_timestamp_ms(tag) {
                    timestamps.push((ms + offset_ms).max(0));
                    rest = &rest[close_idx + 1..];
                } else {
                    // Metadata tag like [ar:Artist] or [ti:Title]
                    timestamps.clear();
                    rest = "";
                    break;
                }
            }

            if timestamps.is_empty() {
                continue;
            }

            let content = rest.trim();
            let (plain_text, words) = parse_enhanced_lrc_words(content, offset_ms);
            if !words.is_empty() {
                has_words = true;
            }

            for ts in timestamps {
                let mut line_words = words.clone();
                if let Some(last) = line_words.last_mut() {
                    if last.end_ms <= last.start_ms {
                        last.end_ms = last.start_ms + 500;
                    }
                }
                parsed_lines.push(LyricsLine {
                    text: plain_text.clone(),
                    start_ms: Some(ts),
                    end_ms: None,
                    words: line_words,
                    background_words: Vec::new(),
                    romanized: None,
                    is_background: false,
                    alignment: None,
                });
            }
        }

        parsed_lines.sort_by_key(|l| l.start_ms.unwrap_or(0));
        for i in 0..parsed_lines.len() {
            if let Some(next_start) = parsed_lines.get(i + 1).and_then(|l| l.start_ms) {
                parsed_lines[i].end_ms = Some(next_start);
                if let Some(last_word) = parsed_lines[i].words.last_mut() {
                    if next_start > last_word.start_ms {
                        last_word.end_ms = next_start;
                    }
                }
            }
        }

        let kind = if has_words {
            LyricsKind::Syllable
        } else if !parsed_lines.is_empty() {
            LyricsKind::Line
        } else {
            LyricsKind::Static
        };

        let start_time_ms = parsed_lines.first().and_then(|l| l.start_ms);
        let end_time_ms = parsed_lines.iter().filter_map(|l| l.end_ms).max();

        SpicyLyrics {
            kind,
            source: source.to_string(),
            lines: parsed_lines,
            raw: lrc.to_string(),
            start_time_ms,
            end_time_ms,
            song_writers: Vec::new(),
            uploader_name: None,
        }
    }

    /// Parses unsynced plain-text lyrics.
    pub fn parse_plain(text: &str, source: &str) -> SpicyLyrics {
        let lines = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| LyricsLine {
                text: l.to_string(),
                start_ms: None,
                end_ms: None,
                words: Vec::new(),
                background_words: Vec::new(),
                romanized: None,
                is_background: false,
                alignment: None,
            })
            .collect();

        SpicyLyrics {
            kind: LyricsKind::Static,
            source: source.to_string(),
            lines,
            raw: text.to_string(),
            start_time_ms: None,
            end_time_ms: None,
            song_writers: Vec::new(),
            uploader_name: None,
        }
    }
}

#[derive(Default)]
struct TtmlParagraph {
    begin_ms: Option<i64>,
    end_ms: Option<i64>,
    is_background: bool,
    alignment: Option<String>,
    words: Vec<LyricsWord>,
    background_words: Vec<LyricsWord>,
    romanized: Option<String>,
    plain_text: String,
}

#[derive(Default)]
struct TtmlSpan {
    begin_ms: Option<i64>,
    end_ms: Option<i64>,
    role: Option<String>,
    text: String,
}

fn local_name(full: &[u8]) -> &[u8] {
    match full.iter().position(|&b| b == b':') {
        Some(idx) => &full[idx + 1..],
        None => full,
    }
}

fn has_lrc_timestamps(text: &str) -> bool {
    text.lines().any(|line| {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix('[') {
            if let Some(close) = rest.find(']') {
                return parse_timestamp_ms(&rest[..close]).is_some();
            }
        }
        false
    })
}

fn parse_lrc_offset_ms(line: &str) -> Option<i64> {
    let trimmed = line.trim();
    let open = trimmed.find('[')?;
    let close = trimmed[open + 1..].find(']')?;
    let tag = &trimmed[open + 1..open + 1 + close];
    let (k, v) = tag.split_once(':')?;
    if k.trim().eq_ignore_ascii_case("offset") {
        v.trim().parse::<i64>().ok()
    } else {
        None
    }
}

fn parse_enhanced_lrc_words(content: &str, offset_ms: i64) -> (String, Vec<LyricsWord>) {
    if !content.contains('<') || !content.contains('>') {
        return (content.to_string(), Vec::new());
    }

    let mut words: Vec<LyricsWord> = Vec::new();
    let mut plain = String::new();
    let mut rest = content;

    while let Some(open) = rest.find('<') {
        let before = &rest[..open];
        if !before.is_empty() {
            plain.push_str(before);
            if let Some(last) = words.last_mut() {
                last.text.push_str(before);
            }
        }
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('>') else {
            plain.push_str(&rest[open..]);
            break;
        };
        let tag = &after_open[..close];
        if let Some(raw_ms) = parse_timestamp_ms(tag) {
            let ms = (raw_ms + offset_ms).max(0);
            if let Some(prev) = words.last_mut() {
                prev.end_ms = ms;
            }
            words.push(LyricsWord {
                text: String::new(),
                start_ms: ms,
                end_ms: ms,
                is_background: false,
            });
            rest = &after_open[close + 1..];
        } else {
            plain.push_str(&rest[open..open + 1 + close + 1]);
            rest = &after_open[close + 1..];
        }
    }

    if !rest.is_empty() {
        plain.push_str(rest);
        if let Some(last) = words.last_mut() {
            last.text.push_str(rest);
        }
    }

    let words = words
        .into_iter()
        .filter(|w| !w.text.is_empty())
        .collect::<Vec<_>>();

    (plain.trim().to_string(), words)
}

fn seconds_to_ms(value: Option<&serde_json::Value>) -> Option<i64> {
    let val = value?;
    if let Some(n) = val.as_f64() {
        if n.is_finite() {
            return Some((n * 1000.0).round().max(0.0) as i64);
        }
    } else if let Some(s) = val.as_str() {
        if let Ok(n) = s.trim().parse::<f64>() {
            if n.is_finite() {
                return Some((n * 1000.0).round().max(0.0) as i64);
            }
        }
    }
    None
}

struct ParsedSpicySyllable {
    text: String,
    start_ms: i64,
    end_ms: i64,
    is_part_of_word: bool,
    romanized: Option<String>,
}

fn parse_spicy_syllable(obj: &serde_json::Map<String, serde_json::Value>) -> Option<ParsedSpicySyllable> {
    let text = obj.get("Text").and_then(|v| v.as_str())?.to_string();
    let start_ms = seconds_to_ms(obj.get("StartTime")).unwrap_or(0);
    let end_ms = seconds_to_ms(obj.get("EndTime")).unwrap_or(start_ms).max(start_ms);
    let is_part_of_word = obj
        .get("IsPartOfWord")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let romanized = obj
        .get("RomanizedText")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    Some(ParsedSpicySyllable {
        text,
        start_ms,
        end_ms,
        is_part_of_word,
        romanized,
    })
}

fn join_spicy_syllables_text<F>(syllables: &[ParsedSpicySyllable], selector: F) -> String
where
    F: Fn(&ParsedSpicySyllable) -> &str,
{
    let mut out = String::new();
    for i in 0..syllables.len() {
        let part = selector(&syllables[i]);
        if part.is_empty() {
            continue;
        }
        out.push_str(part);
        if !syllables[i].is_part_of_word
            && i + 1 < syllables.len()
            && !part.ends_with(' ')
            && !selector(&syllables[i + 1]).starts_with(' ')
        {
            out.push(' ');
        }
    }
    out.trim_end().to_string()
}

fn parse_spicy_content_item(
    obj: &serde_json::Map<String, serde_json::Value>,
    parent_kind: LyricsKind,
    is_background: bool,
) -> Option<LyricsLine> {
    let opposite_aligned = obj
        .get("OppositeAligned")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let main_obj = obj.get("Lead").and_then(|v| v.as_object()).unwrap_or(obj);

    let raw_syllables = main_obj
        .get("Syllables")
        .or_else(|| main_obj.get("Words"))
        .and_then(|v| v.as_array());
    let syllables: Vec<ParsedSpicySyllable> = raw_syllables
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_object().and_then(parse_spicy_syllable))
                .collect()
        })
        .unwrap_or_default();

    let explicit_text = main_obj
        .get("Text")
        .and_then(|v| v.as_str())
        .map(|s| s.trim_end())
        .filter(|s| !s.is_empty());
    let text = match explicit_text {
        Some(t) => t.to_string(),
        None if !syllables.is_empty() => join_spicy_syllables_text(&syllables, |s| &s.text),
        None => String::new(),
    };

    let explicit_romanized = main_obj
        .get("RomanizedText")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let romanized = explicit_romanized.or_else(|| {
        if syllables.iter().any(|s| s.romanized.is_some()) {
            let joined = join_spicy_syllables_text(&syllables, |s| {
                s.romanized.as_deref().unwrap_or("")
            });
            let trimmed = joined.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        } else {
            None
        }
    });

    let mut background_words: Vec<LyricsWord> = Vec::new();
    if let Some(bg_arr) = obj.get("Background").and_then(|v| v.as_array()) {
        for bg_item in bg_arr {
            if let Some(bg_map) = bg_item.as_object() {
                if let Some(bg_line) = parse_spicy_content_item(bg_map, parent_kind, true) {
                    if !bg_line.words.is_empty() {
                        background_words.extend(bg_line.words);
                    } else if !bg_line.text.is_empty() {
                        let start_ms = bg_line.start_ms.unwrap_or(0);
                        let end_ms = bg_line.end_ms.unwrap_or(start_ms);
                        background_words.push(LyricsWord {
                            text: bg_line.text,
                            start_ms,
                            end_ms,
                            is_background: true,
                        });
                    }
                }
            }
        }
    }

    if text.is_empty() && syllables.is_empty() && background_words.is_empty() {
        return None;
    }

    let start_ms = seconds_to_ms(main_obj.get("StartTime"))
        .or_else(|| seconds_to_ms(obj.get("StartTime")))
        .or_else(|| syllables.first().map(|s| s.start_ms))
        .unwrap_or(0);
    let end_ms = seconds_to_ms(main_obj.get("EndTime"))
        .or_else(|| seconds_to_ms(obj.get("EndTime")))
        .or_else(|| syllables.last().map(|s| s.end_ms))
        .unwrap_or(start_ms)
        .max(start_ms);

    let words: Vec<LyricsWord> = if parent_kind == LyricsKind::Syllable || !syllables.is_empty() {
        let len = syllables.len();
        syllables
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                // Preserve trailing space for whole words so frontend word-grouping splits properly
                let mut w_text = s.text;
                if !s.is_part_of_word && !w_text.ends_with(' ') && i + 1 < len {
                    w_text.push(' ');
                }
                LyricsWord {
                    text: w_text,
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                    is_background,
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    Some(LyricsLine {
        text,
        start_ms: if parent_kind == LyricsKind::Static {
            None
        } else {
            Some(start_ms)
        },
        end_ms: if parent_kind == LyricsKind::Static {
            None
        } else {
            Some(end_ms)
        },
        words,
        background_words,
        romanized,
        is_background,
        alignment: if opposite_aligned {
            Some("right".to_string())
        } else {
            None
        },
    })
}

/// Parses TTML or LRC timestamps (`HH:MM:SS.mmm`, `MM:SS.xx`, `SS.mmm`, `12.3s`, `1234ms`).
pub fn parse_timestamp_ms(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(ms_str) = s.strip_suffix("ms") {
        return ms_str.trim().parse::<f64>().ok().map(|v| v.round() as i64);
    }
    if let Some(s_str) = s.strip_suffix('s') {
        return s_str
            .trim()
            .parse::<f64>()
            .ok()
            .map(|v| (v * 1000.0).round() as i64);
    }

    let parts: Vec<&str> = s.split(':').collect();
    match parts.len() {
        1 => parts[0]
            .parse::<f64>()
            .ok()
            .map(|sec| (sec * 1000.0).round() as i64),
        2 => {
            let mins: i64 = parts[0].parse().ok()?;
            let secs: f64 = parts[1].parse().ok()?;
            Some(mins * 60_000 + (secs * 1000.0).round() as i64)
        }
        3 => {
            let hrs: i64 = parts[0].parse().ok()?;
            let mins: i64 = parts[1].parse().ok()?;
            let secs: f64 = parts[2].parse().ok()?;
            Some(hrs * 3_600_000 + mins * 60_000 + (secs * 1000.0).round() as i64)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_timestamp_formats() {
        assert_eq!(parse_timestamp_ms("01:23.45"), Some(83_450));
        assert_eq!(parse_timestamp_ms("00:01:02.500"), Some(62_500));
        assert_eq!(parse_timestamp_ms("12.34s"), Some(12_340));
        assert_eq!(parse_timestamp_ms("500ms"), Some(500));
        assert_eq!(parse_timestamp_ms("ar:Artist"), None);
    }

    #[test]
    fn test_parse_ttml_syllable_bg_and_romanized() {
        let ttml = r#"
        <tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">
          <body>
            <div>
              <p begin="00:00:10.000" end="00:00:13.500" ttm:agent="v1">
                <span begin="00:00:10.000" end="00:00:10.800">Hello </span>
                <span begin="00:00:10.800" end="00:00:12.000">world</span>
                <span ttm:role="x-bg"><span begin="00:00:12.100" end="00:00:13.200">(ooh)</span></span>
                <span ttm:role="x-roman">he-lo wo-rld</span>
              </p>
            </div>
          </body>
        </tt>
        "#;

        let parsed = SpicyLyricsParser::parse_auto(ttml, "spicy-api");
        assert_eq!(parsed.kind, LyricsKind::Syllable);
        assert_eq!(parsed.lines.len(), 1);
        let line = &parsed.lines[0];
        assert_eq!(line.text, "Hello world");
        assert_eq!(line.start_ms, Some(10_000));
        assert_eq!(line.end_ms, Some(13_500));
        assert_eq!(line.alignment.as_deref(), Some("left"));
        assert_eq!(line.words.len(), 2);
        assert_eq!(line.background_words.len(), 1);
        assert_eq!(line.background_words[0].text, "(ooh)");
        assert!(line.background_words[0].is_background);
        assert_eq!(line.romanized.as_deref(), Some("he-lo wo-rld"));
    }

    #[test]
    fn test_parse_enhanced_lrc_and_standard_lrc() {
        let enhanced = "[ti:Test]\n[00:05.00]<00:05.00>Wake <00:05.50>up <00:06.20>now\n[00:10.00]Second line";
        let parsed = SpicyLyricsParser::parse_auto(enhanced, "sidecar");
        assert_eq!(parsed.kind, LyricsKind::Syllable);
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].text, "Wake up now");
        assert_eq!(parsed.lines[0].end_ms, Some(10_000));
        assert_eq!(parsed.lines[0].words.len(), 3);
        assert_eq!(parsed.lines[0].words[0].start_ms, 5000);
        assert_eq!(parsed.lines[0].words[0].end_ms, 5500);
        assert_eq!(parsed.lines[0].words[2].end_ms, 10_000);

        let standard = "[00:01.00][00:20.00]Chorus line\n[00:05.00]Verse line";
        let parsed_std = SpicyLyricsParser::parse_lrc(standard, "sidecar");
        assert_eq!(parsed_std.kind, LyricsKind::Line);
        assert_eq!(parsed_std.lines.len(), 3);
        assert_eq!(parsed_std.lines[0].start_ms, Some(1000));
        assert_eq!(parsed_std.lines[1].start_ms, Some(5000));
        assert_eq!(parsed_std.lines[2].start_ms, Some(20_000));
    }

    #[test]
    fn test_parse_plain_text_fallback() {
        let plain = "First line\n\nSecond line\n";
        let parsed = SpicyLyricsParser::parse_auto(plain, "embedded");
        assert_eq!(parsed.kind, LyricsKind::Static);
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].start_ms, None);
    }

    #[test]
    fn test_parse_spicy_json_syllable_with_lead_and_background() {
        let json = r#"{
            "source": "AppleMusic",
            "Body": {
                "Type": "Syllable",
                "StartTime": 10.5,
                "EndTime": 15.25,
                "Content": [
                    {
                        "Type": "Vocal",
                        "OppositeAligned": true,
                        "Lead": {
                            "StartTime": 10.5,
                            "EndTime": 14.0,
                            "Syllables": [
                                { "Text": "Hel", "StartTime": 10.5, "EndTime": 11.0, "IsPartOfWord": true, "RomanizedText": "he" },
                                { "Text": "lo", "StartTime": 11.0, "EndTime": 11.8, "IsPartOfWord": false, "RomanizedText": "lo" },
                                { "Text": "world", "StartTime": 12.0, "EndTime": 13.5, "IsPartOfWord": false, "RomanizedText": "w" }
                            ]
                        },
                        "Background": [
                            {
                                "StartTime": 13.6,
                                "EndTime": 15.0,
                                "Text": "(yeah)",
                                "Syllables": [
                                    { "Text": "(yeah)", "StartTime": 13.6, "EndTime": 15.0, "IsPartOfWord": false }
                                ]
                            }
                        ]
                    }
                ]
            }
        }"#;

        let parsed = SpicyLyricsParser::parse_auto(json, "SpicyLyrics");
        assert_eq!(parsed.kind, LyricsKind::Syllable);
        assert_eq!(parsed.source, "AppleMusic");
        assert_eq!(parsed.lines.len(), 1);
        let line = &parsed.lines[0];
        assert_eq!(line.text, "Hello world");
        assert_eq!(line.start_ms, Some(10_500));
        assert_eq!(line.end_ms, Some(14_000));
        assert_eq!(line.alignment.as_deref(), Some("right"));
        assert_eq!(line.romanized.as_deref(), Some("helo w"));
        assert_eq!(line.words.len(), 3);
        assert_eq!(line.words[0].text, "Hel");
        assert_eq!(line.words[1].text, "lo ");
        assert_eq!(line.words[2].text, "world");
        assert_eq!(line.background_words.len(), 1);
        assert_eq!(line.background_words[0].text, "(yeah)");
        assert!(line.background_words[0].is_background);
    }

    #[test]
    fn test_parse_spicy_json_line_and_static() {
        let line_json = r#"{
            "Body": {
                "Type": "Line",
                "Content": [
                    { "StartTime": 5.0, "EndTime": 8.0, "Text": "Second" },
                    { "StartTime": 1.0, "EndTime": 4.0, "Text": "First" }
                ]
            }
        }"#;
        let parsed = SpicyLyricsParser::parse_spicy_json(line_json, "SpicyLyrics").unwrap();
        assert_eq!(parsed.kind, LyricsKind::Line);
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].text, "First");
        assert_eq!(parsed.lines[0].start_ms, Some(1000));
        assert_eq!(parsed.lines[1].text, "Second");

        let static_json = r#"{
            "Body": {
                "Type": "Static",
                "Content": [
                    { "Text": "Line A" },
                    { "Text": "Line B" }
                ]
            }
        }"#;
        let parsed_static = SpicyLyricsParser::parse_spicy_json(static_json, "SpicyLyrics").unwrap();
        assert_eq!(parsed_static.kind, LyricsKind::Static);
        assert_eq!(parsed_static.lines[0].start_ms, None);
        assert_eq!(parsed_static.lines[1].text, "Line B");
    }

    #[test]
    fn test_lrc_offset_and_ttml_inter_span_whitespace_and_agent_and_spicy_credits() {
        let lrc = "[offset:+500]\n[00:01.00]<00:01.00>Hi <00:01.50>there\n[00:03.00]Next";
        let parsed_lrc = SpicyLyricsParser::parse_lrc(lrc, "LRC");
        assert_eq!(parsed_lrc.lines[0].start_ms, Some(1500));
        assert_eq!(parsed_lrc.lines[0].words[0].start_ms, 1500);
        assert_eq!(parsed_lrc.lines[0].words[1].start_ms, 2000);
        assert_eq!(parsed_lrc.lines[1].start_ms, Some(3500));

        let ttml = r#"
        <tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">
          <body>
            <div>
              <p begin="00:00:02.000" end="00:00:05.000" ttm:agent="v3">
                <span begin="00:00:02.000" end="00:00:02.500">Good</span> <span begin="00:00:02.500" end="00:00:03.000">day</span>
                <span ttm:role="x-bg"><span begin="00:00:03.100" end="00:00:03.500">oh</span> <span begin="00:00:03.500" end="00:00:04.000">yeah</span></span>
              </p>
            </div>
          </body>
        </tt>
        "#;
        let parsed_ttml = SpicyLyricsParser::parse_ttml(ttml, "TTML").unwrap();
        let line = &parsed_ttml.lines[0];
        assert_eq!(line.alignment.as_deref(), Some("right"));
        assert_eq!(line.words[0].text, "Good ");
        assert_eq!(line.words[1].text, "day");
        assert_eq!(line.text, "Good day");
        assert_eq!(line.background_words.len(), 2);
        assert_eq!(line.background_words[0].text, "oh ");
        assert_eq!(line.background_words[1].text, "yeah");

        let json = r#"{
            "source": "SpicyLyrics",
            "Body": {
                "Type": "Line",
                "StartTime": 1.2,
                "EndTime": 9.8,
                "SongWriters": ["Alice", "Bob"],
                "UploadAttribution": { "Uploader": { "username": "umimuko_fan" } },
                "Content": [
                    { "StartTime": 1.2, "EndTime": 4.0, "Text": "Sing" }
                ]
            }
        }"#;
        let parsed_json = SpicyLyricsParser::parse_spicy_json(json, "SpicyLyrics").unwrap();
        assert_eq!(parsed_json.start_time_ms, Some(1200));
        assert_eq!(parsed_json.end_time_ms, Some(9800));
        assert_eq!(parsed_json.song_writers, vec!["Alice", "Bob"]);
        assert_eq!(parsed_json.uploader_name.as_deref(), Some("umimuko_fan"));
    }

    #[test]
    fn test_lrc_negative_offset_clamps_to_zero_and_multi_timestamp_expands() {
        let lrc = "[offset:-5000]\n[00:02.00][00:10.00] Chorus line\n";
        let parsed = SpicyLyricsParser::parse_lrc(lrc, "LRC");
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].start_ms, Some(0));
        assert_eq!(parsed.lines[1].start_ms, Some(5000));
        assert_eq!(parsed.lines[0].text, "Chorus line");
    }

    #[test]
    fn test_parse_auto_handles_empty_and_plain_text() {
        assert!(SpicyLyricsParser::parse_auto("   \n  ", "test").lines.is_empty());
        let plain = SpicyLyricsParser::parse_auto("Line one\nLine two", "embedded");
        assert_eq!(plain.kind, LyricsKind::Static);
        assert_eq!(plain.lines.len(), 2);
    }
}
