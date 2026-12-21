use super::settings::{load_app_settings, save_app_settings_to_db};
use super::{
    canonicalize_clean, hydrate_track, hydrate_tracks, lock_unpoisoned, sanitize_dir_path,
    track_record_to_ref, unix_now_ms, unix_now_secs, AppError, AppResult, AppState, TrackDto,
};
use crate::library::artwork::save_cover_to_cache;
use crate::library::cover_art::{save_as_folder_cover, CoverArtDownloader};
use crate::library::db::{Database, PlaylistRecord};
use crate::library::duplicates::{DuplicateDetector, DuplicateMatchKind};
use crate::library::metadata::{read_metadata, write_metadata, MetadataUpdate};
use crate::library::migration::resolve_pending_migration_fks;
use crate::library::scanner::{
    is_supported_audio_file, scan_folders_with_batches, SCAN_DB_BATCH_SIZE,
};
use crate::library::watcher::ScanFlagGuard;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;
use tauri::{AppHandle, Emitter, State};

const SETTINGS_KEY_PINNED: &str = "pinned_track_ids";
const SETTINGS_KEY_PINNED_PLAYLISTS: &str = "pinned_playlist_ids";
const SETTINGS_KEY_HOME_PINS: &str = "home_pins";

// ---------------------------------------------------------------------------
// Library, Tagging, Playlist, Duplicate & Stats DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryScanProgressDto {
    pub scanning: bool,
    pub scanned: usize,
    pub total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistDto {
    pub id: String,
    pub name: String,
    pub track_ids: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagUpdateInput {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub year: Option<i32>,
    pub track_num: Option<i32>,
    pub disc_num: Option<i32>,
    pub lyrics: Option<String>,
    pub cover_art_base64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackTagsDto {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub year: Option<i32>,
    pub track_num: Option<i32>,
    pub disc_num: Option<i32>,
    pub lyrics: String,
    pub artwork_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchedCoverArtDto {
    pub artwork_path: String,
    pub accent_color: String,
    pub image_base64: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HomePinDto {
    #[serde(rename = "type")]
    pub pin_type: String,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroupDto {
    pub id: String,
    pub reason: String,
    pub tracks: Vec<TrackDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopTrackStatDto {
    pub track: TrackDto,
    pub play_count: i64,
    pub total_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopArtistStatDto {
    pub artist: String,
    pub play_count: i64,
    pub total_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopAlbumStatDto {
    pub album: String,
    pub artist: String,
    pub artwork_path: Option<String>,
    pub accent_color: Option<String>,
    pub play_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentPlayDto {
    pub track: TrackDto,
    pub played_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListeningStatsDto {
    pub total_play_time_ms: i64,
    pub total_plays: i64,
    pub tracks_count: usize,
    pub top_tracks: Vec<TopTrackStatDto>,
    pub top_artists: Vec<TopArtistStatDto>,
    pub top_albums: Vec<TopAlbumStatDto>,
    pub recent_plays: Vec<RecentPlayDto>,
}

// ---------------------------------------------------------------------------
// Internal Helpers
// ---------------------------------------------------------------------------

fn playlist_record_to_dto(rec: PlaylistRecord, pinned_ids: &HashSet<String>) -> PlaylistDto {
    let pinned = if pinned_ids.contains(&rec.id) {
        Some(true)
    } else {
        None
    };
    PlaylistDto {
        id: rec.id,
        name: rec.name,
        track_ids: rec.track_ids,
        created_at: rec.created_at,
        updated_at: rec.updated_at,
        pinned,
    }
}

fn load_pinned_playlist_ids(db: &Database) -> HashSet<String> {
    db.get_setting(SETTINGS_KEY_PINNED_PLAYLISTS)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default()
        .into_iter()
        .collect()
}

fn find_playlist_dto(db: &Database, playlist_id: &str) -> AppResult<PlaylistDto> {
    let pinned_set = load_pinned_playlist_ids(db);
    let list = db.list_playlists()?;
    let pl = list
        .into_iter()
        .find(|p| p.id == playlist_id)
        .ok_or_else(|| AppError::PlaylistNotFound(playlist_id.to_string()))?;
    Ok(playlist_record_to_dto(pl, &pinned_set))
}

fn load_home_pins(db: &Database) -> Vec<HomePinDto> {
    let raw = db.get_setting(SETTINGS_KEY_HOME_PINS).ok().flatten();
    if let Some(s) = raw {
        if let Ok(pins) = serde_json::from_str::<Vec<HomePinDto>>(&s) {
            return pins;
        }
    }
    // Seed from legacy pinned_playlist_ids if home_pins has not been created yet
    db.get_setting(SETTINGS_KEY_PINNED_PLAYLISTS)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|id| HomePinDto {
            pin_type: "playlist".to_string(),
            id,
        })
        .collect()
}

fn save_home_pins(db: &Database, pins: &[HomePinDto]) -> AppResult<()> {
    let json = serde_json::to_string(pins)?;
    db.set_setting(SETTINGS_KEY_HOME_PINS, &json)?;
    let pl_ids: Vec<String> = pins
        .iter()
        .filter(|p| p.pin_type == "playlist")
        .map(|p| p.id.clone())
        .collect();
    let pl_json = serde_json::to_string(&pl_ids)?;
    db.set_setting(SETTINGS_KEY_PINNED_PLAYLISTS, &pl_json)?;
    Ok(())
}

fn prune_tracks_from_queue(app: &AppHandle, state: &AppState, removed_ids: &HashSet<String>) {
    if let Some(ref engine) = state.engine {
        let indices: Vec<usize> = {
            let qc = lock_unpoisoned(&state.queue_cache);
            qc.tracks
                .iter()
                .enumerate()
                .filter_map(|(i, t)| if removed_ids.contains(&t.id) { Some(i) } else { None })
                .collect()
        };
        if !indices.is_empty() {
            engine.remove_queue_indices(indices);
        }
    } else {
        {
            let mut qc = lock_unpoisoned(&state.queue_cache);
            qc.tracks.retain(|t| !removed_ids.contains(&t.id));
            if qc.tracks.is_empty() {
                qc.current_index = None;
            } else if let Some(idx) = qc.current_index {
                qc.current_index = Some(idx.min(qc.tracks.len() - 1));
            }
        }
        let q = state.current_queue_snapshot();
        let _ = app.emit("queue:updated", &q);
    }
}

// ---------------------------------------------------------------------------
// Library, Tagging, Pinning, Playlist, Duplicate & Stats Commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn get_tracks(state: State<'_, AppState>) -> AppResult<Vec<TrackDto>> {
    let db = lock_unpoisoned(&state.db);
    let records = db.list_tracks()?;
    Ok(hydrate_tracks(&db, &records))
}

async fn acquire_scan_guard(
    flag: &Arc<std::sync::atomic::AtomicBool>,
    poll_interval: std::time::Duration,
    timeout: std::time::Duration,
) -> AppResult<ScanFlagGuard> {
    if let Some(guard) = ScanFlagGuard::try_acquire(flag) {
        return Ok(guard);
    }
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(AppError::Validation(
                "Another library scan is already in progress. Please try again in a moment."
                    .to_string(),
            ));
        }
        tokio::time::sleep(poll_interval.min(remaining)).await;
        if let Some(guard) = ScanFlagGuard::try_acquire(flag) {
            return Ok(guard);
        }
    }
}

#[tauri::command]
pub async fn scan_folders(
    app: AppHandle,
    state: State<'_, AppState>,
    folders: Option<Vec<String>>,
) -> AppResult<Vec<TrackDto>> {
    // Wait until any in-flight background watcher scan releases the flag; never overlap scans.
    let _scan_guard = acquire_scan_guard(
        &state.scan_in_progress,
        std::time::Duration::from_millis(100),
        std::time::Duration::from_secs(30),
    )
    .await?;

    let (folder_paths, existing_signatures) = {
        let db = lock_unpoisoned(&state.db);
        let resolved: Vec<PathBuf> = match folders {
            Some(f) if !f.is_empty() => f
                .iter()
                .filter_map(|raw| sanitize_dir_path(raw).ok())
                .collect(),
            _ => db
                .list_folders()?
                .into_iter()
                .map(|r| PathBuf::from(r.path))
                .filter(|p| p.is_dir())
                .collect(),
        };
        let sigs = db.list_track_file_signatures()?;
        (resolved, sigs)
    };

    let _ = app.emit(
        "library:progress",
        LibraryScanProgressDto {
            scanning: true,
            scanned: 0,
            total: 0,
            current_file: Some("Scanning library...".to_string()),
        },
    );

    let db_arc = Arc::clone(&state.db);
    let cache_root = state.cache_root.clone();
    let app_for_scan = app.clone();

    let result = tokio::task::spawn_blocking(move || {
        scan_folders_with_batches(
            &existing_signatures,
            &folder_paths,
            &cache_root,
            SCAN_DB_BATCH_SIZE,
            |prog| {
                let _ = app_for_scan.emit(
                    "library:progress",
                    LibraryScanProgressDto {
                        scanning: true,
                        scanned: prog.scanned_files,
                        total: prog.total_files,
                        current_file: Some(prog.current_path),
                    },
                );
            },
            |batch| {
                let db = lock_unpoisoned(&db_arc);
                db.upsert_tracks_batch(batch)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            },
        )
    })
    .await
    .map_err(|source| AppError::TaskJoin {
        context: "Library scan task failed",
        source,
    })?;

    let tracks = {
        let db = lock_unpoisoned(&state.db);
        let _ = resolve_pending_migration_fks(&db);
        let records = db.list_tracks()?;
        hydrate_tracks(&db, &records)
    };

    let _ = app.emit(
        "library:progress",
        LibraryScanProgressDto {
            scanning: false,
            scanned: result.total_files,
            total: result.total_files,
            current_file: None,
        },
    );

    Ok(tracks)
}

#[tauri::command]
pub fn add_folder(state: State<'_, AppState>, path: String) -> AppResult<Vec<String>> {
    let canonical = sanitize_dir_path(&path)?;
    let clean_path = canonical.to_string_lossy().to_string();
    let drive_hint = crate::os::drives::probe_drive_hint(&clean_path);
    let db = lock_unpoisoned(&state.db);
    db.add_folder(&clean_path, unix_now_secs())?;
    let mut settings = load_app_settings(&db);
    if !settings.folders.contains(&clean_path) {
        settings.folders.push(clean_path.clone());
    }
    let _ = save_app_settings_to_db(&db, &settings);
    if let Some(hint) = drive_hint {
        let mut hints = load_folder_drive_hints(&db);
        hints.insert(clean_path, hint);
        save_folder_drive_hints(&db, &hints);
    }
    Ok(settings.folders)
}

fn load_folder_drive_hints(db: &Database) -> HashMap<String, crate::os::DriveHint> {
    db.get_setting(crate::os::drives::SETTINGS_KEY_FOLDER_DRIVES)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_folder_drive_hints(db: &Database, hints: &HashMap<String, crate::os::DriveHint>) {
    if let Ok(json) = serde_json::to_string(hints) {
        let _ = db.set_setting(crate::os::drives::SETTINGS_KEY_FOLDER_DRIVES, &json);
    }
}

#[tauri::command]
pub async fn get_unmounted_sources(
    state: State<'_, AppState>,
) -> AppResult<Vec<crate::os::UnmountedSourceDto>> {
    let (folders, hints) = {
        let db = lock_unpoisoned(&state.db);
        let list = db
            .list_folders()?
            .into_iter()
            .map(|r| r.path)
            .collect::<Vec<_>>();
        let hints = load_folder_drive_hints(&db);
        (list, hints)
    };
    tokio::task::spawn_blocking(move || crate::os::drives::detect_unmounted_sources(&folders, &hints))
        .await
        .map_err(|source| AppError::TaskJoin {
            context: "Unmounted source check failed",
            source,
        })
}

fn normalize_folder_key(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() > 1 {
        trimmed.trim_end_matches('/')
    } else {
        trimmed
    }
}

fn resolve_configured_source(
    folders: &[crate::library::db::FolderRecord],
    hints: &HashMap<String, crate::os::DriveHint>,
    folder_path: &str,
) -> AppResult<(String, Option<String>)> {
    let target_key = normalize_folder_key(folder_path);
    if target_key.is_empty() || target_key.contains('\0') {
        return Err(AppError::Forbidden(
            "Folder path is not a configured library source.".to_string(),
        ));
    }

    let matched = folders
        .iter()
        .find(|r| normalize_folder_key(&r.path) == target_key)
        .or_else(|| {
            let target_canon = canonicalize_clean(Path::new(target_key)).ok()?;
            folders.iter().find(|r| {
                canonicalize_clean(Path::new(&r.path))
                    .map(|c| c == target_canon)
                    .unwrap_or(false)
            })
        })
        .ok_or_else(|| {
            AppError::Forbidden(format!(
                "Folder '{target_key}' is not a configured library source."
            ))
        })?;

    let expected_mountpoint = hints.get(&matched.path).map(|h| h.mountpoint.clone());
    Ok((matched.path.clone(), expected_mountpoint))
}

#[tauri::command]
pub async fn unlock_and_mount_source(
    state: State<'_, AppState>,
    device: String,
    password: String,
    folder_path: String,
    use_system_prompt: Option<bool>,
) -> AppResult<String> {
    let use_polkit = use_system_prompt.unwrap_or(false);
    let (resolved_folder, expected_mountpoint) = {
        let db = lock_unpoisoned(&state.db);
        let folders = db.list_folders()?;
        let hints = load_folder_drive_hints(&db);
        resolve_configured_source(&folders, &hints, &folder_path)?
    };
    tokio::task::spawn_blocking(move || {
        crate::os::drives::unlock_and_mount(
            &device,
            &password,
            &resolved_folder,
            expected_mountpoint.as_deref(),
            use_polkit,
        )
    })
    .await
    .map_err(|source| AppError::TaskJoin {
        context: "Drive unlock task failed",
        source,
    })?
    .map_err(AppError::DriveUnlock)
}

#[tauri::command]
pub fn remove_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> AppResult<Vec<String>> {
    let (folders, deleted_ids) = {
        let db = lock_unpoisoned(&state.db);
        db.remove_folder(&path)?;
        let mut settings = load_app_settings(&db);
        settings.folders.retain(|f| f != &path);
        let _ = save_app_settings_to_db(&db, &settings);

        let mut hints = load_folder_drive_hints(&db);
        if hints.remove(&path).is_some() {
            save_folder_drive_hints(&db, &hints);
        }

        let deleted = db.delete_tracks_under_folder(&path, &settings.folders)?;

        if !deleted.is_empty() {
            let del_set: HashSet<&str> = deleted.iter().map(String::as_str).collect();
            if let Ok(Some(raw_pins)) = db.get_setting(SETTINGS_KEY_PINNED) {
                if let Ok(mut pins) = serde_json::from_str::<Vec<String>>(&raw_pins) {
                    pins.retain(|id| !del_set.contains(id.as_str()));
                    if let Ok(json) = serde_json::to_string(&pins) {
                        let _ = db.set_setting(SETTINGS_KEY_PINNED, &json);
                    }
                }
            }
        }
        (settings.folders, deleted)
    };

    if !deleted_ids.is_empty() {
        let del_set: HashSet<String> = deleted_ids.into_iter().collect();
        prune_tracks_from_queue(&app, &state, &del_set);
        let _ = app.emit(
            "library:progress",
            LibraryScanProgressDto {
                scanning: false,
                scanned: 0,
                total: 0,
                current_file: None,
            },
        );
    }

    Ok(folders)
}

#[tauri::command]
pub fn toggle_like_track(
    app: AppHandle,
    state: State<'_, AppState>,
    track_id: String,
    liked: bool,
) -> AppResult<TrackDto> {
    let updated = {
        let db = lock_unpoisoned(&state.db);
        db.set_track_liked(&track_id, liked, unix_now_secs())?;
        let rec = db
            .get_track_by_id(&track_id)?
            .ok_or_else(|| AppError::TrackNotFound(track_id.clone()))?;
        hydrate_track(&db, &rec)
    };

    let pb = state.current_playback_state();
    if pb.current_track_id.as_deref() == Some(track_id.as_str()) {
        let _ = app.emit("playback:state", &pb);
    }
    Ok(updated)
}

#[tauri::command]
pub fn get_track_tags(state: State<'_, AppState>, track_id: String) -> AppResult<TrackTagsDto> {
    let rec = {
        let db = lock_unpoisoned(&state.db);
        db.get_track_by_id(&track_id)?
            .ok_or_else(|| AppError::TrackNotFound(track_id.clone()))?
    };

    let path = PathBuf::from(&rec.path);
    if path.is_file() {
        if let Ok(meta) = read_metadata(&path) {
            return Ok(TrackTagsDto {
                track_id: rec.id,
                title: meta.title,
                artist: meta.artist,
                album: meta.album,
                album_artist: meta.album_artist,
                genre: meta.genre,
                year: meta.year,
                track_num: meta.track_num,
                disc_num: meta.disc_num.or(rec.disc_num),
                lyrics: meta.embedded_lyrics.unwrap_or_default(),
                artwork_path: rec.artwork_path,
            });
        }
    }

    Ok(TrackTagsDto {
        track_id: rec.id,
        title: rec.title,
        artist: rec.artist,
        album: rec.album,
        album_artist: rec.album_artist,
        genre: rec.genre,
        year: rec.year,
        track_num: rec.track_num,
        disc_num: rec.disc_num,
        lyrics: String::new(),
        artwork_path: rec.artwork_path,
    })
}

#[tauri::command]
pub async fn fetch_cover_art(
    state: State<'_, AppState>,
    artist: String,
    album: String,
    title: String,
) -> AppResult<FetchedCoverArtDto> {
    let downloader = CoverArtDownloader::new();
    let downloaded = downloader
        .search_and_download_cover(&artist, &album, &title)
        .await
        .ok_or(AppError::CoverArtNotFound)?;

    let (cached_path, accent_color) = save_cover_to_cache(&state.cache_root, &downloaded.bytes)?;
    let image_base64 = base64::engine::general_purpose::STANDARD.encode(&downloaded.bytes);

    Ok(FetchedCoverArtDto {
        artwork_path: cached_path.to_string_lossy().to_string(),
        accent_color,
        image_base64,
        source: downloaded.source.to_string(),
    })
}

#[tauri::command]
pub fn update_track_tags(
    app: AppHandle,
    state: State<'_, AppState>,
    input: TagUpdateInput,
) -> AppResult<TrackDto> {
    let cover_bytes = match input.cover_art_base64 {
        Some(ref b64) if !b64.trim().is_empty() => {
            let decoded = base64::engine::general_purpose::STANDARD.decode(b64.trim())?;
            Some(decoded)
        }
        _ => None,
    };

    let mut rec = {
        let db = lock_unpoisoned(&state.db);
        db.get_track_by_id(&input.track_id)?
            .ok_or_else(|| AppError::TrackNotFound(input.track_id.clone()))?
    };

    let meta_update = MetadataUpdate {
        title: Some(input.title.clone()),
        artist: Some(input.artist.clone()),
        album: Some(input.album.clone()),
        album_artist: Some(input.album_artist.clone()),
        genre: Some(input.genre.clone()),
        year: Some(input.year),
        track_num: Some(input.track_num),
        disc_num: Some(input.disc_num),
        embedded_lyrics: input.lyrics.clone(),
        cover_art: cover_bytes.clone(),
    };
    let path = PathBuf::from(&rec.path);
    if path.exists() {
        let canonical = canonicalize_clean(&path).map_err(|source| AppError::IoWithContext {
            context: format!("Invalid track path '{}'", path.display()),
            source,
        })?;
        if !canonical.is_file() || !is_supported_audio_file(&canonical) {
            return Err(AppError::InvalidPath(format!(
                "Unsupported or non-file track path: {}",
                canonical.display()
            )));
        }
        write_metadata(&canonical, &meta_update)?;
        if let Ok(fs_meta) = std::fs::metadata(&canonical) {
            rec.file_size = fs_meta.len() as i64;
            rec.modified_at = fs_meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(rec.modified_at);
        }
        if let Some(ref bytes) = cover_bytes {
            if !bytes.is_empty() {
                if let Some(parent) = canonical.parent() {
                    let _ = save_as_folder_cover(parent, bytes);
                }
            }
        }
    }
    if let Some(ref bytes) = cover_bytes {
        if !bytes.is_empty() {
            if let Ok((cached_path, accent)) = save_cover_to_cache(&state.cache_root, bytes) {
                rec.artwork_path = Some(cached_path.to_string_lossy().to_string());
                rec.accent_color = Some(accent);
            }
        }
    }

    rec.title = input.title;
    rec.artist = input.artist;
    rec.album = input.album;
    rec.album_artist = input.album_artist;
    rec.genre = input.genre;
    rec.year = input.year;
    rec.track_num = input.track_num;
    rec.disc_num = input.disc_num;

    let (updated, updated_ref) = {
        let db = lock_unpoisoned(&state.db);
        db.upsert_track(&rec)?;
        let tr = track_record_to_ref(&rec);
        (hydrate_track(&db, &rec), tr)
    };

    if let Some(ref engine) = state.engine {
        engine.update_track_metadata(updated_ref.clone());
    }
    {
        let mut qc = lock_unpoisoned(&state.queue_cache);
        for item in &mut qc.tracks {
            if item.id == updated_ref.id {
                *item = updated_ref.clone();
            }
        }
    }

    let pb = state.current_playback_state();
    if pb.current_track_id.as_deref() == Some(updated.id.as_str()) {
        let ms_arc = Arc::clone(&state.media_session);
        let title_ms = updated.title.clone();
        let artist_ms = updated.artist.clone();
        let album_ms = updated.album.clone();
        let dur_ms = updated.duration_ms.max(0) as u64;
        let art_ms = updated.artwork_path.clone();
        let _ = app.run_on_main_thread(move || {
            if let Ok(mut guard) = ms_arc.lock() {
                if let Some(ref mut ms) = *guard {
                    let _ = ms.set_metadata(
                        Some(&title_ms),
                        Some(&artist_ms),
                        Some(&album_ms),
                        Some(dur_ms),
                        art_ms.as_deref(),
                    );
                }
            }
        });
        let _ = app.emit("playback:state", &pb);
    }
    let q = state.current_queue_snapshot();
    let _ = app.emit("queue:updated", &q);
    Ok(updated)
}

#[tauri::command]
pub fn delete_track(
    app: AppHandle,
    state: State<'_, AppState>,
    track_id: String,
    delete_file: Option<bool>,
) -> AppResult<()> {
    let (file_path, configured_folders) = {
        let db = lock_unpoisoned(&state.db);
        let p = db.get_track_by_id(&track_id)?.map(|t| t.path);
        let folders = db
            .list_folders()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|f| canonicalize_clean(Path::new(&f.path)).ok())
            .collect::<Vec<_>>();
        (p, folders)
    };

    if delete_file.unwrap_or(false) {
        if let Some(ref p) = file_path {
            let pb = PathBuf::from(p);
            if pb.exists() {
                let canonical =
                    canonicalize_clean(&pb).map_err(|source| AppError::IoWithContext {
                        context: format!("Invalid track path '{}'", pb.display()),
                        source,
                    })?;
                if !canonical.is_file() || !is_supported_audio_file(&canonical) {
                    return Err(AppError::Forbidden(format!(
                        "Refusing to delete non-audio or non-file path: {}",
                        canonical.display()
                    )));
                }
                if !configured_folders.is_empty()
                    && !configured_folders.iter().any(|dir| canonical.starts_with(dir))
                {
                    return Err(AppError::Forbidden(format!(
                        "Refusing to delete file outside configured library folders: {}",
                        canonical.display()
                    )));
                }
                std::fs::remove_file(&canonical).map_err(|source| AppError::IoWithContext {
                    context: format!("Failed deleting file '{}'", canonical.display()),
                    source,
                })?;
            }
        }
    }

    {
        let db = lock_unpoisoned(&state.db);
        db.delete_track(&track_id)?;
    }

    let mut removed = HashSet::with_capacity(1);
    removed.insert(track_id);
    prune_tracks_from_queue(&app, &state, &removed);
    Ok(())
}

#[tauri::command]
pub fn get_pinned_track_ids(state: State<'_, AppState>) -> AppResult<Vec<String>> {
    let db = lock_unpoisoned(&state.db);
    let raw = db.get_setting(SETTINGS_KEY_PINNED)?;
    Ok(raw
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default())
}

#[tauri::command]
pub fn toggle_pin_track(
    state: State<'_, AppState>,
    track_id: String,
) -> AppResult<Vec<String>> {
    let db = lock_unpoisoned(&state.db);
    let mut pinned: Vec<String> = db
        .get_setting(SETTINGS_KEY_PINNED)?
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default();

    if let Some(pos) = pinned.iter().position(|id| id == &track_id) {
        pinned.remove(pos);
    } else {
        pinned.insert(0, track_id);
    }

    let json = serde_json::to_string(&pinned)?;
    db.set_setting(SETTINGS_KEY_PINNED, &json)?;
    Ok(pinned)
}

#[tauri::command]
pub fn get_home_pins(state: State<'_, AppState>) -> AppResult<Vec<HomePinDto>> {
    let db = lock_unpoisoned(&state.db);
    Ok(load_home_pins(&db))
}

#[tauri::command]
pub fn toggle_home_pin(
    state: State<'_, AppState>,
    pin_type: String,
    id: String,
) -> AppResult<Vec<HomePinDto>> {
    if pin_type != "album" && pin_type != "playlist" {
        return Err(AppError::Validation(format!(
            "Unsupported home pin type: {pin_type}"
        )));
    }
    let db = lock_unpoisoned(&state.db);
    let mut pins = load_home_pins(&db);
    if let Some(pos) = pins
        .iter()
        .position(|p| p.pin_type == pin_type && p.id == id)
    {
        pins.remove(pos);
    } else {
        pins.push(HomePinDto { pin_type, id });
    }
    save_home_pins(&db, &pins)?;
    Ok(pins)
}

#[tauri::command]
pub fn move_home_pin(
    state: State<'_, AppState>,
    pin_type: String,
    id: String,
    delta: i32,
) -> AppResult<Vec<HomePinDto>> {
    let db = lock_unpoisoned(&state.db);
    let mut pins = load_home_pins(&db);
    if let Some(pos) = pins
        .iter()
        .position(|p| p.pin_type == pin_type && p.id == id)
    {
        let target = pos as isize + delta as isize;
        if target >= 0 && (target as usize) < pins.len() {
            pins.swap(pos, target as usize);
            save_home_pins(&db, &pins)?;
        }
    }
    Ok(pins)
}

#[tauri::command]
pub fn get_playlists(state: State<'_, AppState>) -> AppResult<Vec<PlaylistDto>> {
    let db = lock_unpoisoned(&state.db);
    let pinned_set = load_pinned_playlist_ids(&db);
    let list = db.list_playlists()?;
    Ok(list
        .into_iter()
        .map(|p| playlist_record_to_dto(p, &pinned_set))
        .collect())
}

#[tauri::command]
pub fn create_playlist(
    state: State<'_, AppState>,
    name: String,
    track_ids: Option<Vec<String>>,
) -> AppResult<PlaylistDto> {
    let db = lock_unpoisoned(&state.db);
    let now = unix_now_ms();
    let id = format!("pl-{now}");
    let ids = track_ids.unwrap_or_default();
    db.upsert_playlist(&id, &name, "", now, now)?;
    for (pos, tid) in ids.iter().enumerate() {
        db.add_track_to_playlist(&id, tid, pos as i64, now)?;
    }
    Ok(PlaylistDto {
        id,
        name,
        track_ids: ids,
        created_at: now,
        updated_at: now,
        pinned: None,
    })
}

#[tauri::command]
pub fn add_track_to_playlist(
    state: State<'_, AppState>,
    playlist_id: String,
    track_id: String,
) -> AppResult<PlaylistDto> {
    let db = lock_unpoisoned(&state.db);
    let list = db.list_playlists()?;
    let next_pos = list
        .iter()
        .find(|p| p.id == playlist_id)
        .map(|p| p.track_ids.len() as i64)
        .unwrap_or(0);
    db.add_track_to_playlist(&playlist_id, &track_id, next_pos, unix_now_ms())?;
    find_playlist_dto(&db, &playlist_id)
}

#[tauri::command]
pub fn rename_playlist(
    state: State<'_, AppState>,
    playlist_id: String,
    name: String,
) -> AppResult<PlaylistDto> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation(
            "Playlist name cannot be empty".to_string(),
        ));
    }
    let db = lock_unpoisoned(&state.db);
    let updated = db.rename_playlist(&playlist_id, trimmed, unix_now_ms())?;
    if !updated {
        return Err(AppError::PlaylistNotFound(playlist_id));
    }
    find_playlist_dto(&db, &playlist_id)
}

#[tauri::command]
pub fn remove_track_from_playlist(
    state: State<'_, AppState>,
    playlist_id: String,
    track_id: String,
) -> AppResult<PlaylistDto> {
    let db = lock_unpoisoned(&state.db);
    db.remove_track_from_playlist(&playlist_id, &track_id)?;
    find_playlist_dto(&db, &playlist_id)
}

#[tauri::command]
pub fn delete_playlist(state: State<'_, AppState>, playlist_id: String) -> AppResult<()> {
    let db = lock_unpoisoned(&state.db);
    db.delete_playlist(&playlist_id)?;
    let mut pins = load_home_pins(&db);
    let before = pins.len();
    pins.retain(|p| !(p.pin_type == "playlist" && p.id == playlist_id));
    if pins.len() != before {
        let _ = save_home_pins(&db, &pins);
    }
    Ok(())
}

#[tauri::command]
pub async fn find_duplicates(state: State<'_, AppState>) -> AppResult<Vec<DuplicateGroupDto>> {
    let tracks = {
        let db = lock_unpoisoned(&state.db);
        db.list_tracks()?
    };

    let groups =
        tokio::task::spawn_blocking(move || DuplicateDetector::find_duplicates(&tracks, 1500))
            .await
            .map_err(|source| AppError::TaskJoin {
                context: "Duplicate detection task failed",
                source,
            })?;

    let db = lock_unpoisoned(&state.db);
    Ok(groups
        .into_iter()
        .map(|g| DuplicateGroupDto {
            id: g.key,
            reason: match g.kind {
                DuplicateMatchKind::ExactFileHash => "exact_hash".to_string(),
                DuplicateMatchKind::SizeAndDuration => "size_duration".to_string(),
                DuplicateMatchKind::ExactPath | DuplicateMatchKind::MetadataAndDuration => {
                    "metadata_duration".to_string()
                }
            },
            tracks: hydrate_tracks(&db, &g.tracks),
        })
        .collect())
}

#[tauri::command]
pub fn get_listening_stats(state: State<'_, AppState>) -> AppResult<ListeningStatsDto> {
    let db = lock_unpoisoned(&state.db);
    let summary = db.listening_stats(5)?;
    let play_totals = db.track_play_totals()?;
    let all_records = db.list_tracks()?;
    let hydrated = hydrate_tracks(&db, &all_records);
    let by_id: HashMap<String, TrackDto> =
        hydrated.iter().map(|t| (t.id.clone(), t.clone())).collect();

    let top_tracks = summary
        .top_track_ids
        .into_iter()
        .filter_map(|(id, play_count)| {
            by_id.get(&id).map(|track| {
                let actual_ms = play_totals
                    .get(&id)
                    .map(|t| t.2)
                    .unwrap_or_else(|| play_count * track.duration_ms);
                TopTrackStatDto {
                    total_ms: actual_ms,
                    play_count,
                    track: track.clone(),
                }
            })
        })
        .collect();

    type AlbumAgg = (Option<String>, Option<String>, i64);
    let mut artist_map: HashMap<String, (i64, i64)> = HashMap::new();
    let mut album_map: HashMap<(String, String), AlbumAgg> = HashMap::new();

    for t in &hydrated {
        if t.play_count > 0 {
            let actual_ms = play_totals
                .get(&t.id)
                .map(|x| x.2)
                .unwrap_or_else(|| t.play_count * t.duration_ms);
            let entry = artist_map.entry(t.artist.clone()).or_insert((0, 0));
            entry.0 += t.play_count;
            entry.1 += actual_ms;

            let album_artist = if t.album_artist.is_empty() {
                t.artist.clone()
            } else {
                t.album_artist.clone()
            };
            let alb = album_map
                .entry((t.album.clone(), album_artist))
                .or_insert((t.artwork_path.clone(), t.accent_color.clone(), 0));
            alb.2 += t.play_count;
        }
    }

    let mut top_artists: Vec<TopArtistStatDto> = artist_map
        .into_iter()
        .map(|(artist, (play_count, total_ms))| TopArtistStatDto {
            artist,
            play_count,
            total_ms,
        })
        .collect();
    top_artists.sort_by_key(|a| std::cmp::Reverse(a.play_count));
    top_artists.truncate(5);

    let mut top_albums: Vec<TopAlbumStatDto> = album_map
        .into_iter()
        .map(
            |((album, artist), (artwork_path, accent_color, play_count))| TopAlbumStatDto {
                album,
                artist,
                artwork_path,
                accent_color,
                play_count,
            },
        )
        .collect();
    top_albums.sort_by_key(|a| std::cmp::Reverse(a.play_count));
    top_albums.truncate(4);

    let recent_plays = db
        .list_recent_plays(6)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entry| {
            by_id.get(&entry.track_id).map(|track| RecentPlayDto {
                track: track.clone(),
                played_at: entry.played_at,
            })
        })
        .collect();

    Ok(ListeningStatsDto {
        total_play_time_ms: summary.total_duration_ms,
        total_plays: summary.total_plays,
        tracks_count: hydrated.len(),
        top_tracks,
        top_artists,
        top_albums,
        recent_plays,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::db::Database;

    #[test]
    fn test_home_pins_legacy_seed_and_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        db.set_setting(SETTINGS_KEY_PINNED_PLAYLISTS, r#"["pl-1","pl-2"]"#)
            .unwrap();

        let seeded = load_home_pins(&db);
        assert_eq!(
            seeded,
            vec![
                HomePinDto {
                    pin_type: "playlist".to_string(),
                    id: "pl-1".to_string(),
                },
                HomePinDto {
                    pin_type: "playlist".to_string(),
                    id: "pl-2".to_string(),
                },
            ]
        );

        let updated = vec![
            HomePinDto {
                pin_type: "album".to_string(),
                id: "alb-1".to_string(),
            },
            HomePinDto {
                pin_type: "playlist".to_string(),
                id: "pl-2".to_string(),
            },
        ];
        save_home_pins(&db, &updated).unwrap();
        assert_eq!(load_home_pins(&db), updated);
        assert_eq!(
            load_pinned_playlist_ids(&db),
            HashSet::from(["pl-2".to_string()])
        );
    }

    #[test]
    fn test_find_playlist_dto_returns_structured_not_found() {
        let db = Database::open_in_memory().unwrap();
        let err = find_playlist_dto(&db, "missing-pl").unwrap_err();
        assert_eq!(err.code(), "playlist_not_found");
        assert_eq!(err.to_string(), "Playlist not found: missing-pl");
    }

    #[test]
    fn test_resolve_configured_source_validates_and_returns_hint_mountpoint() {
        let db = Database::open_in_memory().unwrap();
        db.add_folder("/data/music/FLAC", 1).unwrap();
        let folders = db.list_folders().unwrap();
        let mut hints = HashMap::new();
        hints.insert(
            "/data/music/FLAC".to_string(),
            crate::os::DriveHint {
                device: "/dev/sdb1".to_string(),
                uuid: Some("abc-123".to_string()),
                label: Some("Archive".to_string()),
                fstype: Some("ext4".to_string()),
                mountpoint: "/data/music".to_string(),
            },
        );

        let (resolved, mp) =
            resolve_configured_source(&folders, &hints, "/data/music/FLAC/").unwrap();
        assert_eq!(resolved, "/data/music/FLAC");
        assert_eq!(mp.as_deref(), Some("/data/music"));

        let err = resolve_configured_source(&folders, &hints, "/etc/passwd").unwrap_err();
        assert_eq!(err.code(), "forbidden");

        let err_empty = resolve_configured_source(&folders, &hints, "   ").unwrap_err();
        assert_eq!(err_empty.code(), "forbidden");
    }

    #[test]
    fn test_acquire_scan_guard_waits_and_times_out() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async {
            let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let held = ScanFlagGuard::try_acquire(&flag).unwrap();

            // Times out cleanly without acquiring while the guard is held.
            let err = acquire_scan_guard(
                &flag,
                std::time::Duration::from_millis(10),
                std::time::Duration::from_millis(35),
            )
            .await;
            assert!(err.is_err());
            assert!(ScanFlagGuard::try_acquire(&flag).is_none());

            // Waits until the previous guard drops, then acquires exclusively.
            let flag_clone = Arc::clone(&flag);
            let waiter = tokio::spawn(async move {
                acquire_scan_guard(
                    &flag_clone,
                    std::time::Duration::from_millis(10),
                    std::time::Duration::from_millis(500),
                )
                .await
            });
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            drop(held);
            let acquired = waiter.await.unwrap();
            assert!(acquired.is_ok());
            assert!(ScanFlagGuard::try_acquire(&flag).is_none());
            drop(acquired);
            assert!(ScanFlagGuard::try_acquire(&flag).is_some());
        });
    }
}
