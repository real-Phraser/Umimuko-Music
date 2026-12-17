use crate::library::db::TrackRecord;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const QUICK_HASH_THRESHOLD_BYTES: u64 = 2 * 1024 * 1024;
const QUICK_HASH_HEAD_BYTES: usize = 1024 * 1024;
const QUICK_HASH_TAIL_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DuplicateMatchKind {
    ExactPath,
    ExactFileHash,
    MetadataAndDuration,
    SizeAndDuration,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub key: String,
    pub kind: DuplicateMatchKind,
    pub tracks: Vec<TrackRecord>,
}

pub struct DuplicateDetector;

impl DuplicateDetector {
    /// Detects duplicate tracks using:
    /// 1. Exact normalized path duplicates
    /// 2. Exact file content SHA-256 quick hash (for existing files with matching file size)
    /// 3. Normalized metadata (title + artist) + duration within tolerance (`duration_tolerance_ms`)
    /// 4. Exact file size (> 0) and duration (> 10s)
    ///
    /// Each group's `tracks` are sorted by `pick_best_keeper` so `tracks[0]` is the recommended keeper.
    pub fn find_duplicates(
        tracks: &[TrackRecord],
        duration_tolerance_ms: i64,
    ) -> Vec<DuplicateGroup> {
        let mut groups = Vec::new();
        let mut grouped_ids: HashSet<String> = HashSet::new();

        // 1. Exact normalized path
        let mut by_path: HashMap<String, Vec<TrackRecord>> = HashMap::new();
        for t in tracks {
            let norm = normalize_path(&t.path);
            by_path.entry(norm).or_default().push(t.clone());
        }
        for (key, mut list) in by_path {
            if list.len() > 1 {
                for t in &list {
                    grouped_ids.insert(t.id.clone());
                }
                pick_best_keeper(&mut list);
                groups.push(DuplicateGroup {
                    key: format!("path:{key}"),
                    kind: DuplicateMatchKind::ExactPath,
                    tracks: list,
                });
            }
        }

        // 2. Exact file SHA-256 quick hash (only hash files that share the same file_size > 0)
        let mut by_size: HashMap<i64, Vec<&TrackRecord>> = HashMap::new();
        for t in tracks {
            if !grouped_ids.contains(&t.id) && t.file_size > 0 {
                by_size.entry(t.file_size).or_default().push(t);
            }
        }
        let mut by_hash: HashMap<String, Vec<TrackRecord>> = HashMap::new();
        for (_size, candidates) in by_size {
            if candidates.len() < 2 {
                continue;
            }
            for t in candidates {
                if let Some(hash) = compute_quick_hash(Path::new(&t.path)) {
                    by_hash.entry(hash).or_default().push(t.clone());
                }
            }
        }
        for (hash, mut list) in by_hash {
            if list.len() > 1 {
                for t in &list {
                    grouped_ids.insert(t.id.clone());
                }
                pick_best_keeper(&mut list);
                groups.push(DuplicateGroup {
                    key: format!("hash:{hash}"),
                    kind: DuplicateMatchKind::ExactFileHash,
                    tracks: list,
                });
            }
        }

        // 3. Metadata (normalized title + artist) + duration within tolerance
        let mut by_meta: HashMap<(String, String), Vec<TrackRecord>> = HashMap::new();
        for t in tracks {
            if grouped_ids.contains(&t.id) {
                continue;
            }
            let title = normalize_text(&t.title);
            let artist = normalize_text(&t.artist);
            if title.is_empty() {
                continue;
            }
            by_meta.entry((title, artist)).or_default().push(t.clone());
        }

        for ((title, artist), mut list) in by_meta {
            if list.len() < 2 {
                continue;
            }
            list.sort_by_key(|t| t.duration_ms);

            // Cluster tracks whose durations are within `duration_tolerance_ms` of the cluster anchor
            let mut cluster: Vec<TrackRecord> = Vec::new();
            let mut anchor_dur: i64 = 0;
            for t in list {
                if cluster.is_empty() {
                    anchor_dur = t.duration_ms;
                    cluster.push(t);
                } else if (t.duration_ms - anchor_dur).abs() <= duration_tolerance_ms {
                    cluster.push(t);
                } else {
                    if cluster.len() > 1 {
                        for item in &cluster {
                            grouped_ids.insert(item.id.clone());
                        }
                        pick_best_keeper(&mut cluster);
                        groups.push(DuplicateGroup {
                            key: format!("meta:{artist}::{title}::{anchor_dur}"),
                            kind: DuplicateMatchKind::MetadataAndDuration,
                            tracks: cluster,
                        });
                    }
                    anchor_dur = t.duration_ms;
                    cluster = vec![t];
                }
            }
            if cluster.len() > 1 {
                for item in &cluster {
                    grouped_ids.insert(item.id.clone());
                }
                pick_best_keeper(&mut cluster);
                groups.push(DuplicateGroup {
                    key: format!("meta:{artist}::{title}::{anchor_dur}"),
                    kind: DuplicateMatchKind::MetadataAndDuration,
                    tracks: cluster,
                });
            }
        }

        // 4. Tier 3: Identical file size (> 0) and exact duration (> 10s)
        let mut by_size_dur: HashMap<(i64, i64), Vec<TrackRecord>> = HashMap::new();
        for t in tracks {
            if !grouped_ids.contains(&t.id) && t.duration_ms > 10_000 && t.file_size > 0 {
                by_size_dur
                    .entry((t.file_size, t.duration_ms))
                    .or_default()
                    .push(t.clone());
            }
        }
        for ((size, dur), mut list) in by_size_dur {
            if list.len() > 1 {
                for item in &list {
                    grouped_ids.insert(item.id.clone());
                }
                pick_best_keeper(&mut list);
                groups.push(DuplicateGroup {
                    key: format!("sizedur:{size}_{dur}"),
                    kind: DuplicateMatchKind::SizeAndDuration,
                    tracks: list,
                });
            }
        }

        groups.sort_by(|a, b| a.key.cmp(&b.key));
        groups
    }
}

/// Orders duplicate candidates so index 0 is the highest-quality keeper:
/// Lossless format (FLAC/WAV/AIFF/ALAC) > larger file size > has cover art > has release year > id.
pub fn pick_best_keeper(tracks: &mut [TrackRecord]) {
    tracks.sort_by(|a, b| {
        is_lossless_path(&b.path)
            .cmp(&is_lossless_path(&a.path))
            .then_with(|| b.file_size.cmp(&a.file_size))
            .then_with(|| b.artwork_path.is_some().cmp(&a.artwork_path.is_some()))
            .then_with(|| {
                (b.year.unwrap_or(0) > 0).cmp(&(a.year.unwrap_or(0) > 0))
            })
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn is_lossless_path(path: &str) -> bool {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "flac" | "wav" | "aiff" | "aif" | "alac")
}

fn normalize_path(path: &str) -> String {
    path.trim().replace('\\', "/").to_ascii_lowercase()
}

/// Normalizes title/artist strings for duplicate matching:
/// - Lowercases
/// - Strips `[...]` and `(...)` segments
/// - Strips `feat. ...` and `ft. ...` suffixes
/// - Keeps only ASCII/Unicode alphanumeric characters
pub fn normalize_text(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let mut stripped = String::with_capacity(lower.len());
    let mut bracket_depth: usize = 0;
    let mut paren_depth: usize = 0;

    for ch in lower.chars() {
        match ch {
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            _ if bracket_depth == 0 && paren_depth == 0 => stripped.push(ch),
            _ => {}
        }
    }

    let without_feat = strip_feat_suffix(&stripped);
    without_feat
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn strip_feat_suffix(s: &str) -> &str {
    let mut cut = s.len();
    for marker in ["feat.", "ft."] {
        if let Some(idx) = s.find(marker) {
            if idx < cut {
                cut = idx;
            }
        }
    }
    &s[..cut]
}

/// Computes a fast SHA-256 quick hash:
/// - Files > 2 MB: hashes first 1 MB + last 64 KB + decimal file size
/// - Files <= 2 MB: hashes the full file
pub fn compute_quick_hash(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 65_536];

    if len > QUICK_HASH_THRESHOLD_BYTES {
        let mut total = 0usize;
        while total < QUICK_HASH_HEAD_BYTES {
            let to_read = (QUICK_HASH_HEAD_BYTES - total).min(buf.len());
            let read = file.read(&mut buf[..to_read]).ok()?;
            if read == 0 {
                break;
            }
            hasher.update(&buf[..read]);
            total += read;
        }
        let tail_offset = len.saturating_sub(QUICK_HASH_TAIL_BYTES as u64);
        if file.seek(SeekFrom::Start(tail_offset)).is_ok() {
            loop {
                let read = file.read(&mut buf).ok()?;
                if read == 0 {
                    break;
                }
                hasher.update(&buf[..read]);
            }
        }
        hasher.update(len.to_string().as_bytes());
    } else {
        loop {
            let read = file.read(&mut buf).ok()?;
            if read == 0 {
                break;
            }
            hasher.update(&buf[..read]);
        }
    }

    let digest = hasher.finalize();
    Some(digest.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_track(
        id: &str,
        path: &str,
        title: &str,
        artist: &str,
        duration_ms: i64,
        size: i64,
    ) -> TrackRecord {
        TrackRecord {
            id: id.to_string(),
            path: path.to_string(),
            title: title.to_string(),
            artist: artist.to_string(),
            album: "Album".to_string(),
            album_artist: artist.to_string(),
            genre: "Pop".to_string(),
            year: Some(2022),
            track_num: Some(1),
            disc_num: None,
            duration_ms,
            artwork_path: None,
            accent_color: None,
            added_at: 0,
            file_size: size,
            modified_at: 0,
        }
    }

    #[test]
    fn test_detects_exact_path_duplicates() {
        let tracks = vec![
            make_track("1", "/Music/Song.mp3", "Song", "Artist", 180_000, 100),
            make_track("2", "/music/song.mp3", "Song", "Artist", 180_000, 100),
        ];
        let groups = DuplicateDetector::find_duplicates(&tracks, 1500);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].kind, DuplicateMatchKind::ExactPath);
        assert_eq!(groups[0].tracks.len(), 2);
    }

    #[test]
    fn test_detects_exact_file_hash_duplicates_sha256() {
        let tmp = std::env::temp_dir().join(format!("umimuko_dup_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let f1 = tmp.join("a.mp3");
        let f2 = tmp.join("b.mp3");
        let f3 = tmp.join("c.mp3");
        std::fs::write(&f1, b"identical-audio-payload-1234").unwrap();
        std::fs::write(&f2, b"identical-audio-payload-1234").unwrap();
        std::fs::write(&f3, b"different-audio-payload-9999").unwrap();

        let tracks = vec![
            make_track("1", f1.to_str().unwrap(), "A", "X", 100_000, 28),
            make_track("2", f2.to_str().unwrap(), "B", "Y", 100_000, 28),
            make_track("3", f3.to_str().unwrap(), "C", "Z", 100_000, 28),
        ];

        let groups = DuplicateDetector::find_duplicates(&tracks, 1500);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].kind, DuplicateMatchKind::ExactFileHash);
        assert_eq!(groups[0].tracks.len(), 2);

        let hash = compute_quick_hash(&f1).unwrap();
        assert_eq!(hash.len(), 64);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_detects_metadata_and_duration_with_normalization_and_keeper_ranking() {
        let tracks = vec![
            make_track("mp3_low", "/b/2.mp3", "Starlight [Remastered] (Live) feat. Guest", "Muse", 241_200, 8_000_000),
            make_track("flac_best", "/a/1.flac", "Starlight", "Muse", 240_000, 30_000_000),
            // Same title/artist but different duration -> should NOT group
            make_track("3", "/c/3.mp3", "Starlight", "Muse", 310_000, 10_000_000),
        ];
        let groups = DuplicateDetector::find_duplicates(&tracks, 1500);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].kind, DuplicateMatchKind::MetadataAndDuration);
        assert_eq!(groups[0].tracks.len(), 2);
        assert_eq!(groups[0].tracks[0].id, "flac_best");
    }

    #[test]
    fn test_detects_tier3_size_and_duration_duplicates() {
        let tracks = vec![
            make_track("1", "/a/track_one.mp3", "Track One", "Artist A", 185_000, 7_400_000),
            make_track("2", "/b/unknown.mp3", "Unknown Title", "Artist B", 185_000, 7_400_000),
        ];
        let groups = DuplicateDetector::find_duplicates(&tracks, 1500);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].kind, DuplicateMatchKind::SizeAndDuration);
        assert_eq!(groups[0].tracks.len(), 2);
    }

    #[test]
    fn test_normalize_text_strips_brackets_features_and_punctuation() {
        assert_eq!(normalize_text("Starlight (Live) [2024 Remaster]"), "starlight");
        assert_eq!(normalize_text("Midnight City feat. Someone"), "midnightcity");
        assert_eq!(normalize_text("Echoes ft. Guest"), "echoes");
    }

    #[test]
    fn test_pick_best_keeper_priority_chain() {
        let mut mp3_big = make_track("a", "/m/a.mp3", "Song", "Artist", 200_000, 12_000_000);
        let mut flac_small = make_track("b", "/m/b.flac", "Song", "Artist", 200_000, 8_000_000);
        flac_small.artwork_path = None;
        mp3_big.artwork_path = Some("/art.png".to_string());
        let mut list = vec![mp3_big, flac_small];
        pick_best_keeper(&mut list);
        assert_eq!(list[0].id, "b");

        // Same format -> larger file size wins
        let m1 = make_track("x", "/m/x.mp3", "Song", "Artist", 200_000, 4_000_000);
        let m2 = make_track("y", "/m/y.mp3", "Song", "Artist", 200_000, 9_000_000);
        let mut list2 = vec![m1, m2];
        pick_best_keeper(&mut list2);
        assert_eq!(list2[0].id, "y");
    }

    #[test]
    fn test_quick_hash_large_file_head_and_tail() {
        let tmp = std::env::temp_dir().join(format!("umimuko_qhash_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let p1 = tmp.join("big1.bin");
        let p2 = tmp.join("big2.bin");
        let mut data1 = vec![0xAA_u8; 2_500_000];
        let mut data2 = data1.clone();
        // Differ only in the last byte (tail window)
        *data2.last_mut().unwrap() = 0xBB;
        std::fs::write(&p1, &data1).unwrap();
        std::fs::write(&p2, &data2).unwrap();

        let h1 = compute_quick_hash(&p1).unwrap();
        let h2 = compute_quick_hash(&p2).unwrap();
        assert_ne!(h1, h2);
        data1.clear();

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
