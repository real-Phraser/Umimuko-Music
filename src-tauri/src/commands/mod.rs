pub mod audio;
pub mod library;
pub mod lyrics;
pub mod settings;
pub mod window;

pub use audio::*;
pub use library::*;
pub use lyrics::*;
pub use settings::*;
pub use window::*;

use crate::audio::engine::{AudioEngine, PlaybackStatus};
use crate::audio::queue::{RepeatMode, TrackRef};
use crate::library::artwork::ArtworkError;
use crate::library::db::{Database, DbError, TrackRecord};
use crate::library::metadata::MetadataError;
use crate::lyrics::service::SpicyLyricsService;
use crate::os::media_session::MediaSession;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use thiserror::Error;

// ---------------------------------------------------------------------------
// Structured IPC / Command Error
// ---------------------------------------------------------------------------

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Db(#[from] DbError),

    #[error(transparent)]
    Metadata(#[from] MetadataError),

    #[error(transparent)]
    Artwork(#[from] ArtworkError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("{context}: {source}")]
    IoWithContext {
        context: String,
        #[source]
        source: std::io::Error,
    },

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Invalid cover art base64: {0}")]
    Base64(#[from] base64::DecodeError),

    #[error(transparent)]
    Tauri(#[from] tauri::Error),

    #[error("{context}: {source}")]
    TaskJoin {
        context: &'static str,
        #[source]
        source: tokio::task::JoinError,
    },

    #[error("Track not found: {0}")]
    TrackNotFound(String),

    #[error("Playlist not found: {0}")]
    PlaylistNotFound(String),

    #[error("{0} window not found")]
    WindowNotFound(String),

    #[error("{0}")]
    InvalidPath(String),

    #[error("{0}")]
    Validation(String),

    #[error("{0}")]
    Forbidden(String),

    #[error("Audio engine is unavailable")]
    AudioEngineUnavailable,

    #[error("No artwork found from iTunes, Deezer, or MusicBrainz")]
    CoverArtNotFound,

    #[error("{0}")]
    DriveUnlock(String),
}

impl AppError {
    /// Returns a stable machine-readable category code for diagnostics and tests.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Db(_) => "db_error",
            Self::Metadata(_) => "metadata_error",
            Self::Artwork(_) => "artwork_error",
            Self::Io(_) | Self::IoWithContext { .. } => "io_error",
            Self::Json(_) => "serialization_error",
            Self::Base64(_) => "invalid_base64",
            Self::Tauri(_) => "tauri_error",
            Self::TaskJoin { .. } => "task_failed",
            Self::TrackNotFound(_) => "track_not_found",
            Self::PlaylistNotFound(_) => "playlist_not_found",
            Self::WindowNotFound(_) => "window_not_found",
            Self::InvalidPath(_) => "invalid_path",
            Self::Validation(_) => "validation_error",
            Self::Forbidden(_) => "forbidden",
            Self::AudioEngineUnavailable => "audio_engine_unavailable",
            Self::CoverArtNotFound => "cover_art_not_found",
            Self::DriveUnlock(_) => "drive_unlock_failed",
        }
    }
}

/// Serialize `AppError` as its `Display` string so Tauri IPC preserves the
/// existing `string` rejection contract expected by `src/api/tauri.ts` and dialogs.
impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;

// ---------------------------------------------------------------------------
// Shared DTOs & Application State
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackDto {
    pub id: String,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub year: Option<i32>,
    pub track_num: Option<i32>,
    pub disc_num: Option<i32>,
    pub duration_ms: i64,
    pub artwork_path: Option<String>,
    pub accent_color: Option<String>,
    pub added_at: i64,
    pub file_size: i64,
    pub modified_at: i64,
    pub liked: bool,
    pub play_count: i64,
    pub last_played_at: Option<i64>,
}

#[derive(Default)]
pub struct QueueCache {
    pub tracks: Vec<TrackRef>,
    pub keys: Vec<u64>,
    pub shuffle_order: Vec<usize>,
    pub current_index: Option<usize>,
    pub repeat_mode: RepeatMode,
    pub shuffled: bool,
}

#[derive(Debug, Clone)]
pub enum SleepTimerMode {
    Duration { deadline: Instant },
    EndOfTrack { track_id: String },
}

#[derive(Debug, Clone, Default)]
pub struct SleepTimerRuntime {
    pub active: bool,
    pub mode: Option<SleepTimerMode>,
    pub fadeout_enabled: bool,
    pub is_fading: bool,
    pub initial_volume: Option<u8>,
    pub remaining_ms: u64,
}

pub struct AppState {
    pub db: Arc<Mutex<Database>>,
    pub engine: Option<Arc<AudioEngine>>,
    pub media_session: Arc<Mutex<Option<MediaSession>>>,
    pub lyrics_service: SpicyLyricsService,
    pub cache_root: PathBuf,
    pub sleep_timer: Arc<Mutex<SleepTimerRuntime>>,
    pub queue_cache: Arc<Mutex<QueueCache>>,
    pub scan_in_progress: Arc<AtomicBool>,
}

impl AppState {
    pub fn sleep_timer_remaining_ms(&self) -> Option<u64> {
        sleep_remaining_ms(&self.sleep_timer)
    }

    pub fn current_playback_state(&self) -> PlaybackStateDto {
        let sleep_ms = self.sleep_timer_remaining_ms();
        let db = lock_unpoisoned(&self.db);
        if let Some(ref engine) = self.engine {
            let snap = engine.snapshot();
            snapshot_to_playback_dto(&db, &snap, sleep_ms)
        } else {
            PlaybackStateDto {
                status: PlaybackStatus::Stopped,
                current_track_id: None,
                current_track: None,
                position_ms: 0,
                duration_ms: 0,
                volume: 0.8,
                muted: false,
                shuffle: false,
                repeat: RepeatModeDto::Off,
                sleep_timer_remaining_ms: sleep_ms,
            }
        }
    }

    pub fn current_queue_snapshot(&self) -> QueueSnapshotDto {
        let qc = lock_unpoisoned(&self.queue_cache);
        let db = lock_unpoisoned(&self.db);
        queue_cache_to_dto(&db, &qc)
    }
}

// ---------------------------------------------------------------------------
// Shared Helpers
// ---------------------------------------------------------------------------

pub(crate) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn sleep_remaining_ms(timer: &Arc<Mutex<SleepTimerRuntime>>) -> Option<u64> {
    let guard = timer.lock().ok()?;
    if !guard.active {
        return None;
    }
    match guard.mode {
        Some(SleepTimerMode::Duration { deadline }) => {
            let now = Instant::now();
            if deadline > now {
                Some(deadline.duration_since(now).as_millis() as u64)
            } else {
                Some(0)
            }
        }
        Some(SleepTimerMode::EndOfTrack { .. }) => Some(guard.remaining_ms),
        None => None,
    }
}

pub(crate) fn unix_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Canonicalizes a path and strips Windows verbatim `\\?\` prefixes so string comparisons
/// and database path prefixes remain consistent across platforms.
pub fn canonicalize_clean(path: &Path) -> std::io::Result<PathBuf> {
    let canonical = std::fs::canonicalize(path)?;
    #[cfg(windows)]
    {
        let s = canonical.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{rest}")));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return Ok(PathBuf::from(rest));
        }
    }
    Ok(canonical)
}

/// Validates and canonicalizes a user-supplied folder path, rejecting empty strings,
/// embedded NUL bytes, and non-directory targets.
pub fn sanitize_dir_path(raw: &str) -> AppResult<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidPath(
            "Folder path cannot be empty".to_string(),
        ));
    }
    if trimmed.contains('\0') {
        return Err(AppError::InvalidPath(
            "Folder path contains invalid NUL byte".to_string(),
        ));
    }
    let canonical = canonicalize_clean(Path::new(trimmed)).map_err(|source| {
        AppError::IoWithContext {
            context: format!("Invalid folder path '{trimmed}'"),
            source,
        }
    })?;
    if !canonical.is_dir() {
        return Err(AppError::InvalidPath(format!(
            "Path is not a directory: {}",
            canonical.display()
        )));
    }
    Ok(canonical)
}

pub fn track_record_to_ref(t: &TrackRecord) -> TrackRef {
    TrackRef {
        id: t.id.clone(),
        path: t.path.clone(),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        duration_ms: t.duration_ms.max(0) as u64,
        artwork_path: t.artwork_path.clone(),
    }
}

pub(crate) fn track_ref_to_fallback_dto(t: &TrackRef) -> TrackDto {
    TrackDto {
        id: t.id.clone(),
        path: t.path.clone(),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        album_artist: t.artist.clone(),
        genre: String::new(),
        year: None,
        track_num: None,
        disc_num: None,
        duration_ms: t.duration_ms as i64,
        artwork_path: t.artwork_path.clone(),
        accent_color: None,
        added_at: 0,
        file_size: 0,
        modified_at: 0,
        liked: false,
        play_count: 0,
        last_played_at: None,
    }
}

fn load_play_stats_map(db: &Database) -> HashMap<String, (i64, Option<i64>)> {
    let mut map = HashMap::new();
    if let Ok(mut stmt) = db.connection().prepare(
        "SELECT track_id, COUNT(*), MAX(played_at) FROM play_history WHERE skipped = 0 GROUP BY track_id",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<i64>>(2)?,
            ))
        }) {
            for row in rows.flatten() {
                map.insert(row.0, (row.1, row.2));
            }
        }
    }
    map
}

pub fn hydrate_tracks(db: &Database, records: &[TrackRecord]) -> Vec<TrackDto> {
    let liked_set: HashSet<String> = db
        .list_liked_track_ids()
        .unwrap_or_default()
        .into_iter()
        .collect();
    let stats = load_play_stats_map(db);
    records
        .iter()
        .map(|r| {
            let (play_count, last_played_at) = stats.get(&r.id).copied().unwrap_or((0, None));
            TrackDto {
                id: r.id.clone(),
                path: r.path.clone(),
                title: r.title.clone(),
                artist: r.artist.clone(),
                album: r.album.clone(),
                album_artist: r.album_artist.clone(),
                genre: r.genre.clone(),
                year: r.year,
                track_num: r.track_num,
                disc_num: r.disc_num,
                duration_ms: r.duration_ms,
                artwork_path: r.artwork_path.clone(),
                accent_color: r.accent_color.clone(),
                added_at: r.added_at,
                file_size: r.file_size,
                modified_at: r.modified_at,
                liked: liked_set.contains(&r.id),
                play_count,
                last_played_at,
            }
        })
        .collect()
}

pub fn hydrate_track(db: &Database, record: &TrackRecord) -> TrackDto {
    let liked = db.is_track_liked(&record.id).unwrap_or(false);
    let (play_count, last_played_at) = db
        .connection()
        .query_row(
            "SELECT COUNT(*), MAX(played_at) FROM play_history WHERE track_id = ?1 AND skipped = 0",
            rusqlite::params![record.id],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)),
        )
        .unwrap_or((0, None));
    TrackDto {
        id: record.id.clone(),
        path: record.path.clone(),
        title: record.title.clone(),
        artist: record.artist.clone(),
        album: record.album.clone(),
        album_artist: record.album_artist.clone(),
        genre: record.genre.clone(),
        year: record.year,
        track_num: record.track_num,
        disc_num: record.disc_num,
        duration_ms: record.duration_ms,
        artwork_path: record.artwork_path.clone(),
        accent_color: record.accent_color.clone(),
        added_at: record.added_at,
        file_size: record.file_size,
        modified_at: record.modified_at,
        liked,
        play_count,
        last_played_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_dir_path_validation() {
        assert!(sanitize_dir_path("").is_err());
        assert!(sanitize_dir_path("   ").is_err());
        assert!(sanitize_dir_path("/tmp/bad\0path").is_err());
        let tmp = std::env::temp_dir();
        assert!(sanitize_dir_path(&tmp.to_string_lossy()).is_ok());
    }

    #[test]
    fn test_app_error_variants_and_json_serialization() {
        let not_found = AppError::TrackNotFound("trk-1".to_string());
        assert_eq!(not_found.code(), "track_not_found");
        assert_eq!(not_found.to_string(), "Track not found: trk-1");
        assert_eq!(
            serde_json::to_string(&not_found).unwrap(),
            "\"Track not found: trk-1\""
        );

        let engine_err = AppError::AudioEngineUnavailable;
        assert_eq!(engine_err.code(), "audio_engine_unavailable");
        assert_eq!(
            serde_json::to_string(&engine_err).unwrap(),
            "\"Audio engine is unavailable\""
        );

        let io_err: AppError = std::io::Error::new(std::io::ErrorKind::NotFound, "missing").into();
        assert_eq!(io_err.code(), "io_error");

        let db_err: AppError = DbError::NoAppDataDir.into();
        assert_eq!(db_err.code(), "db_error");
        assert_eq!(
            db_err.to_string(),
            "Could not resolve platform app data directory"
        );
    }
}
