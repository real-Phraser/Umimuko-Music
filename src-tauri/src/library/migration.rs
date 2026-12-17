use crate::library::artwork::fnv1a_hex;
use crate::library::db::{Database, DbResult, EqPresetRecord, PlaybackSession, TrackRecord};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const MIGRATION_FLAG_KEY: &str = "migration.v0261.completed";
const PENDING_FKS_KEY: &str = "migration.v0261.pending_fks";

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MigrationReport {
    pub already_migrated: bool,
    pub legacy_dir_found: bool,
    pub folders_imported: usize,
    pub tracks_imported: usize,
    pub playlists_imported: usize,
    pub liked_imported: usize,
    pub eq_presets_imported: usize,
    pub play_history_imported: usize,
    pub settings_imported: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PendingPlaylistTrack {
    playlist_id: String,
    track_ref: String,
    position: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PendingPlayStat {
    track_ref: String,
    played_at: i64,
    duration_played_ms: i64,
    play_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PendingSession {
    queue_paths: Vec<String>,
    current_index: isize,
    position_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PendingMigrationFks {
    #[serde(default)]
    liked_refs: Vec<String>,
    #[serde(default)]
    playlist_tracks: Vec<PendingPlaylistTrack>,
    #[serde(default)]
    play_stats: Vec<PendingPlayStat>,
    #[serde(default)]
    session: Option<PendingSession>,
}

/// Returns candidate legacy `v0.26.1` data directories in priority order,
/// including `PixelPlayerDesktop` fallbacks matching `PlatformPaths.java`.
pub fn candidate_legacy_dirs() -> Vec<PathBuf> {
    let mut dirs_out = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = dirs::data_local_dir() {
            dirs_out.push(local.join("PixelPlayerDesktop"));
        }
        if let Some(home) = dirs::home_dir() {
            dirs_out.push(home.join(".local/share/PixelPlayerDesktop"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(data) = dirs::data_dir() {
            dirs_out.push(data.join("Umimuko Music"));
        }
        if let Some(home) = dirs::home_dir() {
            dirs_out.push(home.join(".local/share/PixelPlayerDesktop"));
        }
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        if let Some(data) = dirs::data_dir() {
            dirs_out.push(data.join("umimuko-music"));
        }
        if let Some(home) = dirs::home_dir() {
            dirs_out.push(home.join(".local/share/PixelPlayerDesktop"));
        }
    }
    dirs_out
}

/// Resolves the primary legacy `v0.26.1` application data directory.
pub fn legacy_data_dir() -> Option<PathBuf> {
    let candidates = candidate_legacy_dirs();
    candidates
        .iter()
        .find(|p| p.exists())
        .cloned()
        .or_else(|| candidates.into_iter().next())
}

/// Runs the one-time legacy `v0.26.1` migration from the platform default legacy directory.
pub fn migrate_legacy_v0261(db: &Database) -> DbResult<MigrationReport> {
    let Some(dir) = legacy_data_dir() else {
        return Ok(MigrationReport::default());
    };
    migrate_from_legacy_dir(db, &dir)
}

/// Idempotently imports all real `v0.26.1` schemas (`folders-v1.properties`,
/// `library-v1.properties`, `home-v1/*.properties`, `eq-presets-v1.json`,
/// `listening-stats-v1.json`, `keybindings-v1.json`) from `legacy_dir` into `db`.
pub fn migrate_from_legacy_dir(db: &Database, legacy_dir: &Path) -> DbResult<MigrationReport> {
    if db.get_setting(MIGRATION_FLAG_KEY)?.as_deref() == Some("true") {
        return Ok(MigrationReport {
            already_migrated: true,
            legacy_dir_found: legacy_dir.exists(),
            ..Default::default()
        });
    }

    if !legacy_dir.exists() {
        db.set_setting(MIGRATION_FLAG_KEY, "true")?;
        return Ok(MigrationReport {
            already_migrated: false,
            legacy_dir_found: false,
            ..Default::default()
        });
    }

    let mut report = MigrationReport {
        already_migrated: false,
        legacy_dir_found: true,
        ..Default::default()
    };
    let mut pending = PendingMigrationFks::default();

    // 1. folders-v1.properties (count=N, folder.0=..., OR folders=a;b)
    let folders_file = legacy_dir.join("folders-v1.properties");
    if folders_file.exists() {
        if let Ok(content) = std::fs::read_to_string(&folders_file) {
            let props = parse_properties(&content);
            let mut paths = Vec::new();
            if let Some(count_str) = props.get("count") {
                if let Ok(n) = count_str.parse::<usize>() {
                    for i in 0..n {
                        if let Some(p) = props.get(&format!("folder.{i}")) {
                            let trimmed = p.trim();
                            if !trimmed.is_empty() {
                                paths.push(trimmed.to_string());
                            }
                        }
                    }
                }
            } else {
                if let Some(joined) = props.get("folders") {
                    for part in joined.split([';', '|', '\n']) {
                        let trimmed = part.trim();
                        if !trimmed.is_empty() {
                            paths.push(trimmed.to_string());
                        }
                    }
                }
                for (k, v) in &props {
                    if k.starts_with("folder.") || k.starts_with("path.") {
                        let trimmed = v.trim();
                        if !trimmed.is_empty() {
                            paths.push(trimmed.to_string());
                        }
                    }
                }
            }
            for (idx, p) in paths.into_iter().enumerate() {
                db.add_folder(&p, 1_700_000_000 + idx as i64)?;
                report.folders_imported += 1;
            }
        }
    }

    // 2. library-v1.properties
    let library_file = legacy_dir.join("library-v1.properties");
    if library_file.exists() {
        if let Ok(content) = std::fs::read_to_string(&library_file) {
            let props = parse_properties(&content);

            // Legacy synthetic `track.<id>.<field>` entries (for backward compatibility)
            let mut track_fields: HashMap<String, HashMap<String, String>> = HashMap::new();
            for (k, v) in &props {
                if let Some(rest) = k.strip_prefix("track.") {
                    if let Some((tid, field)) = rest.split_once('.') {
                        track_fields
                            .entry(tid.to_string())
                            .or_default()
                            .insert(field.to_string(), v.clone());
                    }
                } else if !k.starts_with("liked.")
                    && !k.starts_with("playlist.")
                    && k != "liked"
                    && k != "likedTracks"
                    && k != "version"
                {
                    db.set_setting(&format!("legacy.{k}"), v)?;
                    report.settings_imported += 1;
                }
            }

            for (tid, fields) in track_fields {
                if let Some(path) = fields.get("path") {
                    let record = TrackRecord {
                        id: tid,
                        path: path.clone(),
                        title: fields
                            .get("title")
                            .cloned()
                            .unwrap_or_else(|| "Unknown Track".to_string()),
                        artist: fields
                            .get("artist")
                            .cloned()
                            .unwrap_or_else(|| "Unknown Artist".to_string()),
                        album: fields
                            .get("album")
                            .cloned()
                            .unwrap_or_else(|| "Unknown Album".to_string()),
                        album_artist: fields.get("albumArtist").cloned().unwrap_or_default(),
                        genre: fields.get("genre").cloned().unwrap_or_default(),
                        year: fields.get("year").and_then(|s| s.parse().ok()),
                        track_num: fields.get("trackNum").and_then(|s| s.parse().ok()),
                        disc_num: fields.get("discNum").and_then(|s| s.parse().ok()),
                        duration_ms: fields
                            .get("durationMs")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                        artwork_path: fields.get("artworkPath").cloned(),
                        accent_color: fields.get("accentColor").cloned(),
                        added_at: fields
                            .get("addedAt")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                        file_size: fields
                            .get("fileSize")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                        modified_at: fields
                            .get("modifiedAt")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0),
                    };
                    db.upsert_track(&record)?;
                    report.tracks_imported += 1;
                }
            }

            // Real v0.26.1 UserLibraryStore schema: liked.count + liked.<i>
            if let Some(n) = props.get("liked.count").and_then(|s| s.parse::<usize>().ok()) {
                for i in 0..n {
                    if let Some(ref_str) = props.get(&format!("liked.{i}")) {
                        let trimmed = ref_str.trim();
                        if !trimmed.is_empty() {
                            if resolve_and_like_track(db, trimmed)? {
                                report.liked_imported += 1;
                            } else {
                                pending.liked_refs.push(trimmed.to_string());
                            }
                        }
                    }
                }
            } else if let Some(liked_raw) = props.get("liked").or_else(|| props.get("likedTracks"))
            {
                for item in liked_raw.split([',', ';']) {
                    let id_or_path = item.trim();
                    if id_or_path.is_empty() {
                        continue;
                    }
                    if resolve_and_like_track(db, id_or_path)? {
                        report.liked_imported += 1;
                    } else {
                        pending.liked_refs.push(id_or_path.to_string());
                    }
                }
            }

            // Real v0.26.1 UserLibraryStore schema: playlist.count + playlist.<i>.{id,name,count,track.<j>}
            if let Some(pl_count) = props
                .get("playlist.count")
                .and_then(|s| s.parse::<usize>().ok())
            {
                for i in 0..pl_count {
                    let prefix = format!("playlist.{i}.");
                    let Some(pl_id) = props.get(&format!("{prefix}id")) else {
                        continue;
                    };
                    let Some(pl_name) = props.get(&format!("{prefix}name")) else {
                        continue;
                    };
                    db.upsert_playlist(pl_id, pl_name, "", 1_700_000_000, 1_700_000_000)?;
                    let t_count = props
                        .get(&format!("{prefix}count"))
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(0);
                    for j in 0..t_count {
                        if let Some(track_ref) = props.get(&format!("{prefix}track.{j}")) {
                            let trimmed = track_ref.trim();
                            if !trimmed.is_empty() {
                                if let Some(track) = find_track_by_ref(db, trimmed)? {
                                    db.add_track_to_playlist(
                                        pl_id,
                                        &track.id,
                                        j as i64,
                                        1_700_000_000,
                                    )?;
                                } else {
                                    pending.playlist_tracks.push(PendingPlaylistTrack {
                                        playlist_id: pl_id.clone(),
                                        track_ref: trimmed.to_string(),
                                        position: j as i64,
                                    });
                                }
                            }
                        }
                    }
                    report.playlists_imported += 1;
                }
            }
        }
    }

    // 3. home-v1/* (added.properties, home.properties, queue.properties, position.properties, playlists.json)
    let home_dir = legacy_dir.join("home-v1");
    if home_dir.is_dir() {
        let added_file = home_dir.join("added.properties");
        if added_file.is_file() {
            if let Ok(content) = std::fs::read_to_string(&added_file) {
                let props = parse_properties(&content);
                let json = serde_json::to_string(&props).unwrap_or_else(|_| "{}".into());
                db.set_setting("legacy.home.added", &json)?;
                report.settings_imported += 1;
            }
        }

        let home_file = home_dir.join("home.properties");
        if home_file.is_file() {
            if let Ok(content) = std::fs::read_to_string(&home_file) {
                let props = parse_properties(&content);
                if let Some(pin_count) = props
                    .get("pin.count")
                    .and_then(|s| s.parse::<usize>().ok())
                {
                    let mut pinned_playlists: Vec<String> = Vec::new();
                    let mut pinned_albums: Vec<String> = Vec::new();
                    let mut home_pins: Vec<serde_json::Value> = Vec::new();
                    for i in 0..pin_count {
                        let ptype = props.get(&format!("pin.{i}.type")).map(String::as_str);
                        let pid = props.get(&format!("pin.{i}.id"));
                        if let (Some(t), Some(id)) = (ptype, pid) {
                            match t {
                                "playlist" => {
                                    pinned_playlists.push(id.clone());
                                    home_pins.push(serde_json::json!({ "type": "playlist", "id": id }));
                                }
                                "album" => {
                                    pinned_albums.push(id.clone());
                                    home_pins.push(serde_json::json!({ "type": "album", "id": id }));
                                }
                                _ => {}
                            }
                        }
                    }
                    if !home_pins.is_empty() {
                        let json =
                            serde_json::to_string(&home_pins).unwrap_or_else(|_| "[]".into());
                        db.set_setting("home_pins", &json)?;
                    }
                    if !pinned_playlists.is_empty() {
                        let json =
                            serde_json::to_string(&pinned_playlists).unwrap_or_else(|_| "[]".into());
                        db.set_setting("pinned_playlist_ids", &json)?;
                    }
                    if !pinned_albums.is_empty() {
                        let json =
                            serde_json::to_string(&pinned_albums).unwrap_or_else(|_| "[]".into());
                        db.set_setting("legacy.home.pinned_albums", &json)?;
                    }
                    report.settings_imported += 1;
                }
            }
        }

        let queue_file = home_dir.join("queue.properties");
        let pos_file = home_dir.join("position.properties");
        if queue_file.is_file() && pos_file.is_file() {
            if let (Ok(q_raw), Ok(p_raw)) = (
                std::fs::read_to_string(&queue_file),
                std::fs::read_to_string(&pos_file),
            ) {
                let q_props = parse_properties(&q_raw);
                let p_props = parse_properties(&p_raw);
                let q_id = q_props.get("id").map(String::as_str).unwrap_or("");
                let p_qid = p_props.get("queueId").map(String::as_str).unwrap_or("");
                let q_count = q_props
                    .get("count")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                let p_index = p_props
                    .get("index")
                    .and_then(|s| s.parse::<isize>().ok())
                    .unwrap_or(-1);
                let p_time = p_props
                    .get("time")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                if !q_id.is_empty() && q_id == p_qid && p_index >= 0 && (p_index as usize) < q_count {
                    let mut paths = Vec::with_capacity(q_count);
                    for i in 0..q_count {
                        if let Some(p) = q_props.get(&format!("path.{i}")) {
                            paths.push(p.clone());
                        }
                    }
                    if !paths.is_empty() {
                        pending.session = Some(PendingSession {
                            queue_paths: paths,
                            current_index: p_index,
                            position_ms: p_time,
                        });
                        report.settings_imported += 1;
                    }
                }
            }
        }

        // Also support any legacy .json files (e.g. playlists.json, pinned.json)
        if let Ok(entries) = std::fs::read_dir(&home_dir) {
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for path in paths {
                if !path.is_file() {
                    continue;
                }
                let file_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_string();
                if matches!(
                    file_name.as_str(),
                    "added.properties" | "home.properties" | "queue.properties" | "position.properties"
                ) {
                    continue;
                }
                let Ok(content) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if file_name.ends_with(".json") {
                    if let Ok(playlists) = serde_json::from_str::<Vec<LegacyPlaylist>>(&content) {
                        for pl in playlists {
                            let pl_id = pl
                                .id
                                .unwrap_or_else(|| format!("pl_{}", fnv1a_hex(pl.name.as_bytes())));
                            db.upsert_playlist(
                                &pl_id,
                                &pl.name,
                                pl.description.as_deref().unwrap_or(""),
                                pl.created_at.unwrap_or(1_700_000_000),
                                pl.updated_at.unwrap_or(1_700_000_000),
                            )?;
                            for (pos, tid) in pl.track_ids.iter().enumerate() {
                                if let Some(track) = find_track_by_ref(db, tid)? {
                                    db.add_track_to_playlist(
                                        &pl_id,
                                        &track.id,
                                        pos as i64,
                                        1_700_000_000,
                                    )?;
                                } else {
                                    pending.playlist_tracks.push(PendingPlaylistTrack {
                                        playlist_id: pl_id.clone(),
                                        track_ref: tid.clone(),
                                        position: pos as i64,
                                    });
                                }
                            }
                            report.playlists_imported += 1;
                        }
                        continue;
                    }
                }
                db.set_setting(&format!("legacy.home.{file_name}"), content.trim())?;
                report.settings_imported += 1;
            }
        }
    }

    // 4. eq-presets-v1.json ({ name, preamp, bandGains } + preampDb/bands aliases)
    let eq_file = legacy_dir.join("eq-presets-v1.json");
    if eq_file.exists() {
        if let Ok(content) = std::fs::read_to_string(&eq_file) {
            if let Ok(presets) = serde_json::from_str::<Vec<LegacyEqPreset>>(&content) {
                for p in presets {
                    let id = p
                        .id
                        .unwrap_or_else(|| format!("eq_{}", fnv1a_hex(p.name.as_bytes())));
                    let record = EqPresetRecord {
                        id,
                        name: p.name,
                        preamp_db: p.preamp.unwrap_or(0.0),
                        bands_db: p.band_gains,
                        is_builtin: p.is_builtin.unwrap_or(false),
                    };
                    db.upsert_eq_preset(&record)?;
                    report.eq_presets_imported += 1;
                }
            }
        }
    }

    // 5. listening-stats-v1.json (array of TrackStats OR { plays: [...] })
    let stats_file = legacy_dir.join("listening-stats-v1.json");
    if stats_file.exists() {
        if let Ok(content) = std::fs::read_to_string(&stats_file) {
            if let Ok(entries) = serde_json::from_str::<Vec<LegacyTrackStat>>(&content) {
                for stat in entries {
                    let play_count = stat.play_count.max(0);
                    let total_ms = stat.total_listen_duration_ms.max(0);
                    let played_at = if stat.last_played_epoch_ms > 0 {
                        stat.last_played_epoch_ms
                    } else {
                        1_700_000_000_000
                    };
                    if let Some(track) = find_track_by_ref(db, &stat.track_id)? {
                        let count = play_count.max(1);
                        let per_play = total_ms / count;
                        for _ in 0..count {
                            db.record_play(&track.id, played_at, per_play)?;
                            report.play_history_imported += 1;
                        }
                    } else if play_count > 0 {
                        pending.play_stats.push(PendingPlayStat {
                            track_ref: stat.track_id,
                            played_at,
                            duration_played_ms: total_ms,
                            play_count,
                        });
                    }
                }
            } else if let Ok(stats) = serde_json::from_str::<LegacyListeningStats>(&content) {
                for entry in stats.plays {
                    if let Some(track) = find_track_by_ref(db, &entry.track_id)? {
                        db.record_play(
                            &track.id,
                            entry.played_at,
                            entry.duration_played_ms.unwrap_or(0),
                        )?;
                        report.play_history_imported += 1;
                    } else {
                        pending.play_stats.push(PendingPlayStat {
                            track_ref: entry.track_id,
                            played_at: entry.played_at,
                            duration_played_ms: entry.duration_played_ms.unwrap_or(0),
                            play_count: 1,
                        });
                    }
                }
            }
        }
    }

    // 6. keybindings-v1.json
    let kb_file = legacy_dir.join("keybindings-v1.json");
    if kb_file.exists() {
        if let Ok(content) = std::fs::read_to_string(&kb_file) {
            if serde_json::from_str::<LegacyKeybindingsFile>(&content).is_ok() {
                db.set_setting("legacy.keybindings", content.trim())?;
                report.settings_imported += 1;
            }
        }
    }

    save_pending_fks(db, &pending)?;
    let _ = resolve_pending_migration_fks(db)?;

    db.set_setting(MIGRATION_FLAG_KEY, "true")?;
    Ok(report)
}

/// Resolves any pending foreign-key references from `v0.26.1` migration (likes, playlist tracks,
/// play history, and saved playback session) against tracks currently in `db`.
pub fn resolve_pending_migration_fks(db: &Database) -> DbResult<usize> {
    let Some(raw) = db.get_setting(PENDING_FKS_KEY)? else {
        return Ok(0);
    };
    let Ok(mut pending) = serde_json::from_str::<PendingMigrationFks>(&raw) else {
        return Ok(0);
    };

    let tracks = db.list_tracks()?;
    if tracks.is_empty() {
        return Ok(0);
    }

    let mut by_id: HashMap<String, String> = HashMap::new();
    let mut by_norm_path: HashMap<String, String> = HashMap::new();
    for t in &tracks {
        by_id.insert(t.id.clone(), t.id.clone());
        by_norm_path.insert(normalize_path_key(&t.path), t.id.clone());
    }

    let lookup = |r: &str| -> Option<String> {
        by_id
            .get(r)
            .or_else(|| by_norm_path.get(&normalize_path_key(r)))
            .cloned()
    };

    let mut resolved = 0usize;

    let mut remaining_likes = Vec::new();
    for r in pending.liked_refs.drain(..) {
        if let Some(tid) = lookup(&r) {
            db.set_track_liked(&tid, true, 1_700_000_000)?;
            resolved += 1;
        } else {
            remaining_likes.push(r);
        }
    }
    pending.liked_refs = remaining_likes;

    let existing_playlists: HashSet<String> = db
        .list_playlists()?
        .into_iter()
        .map(|p| p.id)
        .collect();
    let mut remaining_pl_tracks = Vec::new();
    for item in pending.playlist_tracks.drain(..) {
        if !existing_playlists.contains(&item.playlist_id) {
            continue;
        }
        if let Some(tid) = lookup(&item.track_ref) {
            db.add_track_to_playlist(&item.playlist_id, &tid, item.position, 1_700_000_000)?;
            resolved += 1;
        } else {
            remaining_pl_tracks.push(item);
        }
    }
    pending.playlist_tracks = remaining_pl_tracks;

    let mut remaining_stats = Vec::new();
    for stat in pending.play_stats.drain(..) {
        if let Some(tid) = lookup(&stat.track_ref) {
            let count = stat.play_count.max(1);
            let per_play = stat.duration_played_ms / count;
            for _ in 0..count {
                db.record_play(&tid, stat.played_at, per_play)?;
            }
            resolved += 1;
        } else {
            remaining_stats.push(stat);
        }
    }
    pending.play_stats = remaining_stats;

    if let Some(sess) = pending.session.take() {
        let mut resolved_ids = Vec::new();
        let mut selected_idx: isize = -1;
        for (i, p) in sess.queue_paths.iter().enumerate() {
            if let Some(tid) = lookup(p) {
                if i as isize == sess.current_index {
                    selected_idx = resolved_ids.len() as isize;
                }
                resolved_ids.push(tid);
            }
        }
        if !resolved_ids.is_empty() {
            if selected_idx < 0 {
                selected_idx = 0;
            }
            db.save_playback_session(&PlaybackSession {
                queue_track_ids: resolved_ids,
                current_index: selected_idx,
                position_ms: sess.position_ms,
                updated_at: 1_700_000_000,
            })?;
            resolved += 1;
        } else {
            pending.session = Some(sess);
        }
    }

    save_pending_fks(db, &pending)?;
    Ok(resolved)
}

fn save_pending_fks(db: &Database, pending: &PendingMigrationFks) -> DbResult<()> {
    let json = serde_json::to_string(pending).unwrap_or_else(|_| "{}".into());
    db.set_setting(PENDING_FKS_KEY, &json)
}

fn normalize_path_key(path: &str) -> String {
    path.trim().replace('\\', "/").to_ascii_lowercase()
}

fn find_track_by_ref(db: &Database, id_or_path: &str) -> DbResult<Option<TrackRecord>> {
    if let Some(t) = db.get_track_by_id(id_or_path)? {
        return Ok(Some(t));
    }
    if let Some(t) = db.get_track_by_path(id_or_path)? {
        return Ok(Some(t));
    }
    Ok(None)
}

fn resolve_and_like_track(db: &Database, id_or_path: &str) -> DbResult<bool> {
    if let Some(track) = find_track_by_ref(db, id_or_path)? {
        db.set_track_liked(&track.id, true, 1_700_000_000)?;
        return Ok(true);
    }
    Ok(false)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyPlaylist {
    id: Option<String>,
    name: String,
    description: Option<String>,
    created_at: Option<i64>,
    updated_at: Option<i64>,
    #[serde(default)]
    track_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyEqPreset {
    id: Option<String>,
    name: String,
    #[serde(alias = "preampDb")]
    preamp: Option<f32>,
    #[serde(alias = "bands", alias = "bandsDb", default)]
    band_gains: Vec<f32>,
    is_builtin: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyTrackStat {
    track_id: String,
    #[serde(default)]
    play_count: i64,
    #[serde(default)]
    last_played_epoch_ms: i64,
    #[serde(default)]
    total_listen_duration_ms: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyListeningStats {
    #[serde(default)]
    plays: Vec<LegacyPlayEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyPlayEntry {
    track_id: String,
    played_at: i64,
    duration_played_ms: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct LegacyKeybindingsFile {
    #[serde(default)]
    #[allow(dead_code)]
    keybindings: Vec<serde_json::Value>,
}

/// Parses a Java `.properties` file into a key-value map.
pub fn parse_properties(content: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        if let Some((k, v)) = split_unescaped_kv(line) {
            map.insert(unescape_prop(k.trim()), unescape_prop(v.trim()));
        }
    }
    map
}

fn split_unescaped_kv(line: &str) -> Option<(&str, &str)> {
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '=' || ch == ':' {
            return Some((&line[..idx], &line[idx + 1..]));
        }
    }
    None
}

fn unescape_prop(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => break,
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_properties_handles_escapes_and_comments() {
        let raw = r#"
# Comment line
! Another comment
folders=/Users/test/Music;/Volumes/NAS\:Audio
library.version=0.26.1
"#;
        let props = parse_properties(raw);
        assert_eq!(
            props.get("folders").map(String::as_str),
            Some("/Users/test/Music;/Volumes/NAS:Audio")
        );
        assert_eq!(props.get("library.version").map(String::as_str), Some("0.26.1"));
    }

    #[test]
    fn test_migration_imports_all_legacy_files_and_is_idempotent() {
        let tmp = std::env::temp_dir().join(format!("umimuko_mig_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("home-v1")).unwrap();

        std::fs::write(
            tmp.join("folders-v1.properties"),
            "folders=/Music/Rock;/Music/Jazz\n",
        )
        .unwrap();

        std::fs::write(
            tmp.join("library-v1.properties"),
            "track.t1.path=/Music/Rock/a.flac\n\
             track.t1.title=Time\n\
             track.t1.artist=Pink Floyd\n\
             track.t1.album=DSOTM\n\
             track.t1.durationMs=413000\n\
             liked=t1\n\
             theme=dark\n",
        )
        .unwrap();

        std::fs::write(
            tmp.join("home-v1/playlists.json"),
            r#"[{"id":"pl1","name":"Classics","trackIds":["t1"]}]"#,
        )
        .unwrap();
        std::fs::write(tmp.join("home-v1/pinned.json"), r#"["pl1"]"#).unwrap();

        std::fs::write(
            tmp.join("eq-presets-v1.json"),
            r#"[{"name":"Warm","preampDb":-1.5,"bands":[3,2,1,0,0,0,0,-1,-1,-2]}]"#,
        )
        .unwrap();

        std::fs::write(
            tmp.join("listening-stats-v1.json"),
            r#"{"plays":[{"trackId":"t1","playedAt":1700001000,"durationPlayedMs":200000}]}"#,
        )
        .unwrap();

        let db = Database::open_in_memory().unwrap();
        let first = migrate_from_legacy_dir(&db, &tmp).unwrap();
        assert!(!first.already_migrated);
        assert!(first.legacy_dir_found);
        assert_eq!(first.folders_imported, 2);
        assert_eq!(first.tracks_imported, 1);
        assert_eq!(first.liked_imported, 1);
        assert_eq!(first.playlists_imported, 1);
        assert_eq!(first.eq_presets_imported, 1);
        assert_eq!(first.play_history_imported, 1);
        assert!(first.settings_imported >= 2);

        assert_eq!(db.list_folders().unwrap().len(), 2);
        assert_eq!(db.list_tracks().unwrap().len(), 1);
        assert!(db.is_track_liked("t1").unwrap());
        assert_eq!(db.list_playlists().unwrap()[0].track_ids, vec!["t1"]);
        assert_eq!(db.list_eq_presets().unwrap().len(), 1);
        assert_eq!(db.listening_stats(5).unwrap().total_plays, 1);

        // Second run must be a no-op
        let second = migrate_from_legacy_dir(&db, &tmp).unwrap();
        assert!(second.already_migrated);
        assert_eq!(second.tracks_imported, 0);
        assert_eq!(db.list_tracks().unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_real_v0261_schemas_and_post_scan_fk_resolution() {
        let tmp = std::env::temp_dir().join(format!("umimuko_v0261_real_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("home-v1")).unwrap();

        std::fs::write(
            tmp.join("folders-v1.properties"),
            "version=1\ncount=1\nfolder.0=/Music/Albums\n",
        )
        .unwrap();

        std::fs::write(
            tmp.join("library-v1.properties"),
            "version=1\n\
             liked.count=1\n\
             liked.0=/Music/Albums/song1.flac\n\
             playlist.count=1\n\
             playlist.0.id=pl-uuid-1\n\
             playlist.0.name=Favorites\n\
             playlist.0.count=1\n\
             playlist.0.track.0=/Music/Albums/song1.flac\n",
        )
        .unwrap();

        std::fs::write(
            tmp.join("home-v1/home.properties"),
            "count=1\npath.0=/Music/Albums/song1.flac\npin.count=1\npin.0.type=playlist\npin.0.id=pl-uuid-1\n",
        )
        .unwrap();
        std::fs::write(
            tmp.join("home-v1/queue.properties"),
            "id=q-123\ncount=1\npath.0=/Music/Albums/song1.flac\n",
        )
        .unwrap();
        std::fs::write(
            tmp.join("home-v1/position.properties"),
            "queueId=q-123\nindex=0\ntime=12500\n",
        )
        .unwrap();

        std::fs::write(
            tmp.join("eq-presets-v1.json"),
            r#"[{"name":"Studio","preamp":1.5,"bandGains":[1,1,0,0,0,0,0,1,2,2]}]"#,
        )
        .unwrap();

        std::fs::write(
            tmp.join("listening-stats-v1.json"),
            r#"[{"trackId":"/Music/Albums/song1.flac","title":"Song 1","artist":"Artist","playCount":2,"skipCount":0,"lastPlayedEpochMs":1700001234000,"totalListenDurationMs":360000}]"#,
        )
        .unwrap();

        std::fs::write(
            tmp.join("keybindings-v1.json"),
            r#"{"keybindings":[{"action":"play_pause","awtKeyCode":32,"keyText":"Space","isCtrl":false,"isMeta":false,"isAlt":false,"isShift":false}]}"#,
        )
        .unwrap();

        let db = Database::open_in_memory().unwrap();
        let report = migrate_from_legacy_dir(&db, &tmp).unwrap();
        assert_eq!(report.folders_imported, 1);
        assert_eq!(report.playlists_imported, 1);
        assert_eq!(report.eq_presets_imported, 1);
        assert!(db.get_setting("legacy.keybindings").unwrap().is_some());

        // Before scan, tracks don't exist yet -> likes & playlist tracks are pending
        assert_eq!(db.list_liked_track_ids().unwrap().len(), 0);
        assert!(db.get_playback_session().unwrap().is_none());

        // Simulate post-scan track insertion
        db.upsert_track(&TrackRecord {
            id: "trk_song1".to_string(),
            path: "/Music/Albums/song1.flac".to_string(),
            title: "Song 1".to_string(),
            artist: "Artist".to_string(),
            album: "Album".to_string(),
            album_artist: "Artist".to_string(),
            genre: "Pop".to_string(),
            year: Some(2024),
            track_num: Some(1),
            disc_num: Some(1),
            duration_ms: 180_000,
            artwork_path: None,
            accent_color: None,
            added_at: 1_700_000_000,
            file_size: 10_000_000,
            modified_at: 1_700_000_000,
        })
        .unwrap();

        let resolved = resolve_pending_migration_fks(&db).unwrap();
        assert!(resolved >= 4);
        assert_eq!(db.list_liked_track_ids().unwrap(), vec!["trk_song1"]);
        assert_eq!(db.list_playlists().unwrap()[0].track_ids, vec!["trk_song1"]);
        assert_eq!(db.listening_stats(5).unwrap().total_plays, 2);
        let session = db.get_playback_session().unwrap().unwrap();
        assert_eq!(session.queue_track_ids, vec!["trk_song1"]);
        assert_eq!(session.position_ms, 12_500);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
