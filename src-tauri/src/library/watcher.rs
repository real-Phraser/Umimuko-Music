use crate::library::scanner::collect_audio_files;
use std::collections::HashMap;
use std::path::PathBuf;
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

/// Collects `(file_size, modified_unix_secs)` for all supported audio files under `folders`
/// without reading audio contents or decoding tags.
pub fn snapshot_audio_files(folders: &[PathBuf]) -> DiskFileSnapshot {
    let files = collect_audio_files(folders);
    let mut snapshot = DiskFileSnapshot::with_capacity(files.len());
    for path in files {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        let file_size = meta.len() as i64;
        let modified_at = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        snapshot.insert(path.to_string_lossy().to_string(), (file_size, modified_at));
    }
    snapshot
}

/// Returns files on disk that are new or changed compared to `db_signatures` and have not
/// already been attempted at the exact same `(file_size, modified_at)`.
/// Also prunes `last_attempted` entries for files that no longer exist on disk so a
/// deleted-and-re-added file is always picked up.
pub fn find_pending_changes(
    disk: &DiskFileSnapshot,
    db_signatures: &HashMap<String, (i64, i64, Option<String>)>,
    last_attempted: &mut DiskFileSnapshot,
) -> DiskFileSnapshot {
    last_attempted.retain(|path, _| disk.contains_key(path));

    let mut pending = DiskFileSnapshot::new();
    for (path, &(size, mtime)) in disk {
        let matches_db = db_signatures
            .get(path)
            .map(|(db_size, db_mtime, _)| *db_size == size && *db_mtime == mtime)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_pending_changes_detects_new_and_modified_and_avoids_retry_loops() {
        let mut disk = DiskFileSnapshot::new();
        disk.insert("/m/a.mp3".to_string(), (100, 10));
        disk.insert("/m/b.mp3".to_string(), (200, 20));
        disk.insert("/m/c.mp3".to_string(), (300, 30));

        let mut db = HashMap::new();
        db.insert("/m/a.mp3".to_string(), (100, 10, None)); // unchanged
        db.insert("/m/b.mp3".to_string(), (150, 15, None)); // modified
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
    fn test_scan_flag_guard_prevents_overlap_and_releases_on_drop() {
        let flag = Arc::new(AtomicBool::new(false));
        let g1 = ScanFlagGuard::try_acquire(&flag);
        assert!(g1.is_some());
        assert!(ScanFlagGuard::try_acquire(&flag).is_none());
        drop(g1);
        assert!(ScanFlagGuard::try_acquire(&flag).is_some());
    }
}
