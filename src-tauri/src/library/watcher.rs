use crate::library::scanner::{collect_audio_files, needs_rescan};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

/// Lightweight `(file_size, modified_unix_secs)` snapshot of audio files on disk.
pub type DiskFileSnapshot = HashMap<String, (i64, i64)>;

/// RAII guard that releases a shared `scan_in_progress` flag even on panic or early return.
pub struct ScanFlagGuard {
    flag: Arc<AtomicBool>,
}

impl ScanFlagGuard {
    pub fn try_acquire(flag: &Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self {
                flag: Arc::clone(flag),
            })
    }
}

impl Drop for ScanFlagGuard {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::Release);
    }
}

/// Reads `(file_size, modified_unix_secs)` for a single file path without decoding tags.
pub fn file_signature(path: &Path) -> Option<(i64, i64)> {
    let meta = std::fs::metadata(path).ok()?;
    let file_size = meta.len() as i64;
    let modified_at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Some((file_size, modified_at))
}

/// Collects `(file_size, modified_unix_secs)` for all supported audio files under `folders`
/// without reading audio contents or decoding tags.
pub fn snapshot_audio_files(folders: &[PathBuf]) -> DiskFileSnapshot {
    let files = collect_audio_files(folders);
    let mut snapshot = DiskFileSnapshot::with_capacity(files.len());
    for path in files {
        let Some(sig) = file_signature(&path) else {
            continue;
        };
        snapshot.insert(path.to_string_lossy().to_string(), sig);
    }
    snapshot
}

/// Returns files on disk that are new or changed compared to `db_signatures` and have not
/// already been attempted at the exact same `(file_size, modified_at)`.
/// Also prunes `last_attempted` entries for files that no longer exist on disk so a
/// deleted-and-re-added file is always picked up.
pub fn find_pending_changes(
    disk: &DiskFileSnapshot,
    db_signatures: &DiskFileSnapshot,
    last_attempted: &mut DiskFileSnapshot,
) -> DiskFileSnapshot {
    last_attempted.retain(|path, _| disk.contains_key(path));

    let mut pending = DiskFileSnapshot::new();
    for (path, &(size, mtime)) in disk {
        let matches_db = db_signatures
            .get(path)
            .map(|(db_size, db_mtime)| *db_size == size && *db_mtime == mtime)
            .unwrap_or(false);
        if matches_db {
            last_attempted.remove(path);
            continue;
        }
        let already_attempted = last_attempted
            .get(path)
            .map(|(att_size, att_mtime)| *att_size == size && *att_mtime == mtime)
            .unwrap_or(false);
        if !already_attempted {
            pending.insert(path.clone(), (size, mtime));
        }
    }
    pending
}

/// Filters `pending` down to files that still need scanning against fresh DB signatures
/// (including checking whether any referenced `artwork_path` still exists on disk).
pub fn filter_pending_for_scan(
    pending: &DiskFileSnapshot,
    db_signatures: &HashMap<String, (i64, i64, Option<String>)>,
) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = pending
        .iter()
        .filter(|(path, &(size, mtime))| needs_rescan(db_signatures, path, size, mtime))
        .map(|(path, _)| PathBuf::from(path))
        .collect();
    files.sort();
    files
}

/// Updates `last_attempted` after a targeted watcher scan:
/// - paths with failed stat/metadata reads are cached at their attempted signature so
///   corrupt/unreadable files do not loop forever until modified on disk;
/// - paths with failed batch DB upserts are left out (and cleared if cached) so transient
///   database errors are retried on the next poll;
/// - successfully upserted/skipped paths are cleared so DB signatures govern them.
pub fn update_last_attempted(
    last_attempted: &mut DiskFileSnapshot,
    attempted: &DiskFileSnapshot,
    failed_read_paths: &[String],
    failed_upsert_paths: &[String],
) {
    for path in attempted.keys() {
        last_attempted.remove(path);
    }
    for path in failed_read_paths {
        if let Some(&sig) = attempted.get(path) {
            last_attempted.insert(path.clone(), sig);
        }
    }
    for path in failed_upsert_paths {
        last_attempted.remove(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_pending_changes_detects_new_and_modified_and_avoids_retry_loops() {
        let mut disk = DiskFileSnapshot::new();
        disk.insert("/m/a.mp3".to_string(), (100, 10));
        disk.insert("/m/b.mp3".to_string(), (200, 20));
        disk.insert("/m/c.mp3".to_string(), (300, 30));

        let mut db = DiskFileSnapshot::new();
        db.insert("/m/a.mp3".to_string(), (100, 10)); // unchanged
        db.insert("/m/b.mp3".to_string(), (150, 15)); // modified
        // c.mp3 is new

        let mut attempted = DiskFileSnapshot::new();
        let pending = find_pending_changes(&disk, &db, &mut attempted);
        assert_eq!(pending.len(), 2);
        assert!(pending.contains_key("/m/b.mp3"));
        assert!(pending.contains_key("/m/c.mp3"));

        // Mark c.mp3 as attempted with same signature (e.g. corrupt file) -> not retried forever.
        attempted.insert("/m/c.mp3".to_string(), (300, 30));
        let pending2 = find_pending_changes(&disk, &db, &mut attempted);
        assert_eq!(pending2.len(), 1);
        assert!(pending2.contains_key("/m/b.mp3"));

        // If c.mp3 changes size/mtime (e.g. download finished) -> picked up again immediately.
        disk.insert("/m/c.mp3".to_string(), (350, 35));
        let pending3 = find_pending_changes(&disk, &db, &mut attempted);
        assert!(pending3.contains_key("/m/c.mp3"));

        // Removing c.mp3 prunes it from attempted cache.
        disk.remove("/m/c.mp3");
        let _ = find_pending_changes(&disk, &db, &mut attempted);
        assert!(!attempted.contains_key("/m/c.mp3"));
    }

    #[test]
    fn test_update_last_attempted_retries_upsert_failures_and_caches_read_failures() {
        let mut last_attempted = DiskFileSnapshot::new();
        last_attempted.insert("/m/old_corrupt.mp3".to_string(), (10, 1));
        last_attempted.insert("/m/transient.mp3".to_string(), (200, 20));

        let mut pending = DiskFileSnapshot::new();
        pending.insert("/m/ok.mp3".to_string(), (100, 10));
        pending.insert("/m/transient.mp3".to_string(), (200, 20));
        pending.insert("/m/corrupt.mp3".to_string(), (300, 30));

        update_last_attempted(
            &mut last_attempted,
            &pending,
            &["/m/corrupt.mp3".to_string()],
            &["/m/transient.mp3".to_string()],
        );

        assert_eq!(last_attempted.get("/m/old_corrupt.mp3"), Some(&(10, 1)));
        assert_eq!(last_attempted.get("/m/corrupt.mp3"), Some(&(300, 30)));
        assert!(!last_attempted.contains_key("/m/ok.mp3"));
        assert!(!last_attempted.contains_key("/m/transient.mp3"));

        let mut disk = pending.clone();
        disk.insert("/m/old_corrupt.mp3".to_string(), (10, 1));
        let mut db = DiskFileSnapshot::new();
        db.insert("/m/ok.mp3".to_string(), (100, 10));

        // Next tick retries transient DB failure, ignores cached corrupt files and imported ok.mp3.
        let next = find_pending_changes(&disk, &db, &mut last_attempted);
        assert_eq!(next.len(), 1);
        assert!(next.contains_key("/m/transient.mp3"));
    }

    #[test]
    fn test_filter_pending_for_scan_respects_fresh_sigs_and_missing_art() {
        let tmp =
            std::env::temp_dir().join(format!("umimuko_watcher_filter_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let existing_art = tmp.join("ok.png");
        std::fs::write(&existing_art, b"png").unwrap();
        let missing_art = tmp.join("gone.png");

        let mut pending = DiskFileSnapshot::new();
        pending.insert("/m/imported_ok.mp3".to_string(), (100, 10));
        pending.insert("/m/missing_art.mp3".to_string(), (200, 20));
        pending.insert("/m/new.mp3".to_string(), (300, 30));

        let mut fresh = HashMap::new();
        fresh.insert(
            "/m/imported_ok.mp3".to_string(),
            (100, 10, Some(existing_art.to_string_lossy().to_string())),
        );
        fresh.insert(
            "/m/missing_art.mp3".to_string(),
            (200, 20, Some(missing_art.to_string_lossy().to_string())),
        );

        let files = filter_pending_for_scan(&pending, &fresh);
        assert_eq!(
            files,
            vec![
                PathBuf::from("/m/missing_art.mp3"),
                PathBuf::from("/m/new.mp3"),
            ]
        );

        assert!(file_signature(&existing_art).is_some());
        assert!(file_signature(&missing_art).is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_scan_flag_guard_prevents_overlap_and_releases_on_drop() {
        let flag = Arc::new(AtomicBool::new(false));
        let g1 = ScanFlagGuard::try_acquire(&flag);
        assert!(g1.is_some());
        assert!(ScanFlagGuard::try_acquire(&flag).is_none());
        drop(g1);
        assert!(ScanFlagGuard::try_acquire(&flag).is_some());
    }
}
