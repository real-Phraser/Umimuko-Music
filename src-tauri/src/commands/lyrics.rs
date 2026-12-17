use super::settings::load_app_settings;
use super::{lock_unpoisoned, AppError, AppResult, AppState};
use crate::library::db::Database;
use crate::lyrics::parser::{LyricsKind, SpicyLyrics as ParsedLyrics};
use crate::lyrics::service::{LyricsQuery, LyricsSourcePreference};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::State;

// ---------------------------------------------------------------------------
// Lyrics DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricWordDto {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_background: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLineDto {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<Vec<LyricWordDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub romanized: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_instrumental: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opposite_aligned: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpicyLyricsDto {
    pub track_id: String,
    #[serde(rename = "type")]
    pub lyrics_type: String,
    pub source: String,
    pub lines: Vec<LyricLineDto>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub song_writers: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uploader_name: Option<String>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn build_lyrics_query(db: &Database, track_id: &str) -> AppResult<LyricsQuery> {
    let rec = db
        .get_track_by_id(track_id)?
        .ok_or_else(|| AppError::TrackNotFound(track_id.to_string()))?;
    let settings = load_app_settings(db);
    let source_preference = if settings.lyrics_source.eq_ignore_ascii_case("metadata") {
        LyricsSourcePreference::Metadata
    } else {
        LyricsSourcePreference::Spicy
    };
    Ok(LyricsQuery {
        title: rec.title,
        artist: rec.artist,
        album: if rec.album.is_empty() {
            None
        } else {
            Some(rec.album)
        },
        duration_ms: Some(rec.duration_ms),
        track_path: Some(PathBuf::from(rec.path)),
        embedded_lyrics: None,
        api_key: if settings.spicy_lyrics_api_key.is_empty() {
            None
        } else {
            Some(settings.spicy_lyrics_api_key)
        },
        source_preference,
    })
}

pub(crate) fn convert_parsed_lyrics(
    track_id: String,
    parsed: Option<ParsedLyrics>,
) -> SpicyLyricsDto {
    let Some(lyrics) = parsed else {
        return SpicyLyricsDto {
            track_id,
            lyrics_type: "none".to_string(),
            source: "None".to_string(),
            lines: Vec::new(),
            song_writers: Vec::new(),
            uploader_name: None,
        };
    };

    let lyrics_type = match lyrics.kind {
        LyricsKind::Syllable => "syllable",
        LyricsKind::Line => "line",
        LyricsKind::Static => "plain",
    }
    .to_string();

    let lines = lyrics
        .lines
        .into_iter()
        .map(|l| {
            let start_ms = l.start_ms.unwrap_or(0);
            let end_ms = l.end_ms.unwrap_or(start_ms + 3000);
            let mut all_words: Vec<LyricWordDto> = l
                .words
                .into_iter()
                .map(|w| LyricWordDto {
                    text: w.text,
                    start_ms: w.start_ms,
                    end_ms: w.end_ms,
                    is_background: if w.is_background { Some(true) } else { None },
                })
                .collect();
            for bw in l.background_words {
                all_words.push(LyricWordDto {
                    text: bw.text,
                    start_ms: bw.start_ms,
                    end_ms: bw.end_ms,
                    is_background: Some(true),
                });
            }
            let words = if all_words.is_empty() {
                None
            } else {
                Some(all_words)
            };
            let is_instrumental = if l.text.trim() == "•••" || l.text.trim().is_empty() {
                Some(true)
            } else {
                None
            };
            let opposite_aligned = if l.alignment.as_deref() == Some("right") {
                Some(true)
            } else {
                None
            };
            LyricLineDto {
                start_ms,
                end_ms,
                text: l.text,
                words,
                romanized: l.romanized,
                is_instrumental,
                opposite_aligned,
            }
        })
        .collect();

    SpicyLyricsDto {
        track_id,
        lyrics_type,
        source: lyrics.source,
        lines,
        song_writers: lyrics.song_writers,
        uploader_name: lyrics.uploader_name,
    }
}

// ---------------------------------------------------------------------------
// Lyrics Commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn clear_lyrics_cache(state: State<'_, AppState>) -> AppResult<()> {
    state.lyrics_service.clear_cache();
    Ok(())
}

#[tauri::command]
pub async fn get_lyrics(
    state: State<'_, AppState>,
    track_id: String,
) -> AppResult<SpicyLyricsDto> {
    let query = {
        let db = lock_unpoisoned(&state.db);
        build_lyrics_query(&db, &track_id)?
    };
    let parsed = state.lyrics_service.fetch_lyrics(&query).await;
    Ok(convert_parsed_lyrics(track_id, parsed))
}

#[tauri::command]
pub async fn refresh_lyrics(
    state: State<'_, AppState>,
    track_id: String,
) -> AppResult<SpicyLyricsDto> {
    let query = {
        let db = lock_unpoisoned(&state.db);
        build_lyrics_query(&db, &track_id)?
    };
    state.lyrics_service.invalidate_cache(&query);
    let parsed = state.lyrics_service.fetch_lyrics(&query).await;
    Ok(convert_parsed_lyrics(track_id, parsed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::parser::{LyricsLine, LyricsWord};

    #[test]
    fn test_convert_parsed_lyrics_handles_none_and_line_flags() {
        let empty = convert_parsed_lyrics("trk_1".to_string(), None);
        assert_eq!(empty.lyrics_type, "none");
        assert!(empty.lines.is_empty());

        let parsed = ParsedLyrics {
            kind: LyricsKind::Syllable,
            source: "SpicyLyrics".to_string(),
            lines: vec![
                LyricsLine {
                    start_ms: Some(1000),
                    end_ms: Some(2500),
                    text: "Hello".to_string(),
                    words: vec![LyricsWord {
                        text: "Hello".to_string(),
                        start_ms: 1000,
                        end_ms: 2000,
                        is_background: false,
                    }],
                    background_words: vec![LyricsWord {
                        text: "(oh)".to_string(),
                        start_ms: 2000,
                        end_ms: 2500,
                        is_background: true,
                    }],
                    romanized: None,
                    is_background: false,
                    alignment: Some("right".to_string()),
                },
                LyricsLine {
                    start_ms: Some(3000),
                    end_ms: None,
                    text: "•••".to_string(),
                    words: Vec::new(),
                    background_words: Vec::new(),
                    romanized: None,
                    is_background: false,
                    alignment: None,
                },
            ],
            raw: String::new(),
            start_time_ms: None,
            end_time_ms: None,
            song_writers: vec!["Writer".to_string()],
            uploader_name: Some("Uploader".to_string()),
        };

        let dto = convert_parsed_lyrics("trk_2".to_string(), Some(parsed));
        assert_eq!(dto.lyrics_type, "syllable");
        assert_eq!(dto.lines.len(), 2);
        assert_eq!(dto.lines[0].opposite_aligned, Some(true));
        assert_eq!(dto.lines[0].words.as_ref().map(|w| w.len()), Some(2));
        assert_eq!(dto.lines[1].is_instrumental, Some(true));
        assert_eq!(dto.lines[1].end_ms, 6000);
    }
}
