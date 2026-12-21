use crate::library::artwork::{fnv1a_hex, save_cover_to_cache};
use crate::library::db::{Database, TrackRecord};
use crate::library::metadata::read_metadata;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SUPPORTED_EXTENSIONS: &[&str] = &["mp3", "flac", "m4a", "aac", "ogg", "wav", "alac", "aiff", "aif"];
pub const UNSUPPORTED_PLAYBACK_EXTENSIONS: &[&str] = &["opus", "wma"];
const MAX_FOLDER_COVER_BYTES: u64 = 10 * 1024 * 1024;
const FOLDER_COVER_NAMES: &[&str] = &[
    "cover.jpg",
    "cover.jpeg",
    "cover.png",
    "folder.jpg",
    "folder.png",
    "front.jpg",
    "front.png",
    "album.jpg",
    "album.png",
];
pub const SCAN_DB_BATCH_SIZE: usize = 250;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub scanned_files: usize,
    pub total_files: usize,
    pub imported_tracks: usize,
    pub current_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub total_files: usize,
    pub imported_tracks: usize,
    pub skipped_files: usize,
    pub errors: Vec<String>,
}

/// Outcome of scanning an explicit list of audio files, separating per-file read/metadata
/// errors from transient batch DB upsert failures.
#[derive(Debug, Clone, Default)]
pub struct FileScanOutcome {
    pub result: ScanResult,
    pub failed_read_paths: Vec<String>,
    pub failed_upsert_paths: Vec<String>,
}

/// Returns `true` when `path_str` is absent from `existing_signatures`, its `(size, mtime)`
/// changed, or its cached `artwork_path` no longer exists on disk.
pub(crate) fn needs_rescan(
    existing_signatures: &HashMap<String, (i64, i64, Option<String>)>,
    path_str: &str,
    file_size: i64,
    modified_at: i64,
) -> bool {
    match existing_signatures.get(path_str) {
        Some((existing_size, existing_mtime, existing_art)) => {
            let art_ok = existing_art
                .as_deref()
                .map(|p| Path::new(p).is_file())
                .unwrap_or(true);
            !(*existing_size == file_size && *existing_mtime == modified_at && art_ok)
        }
        None => true,
    }
}

/// Checks whether a path has one of the supported audio extensions (case-insensitive).
pub fn is_supported_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            SUPPORTED_EXTENSIONS.contains(&lower.as_str())
        })
        .unwrap_or(false)
}

/// Checks whether a path has one of the unsupported playback extensions (`.opus`, `.wma`).
pub fn is_unsupported_playback_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            UNSUPPORTED_PLAYBACK_EXTENSIONS.contains(&lower.as_str())
        })
        .unwrap_or(false)
}

/// Collects all supported audio files recursively from the given root folders.
pub fn collect_audio_files(folders: &[PathBuf]) -> Vec<PathBuf> {
    collect_audio_files_with_unsupported(folders).0
}

fn collect_audio_files_with_unsupported(folders: &[PathBuf]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut files = Vec::new();
    let mut unsupported = Vec::new();
    let mut stack: Vec<PathBuf> = folders.to_vec();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                if is_supported_audio_file(&path) {
                    files.push(path);
                } else if is_unsupported_playback_file(&path) {
                    unsupported.push(path);
                }
            }
        }
    }
    files.sort();
    files.dedup();
    unsupported.sort();
    unsupported.dedup();
    (files, unsupported)
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn modified_unix_secs(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Recursively scans `folders`, reads tags via `lofty`, caches cover art in `cache_root/covers-v1/`,
/// and flushes batches of `TrackRecord`s via `flush_batch` without holding a database lock during disk I/O.
pub fn scan_folders_with_batches<P, B>(
    existing_signatures: &HashMap<String, (i64, i64, Option<String>)>,
    folders: &[PathBuf],
    cache_root: &Path,
    batch_size: usize,
    on_progress: P,
    flush_batch: B,
) -> ScanResult
where
    P: FnMut(ScanProgress),
    B: FnMut(&[TrackRecord]) -> Result<(), String>,
{
    let (files, unsupported_files) = collect_audio_files_with_unsupported(folders);
    scan_files_internal(
        existing_signatures,
        &files,
        &unsupported_files,
        cache_root,
        batch_size,
        true,
        on_progress,
        flush_batch,
    )
    .result
}

/// Scans only the explicitly provided audio `files` (reusing tag reading, cover caching,
/// and batched DB flushing), skips unchanged files without emitting progress events for them,
/// and reports which paths failed reading vs failed batch DB upsert.
pub fn scan_files_with_batches<P, B>(
    existing_signatures: &HashMap<String, (i64, i64, Option<String>)>,
    files: &[PathBuf],
    cache_root: &Path,
    batch_size: usize,
    on_progress: P,
    flush_batch: B,
) -> FileScanOutcome
where
    P: FnMut(ScanProgress),
    B: FnMut(&[TrackRecord]) -> Result<(), String>,
{
    let mut sorted_files = files.to_vec();
    sorted_files.sort();
    sorted_files.dedup();
    scan_files_internal(
        existing_signatures,
        &sorted_files,
        &[],
        cache_root,
        batch_size,
        false,
        on_progress,
        flush_batch,
    )
}

#[allow(clippy::too_many_arguments)]
fn scan_files_internal<P, B>(
    existing_signatures: &HashMap<String, (i64, i64, Option<String>)>,
    files: &[PathBuf],
    unsupported_files: &[PathBuf],
    cache_root: &Path,
    batch_size: usize,
    emit_skipped_progress: bool,
    mut on_progress: P,
    mut flush_batch: B,
) -> FileScanOutcome
where
    P: FnMut(ScanProgress),
    B: FnMut(&[TrackRecord]) -> Result<(), String>,
{
    let total_files = files.len();
    let mut outcome = FileScanOutcome {
        result: ScanResult {
            total_files,
            ..Default::default()
        },
        ..Default::default()
    };

    for unsup in unsupported_files {
        outcome.result.skipped_files += 1;
        let ext = unsup
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("unknown");
        outcome.result.errors.push(format!(
            "{}: Unsupported audio format (.{ext}) skipped",
            unsup.display()
        ));
    }

    let effective_batch = batch_size.max(1);
    let mut pending: Vec<TrackRecord> = Vec::with_capacity(effective_batch);
    let mut folder_cover_cache: HashMap<PathBuf, Option<(String, String)>> = HashMap::new();
    let now = unix_now_secs();

    for (idx, file_path) in files.iter().enumerate() {
        let path_str = file_path.to_string_lossy().to_string();
        let fs_meta = match std::fs::metadata(file_path) {
            Ok(m) => m,
            Err(e) => {
                outcome.result.skipped_files += 1;
                outcome.result.errors.push(format!("{path_str}: {e}"));
                outcome.failed_read_paths.push(path_str.clone());
                on_progress(ScanProgress {
                    scanned_files: idx + 1,
                    total_files,
                    imported_tracks: outcome.result.imported_tracks,
                    current_path: path_str,
                });
                continue;
            }
        };

        let file_size = fs_meta.len() as i64;
        let modified_at = modified_unix_secs(&fs_meta);

        // Skip unchanged files already in DB whose cached artwork (if any) is still present
        if !needs_rescan(existing_signatures, &path_str, file_size, modified_at) {
            outcome.result.skipped_files += 1;
            if emit_skipped_progress {
                on_progress(ScanProgress {
                    scanned_files: idx + 1,
                    total_files,
                    imported_tracks: outcome.result.imported_tracks,
                    current_path: path_str,
                });
            }
            continue;
        }

        match read_metadata(file_path) {
            Ok(meta) => {
                let (artwork_path, accent_color) = if let Some(ref cover_bytes) = meta.cover_art {
                    match save_cover_to_cache(cache_root, cover_bytes) {
                        Ok((p, hex)) => (Some(p.to_string_lossy().to_string()), Some(hex)),
                        Err(_) => (None, None),
                    }
                } else if let Some((p, hex)) = file_path
                    .parent()
                    .and_then(|dir| find_folder_cover(dir, cache_root, &mut folder_cover_cache))
                {
                    (Some(p), Some(hex))
                } else {
                    (None, None)
                };

                pending.push(TrackRecord {
                    id: format!("trk_{}", fnv1a_hex(path_str.as_bytes())),
                    path: path_str.clone(),
                    title: meta.title,
                    artist: meta.artist,
                    album: meta.album,
                    album_artist: meta.album_artist,
                    genre: meta.genre,
                    year: meta.year,
                    track_num: meta.track_num,
                    disc_num: meta.disc_num,
                    duration_ms: meta.duration_ms,
                    artwork_path,
                    accent_color,
                    added_at: now,
                    file_size,
                    modified_at,
                });

                if pending.len() >= effective_batch {
                    match flush_batch(&pending) {
                        Ok(()) => outcome.result.imported_tracks += pending.len(),
                        Err(e) => {
                            outcome
                                .result
                                .errors
                                .push(format!("Batch upsert failed: {e}"));
                            outcome
                                .failed_upsert_paths
                                .extend(pending.iter().map(|r| r.path.clone()));
                        }
                    }
                    pending.clear();
                }
            }
            Err(e) => {
                outcome.result.skipped_files += 1;
                outcome.result.errors.push(format!("{path_str}: {e}"));
                outcome.failed_read_paths.push(path_str.clone());
            }
        }

        on_progress(ScanProgress {
            scanned_files: idx + 1,
            total_files,
            imported_tracks: outcome.result.imported_tracks,
            current_path: path_str,
        });
    }

    if !pending.is_empty() {
        match flush_batch(&pending) {
            Ok(()) => outcome.result.imported_tracks += pending.len(),
            Err(e) => {
                outcome
                    .result
                    .errors
                    .push(format!("Batch upsert failed: {e}"));
                outcome
                    .failed_upsert_paths
                    .extend(pending.iter().map(|r| r.path.clone()));
            }
        }
    }

    outcome
}

/// Recursively scans `folders`, reads tags via `lofty`, caches cover art in `cache_root/covers-v1/`,
/// upserts tracks into `db` in batched transactions, and invokes `on_progress` for each discovered file.
pub fn scan_folders<F>(
    db: &Database,
    folders: &[PathBuf],
    cache_root: &Path,
    on_progress: F,
) -> ScanResult
where
    F: FnMut(ScanProgress),
{
    let signatures = db.list_track_file_signatures().unwrap_or_default();
    scan_folders_with_batches(
        &signatures,
        folders,
        cache_root,
        SCAN_DB_BATCH_SIZE,
        on_progress,
        |batch| {
            db.upsert_tracks_batch(batch)
                .map(|_| ())
                .map_err(|e| e.to_string())
        },
    )
}

fn find_folder_cover(
    folder: &Path,
    cache_root: &Path,
    cache: &mut HashMap<PathBuf, Option<(String, String)>>,
) -> Option<(String, String)> {
    if let Some(cached) = cache.get(folder) {
        return cached.clone();
    }

    let mut found: Option<(String, String)> = None;
    if let Ok(entries) = std::fs::read_dir(folder) {
        let mut by_lower_name: HashMap<String, PathBuf> = HashMap::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    by_lower_name
                        .entry(name.to_ascii_lowercase())
                        .or_insert(p);
                }
            }
        }
        for preferred in FOLDER_COVER_NAMES {
            if let Some(candidate) = by_lower_name.get(*preferred) {
                if let Ok(meta) = std::fs::metadata(candidate) {
                    if meta.len() > 0 && meta.len() <= MAX_FOLDER_COVER_BYTES {
                        if let Ok(bytes) = std::fs::read(candidate) {
                            if let Ok((cached_path, accent)) = save_cover_to_cache(cache_root, &bytes)
                            {
                                found =
                                    Some((cached_path.to_string_lossy().to_string(), accent));
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    cache.insert(folder.to_path_buf(), found.clone());
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_supported_extensions() {
        for ext in ["mp3", "FLAC", "m4a", "aac", "ogg", "wav", "alac"] {
            let p = PathBuf::from(format!("/music/song.{ext}"));
            assert!(is_supported_audio_file(&p), "expected {ext} to be supported");
        }
        assert!(!is_supported_audio_file(Path::new("/music/cover.png")));
        assert!(!is_supported_audio_file(Path::new("/music/lyrics.lrc")));
    }

    #[test]
    fn test_collect_audio_files_recursive() {
        let tmp = std::env::temp_dir().join(format!("umimuko_scan_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let sub = tmp.join("Artist/Album");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("01.flac"), b"dummy").unwrap();
        std::fs::write(sub.join("02.mp3"), b"dummy").unwrap();
        std::fs::write(sub.join("cover.jpg"), b"dummy").unwrap();

        let files = collect_audio_files(std::slice::from_ref(&tmp));
        assert_eq!(files.len(), 2);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_scan_folders_uses_folder_cover_fallback_and_skips_opus_gracefully() {
        let tmp = std::env::temp_dir().join(format!("umimuko_scan_cov_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let album_dir = tmp.join("Album");
        let cache_dir = tmp.join("cache");
        std::fs::create_dir_all(&album_dir).unwrap();
        std::fs::create_dir_all(&cache_dir).unwrap();

        // Create a minimal valid WAV file without embedded artwork
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&40u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&44100u32.to_le_bytes());
        wav.extend_from_slice(&88200u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&[0u8; 4]);
        std::fs::write(album_dir.join("01.wav"), &wav).unwrap();

        // Create a Cover.PNG (case-insensitive) folder cover
        let img = image::DynamicImage::ImageRgba8(image::ImageBuffer::from_pixel(
            8,
            8,
            image::Rgba([40, 120, 220, 255]),
        ));
        let mut png_bytes = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut png_bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
        std::fs::write(album_dir.join("Cover.PNG"), &png_bytes).unwrap();

        // Create an unsupported .opus file
        std::fs::write(album_dir.join("02.opus"), b"OggS").unwrap();

        let db = Database::open_in_memory().unwrap();
        let res = scan_folders(&db, &[album_dir], &cache_dir, |_| {});
        assert_eq!(res.imported_tracks, 1);
        assert_eq!(res.skipped_files, 1);
        assert!(res.errors.iter().any(|e| e.contains("Unsupported audio format (.opus)")));

        let tracks = db.list_tracks().unwrap();
        assert_eq!(tracks.len(), 1);
        assert!(tracks[0].artwork_path.is_some());
        assert!(tracks[0].accent_color.is_some());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_supported_and_unsupported_extensions_include_aiff_m4a_and_wma() {
        assert!(is_supported_audio_file(Path::new("/music/a.aiff")));
        assert!(is_supported_audio_file(Path::new("/music/b.AIF")));
        assert!(is_supported_audio_file(Path::new("/music/c.m4a")));
        assert!(is_unsupported_playback_file(Path::new("/music/d.opus")));
        assert!(is_unsupported_playback_file(Path::new("/music/e.WMA")));
        assert!(!is_unsupported_playback_file(Path::new("/music/f.flac")));
    }

    #[test]
    fn test_scan_folders_skips_unchanged_and_flushes_multiple_batches() {
        let tmp = std::env::temp_dir().join(format!("umimuko_scan_batch_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let music_dir = tmp.join("music");
        let cache_dir = tmp.join("cache");
        std::fs::create_dir_all(&music_dir).unwrap();
        std::fs::create_dir_all(&cache_dir).unwrap();

        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&40u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&44100u32.to_le_bytes());
        wav.extend_from_slice(&88200u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&[0u8; 4]);

        for i in 0..5 {
            std::fs::write(music_dir.join(format!("track_{i}.wav")), &wav).unwrap();
        }

        let db = Database::open_in_memory().unwrap();
        let mut batch_sizes = Vec::new();
        let res = scan_folders_with_batches(
            &HashMap::new(),
            std::slice::from_ref(&music_dir),
            &cache_dir,
            2,
            |_| {},
            |batch| {
                batch_sizes.push(batch.len());
                db.upsert_tracks_batch(batch).map(|_| ()).map_err(|e| e.to_string())
            },
        );
        assert_eq!(res.imported_tracks, 5);
        assert_eq!(batch_sizes, vec![2, 2, 1]);

        // Second scan using DB signatures should skip all 5 unchanged files
        let second = scan_folders(&db, &[music_dir], &cache_dir, |_| {});
        assert_eq!(second.imported_tracks, 0);
        assert_eq!(second.skipped_files, 5);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_scan_files_with_batches_skips_progress_and_tracks_failure_kinds() {
        let tmp =
            std::env::temp_dir().join(format!("umimuko_scan_targeted_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let music_dir = tmp.join("music");
        let cache_dir = tmp.join("cache");
        std::fs::create_dir_all(&music_dir).unwrap();
        std::fs::create_dir_all(&cache_dir).unwrap();

        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&40u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&44100u32.to_le_bytes());
        wav.extend_from_slice(&88200u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&[0u8; 4]);

        let unchanged = music_dir.join("00_unchanged.wav");
        let ok1 = music_dir.join("01_ok.wav");
        let ok2 = music_dir.join("02_ok.wav");
        let corrupt = music_dir.join("03_corrupt.wav");
        let ok3 = music_dir.join("04_trailing_fail.wav");
        let untouched = music_dir.join("05_untouched.wav");

        for p in [&unchanged, &ok1, &ok2, &ok3, &untouched] {
            std::fs::write(p, &wav).unwrap();
        }
        std::fs::write(&corrupt, b"not a valid wav file").unwrap();

        let meta_u = std::fs::metadata(&unchanged).unwrap();
        let mut sigs = HashMap::new();
        sigs.insert(
            unchanged.to_string_lossy().to_string(),
            (meta_u.len() as i64, modified_unix_secs(&meta_u), None),
        );

        let files = vec![
            unchanged.clone(),
            ok1.clone(),
            ok2.clone(),
            corrupt.clone(),
            ok3.clone(),
        ];
        let mut progress_paths = Vec::new();
        let mut batch_num = 0usize;
        let outcome = scan_files_with_batches(
            &sigs,
            &files,
            &cache_dir,
            2,
            |prog| {
                assert_eq!(prog.total_files, 5);
                progress_paths.push(prog.current_path);
            },
            |_batch| {
                batch_num += 1;
                if batch_num == 2 {
                    Err("SQLITE_BUSY".to_string())
                } else {
                    Ok(())
                }
            },
        );

        // Unchanged file must not emit progress; untouched file was not scanned at all.
        assert!(!progress_paths.contains(&unchanged.to_string_lossy().to_string()));
        assert!(!progress_paths.contains(&untouched.to_string_lossy().to_string()));
        assert_eq!(progress_paths.len(), 4);
        assert_eq!(outcome.result.total_files, 5);
        assert_eq!(outcome.result.imported_tracks, 2);
        assert_eq!(outcome.result.skipped_files, 2); // unchanged + corrupt
        assert_eq!(
            outcome.failed_read_paths,
            vec![corrupt.to_string_lossy().to_string()]
        );
        assert_eq!(
            outcome.failed_upsert_paths,
            vec![ok3.to_string_lossy().to_string()]
        );
        assert!(outcome
            .result
            .errors
            .iter()
            .any(|e| e.contains("SQLITE_BUSY")));

        // Mid-loop batch failure should also record every path in the failing batch.
        let mut mid_batch = 0usize;
        let mid_outcome = scan_files_with_batches(
            &HashMap::new(),
            &[ok1.clone(), ok2.clone(), ok3.clone()],
            &cache_dir,
            2,
            |_| {},
            |_batch| {
                mid_batch += 1;
                if mid_batch == 1 {
                    Err("disk full".to_string())
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(mid_outcome.result.imported_tracks, 1);
        assert_eq!(
            mid_outcome.failed_upsert_paths,
            vec![
                ok1.to_string_lossy().to_string(),
                ok2.to_string_lossy().to_string(),
            ]
        );
        assert!(mid_outcome.failed_read_paths.is_empty());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
