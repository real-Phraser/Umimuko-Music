use super::settings::{load_app_settings, save_app_settings_to_db};
use super::{
    hydrate_track, hydrate_tracks, lock_unpoisoned, track_record_to_ref,
    track_ref_to_fallback_dto, unix_now_ms, AppError, AppResult, AppState, QueueCache,
    SleepTimerMode, SleepTimerRuntime, TrackDto,
};
use crate::audio::dsp::{
    clamp_band_gain_db, clamp_preamp_db, CrossfadeCurve, EqConfig, EqPreset, EQ_BAND_COUNT,
};
use crate::audio::engine::{
    AudioEngine, EngineSnapshot, PlaybackStatus, MAX_PLAYBACK_RATE, MIN_PLAYBACK_RATE,
};
use crate::audio::queue::{RepeatMode, TrackRef};
use crate::library::db::{Database, EqPresetRecord, PlaybackSession};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;
use tauri::{AppHandle, Emitter, State};

// ---------------------------------------------------------------------------
// Playback, Queue, EQ & Crossfade DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RepeatModeDto {
    Off,
    All,
    One,
}

impl From<RepeatMode> for RepeatModeDto {
    fn from(value: RepeatMode) -> Self {
        match value {
            RepeatMode::Off => Self::Off,
            RepeatMode::All => Self::All,
            RepeatMode::One => Self::One,
        }
    }
}

impl From<RepeatModeDto> for RepeatMode {
    fn from(value: RepeatModeDto) -> Self {
        match value {
            RepeatModeDto::Off => Self::Off,
            RepeatModeDto::All => Self::All,
            RepeatModeDto::One => Self::One,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackStateDto {
    pub status: PlaybackStatus,
    pub current_track_id: Option<String>,
    pub current_track: Option<TrackDto>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: f64,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: RepeatModeDto,
    pub sleep_timer_remaining_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueSnapshotDto {
    pub items: Vec<TrackDto>,
    pub keys: Vec<u64>,
    pub shuffle_order: Vec<usize>,
    pub current_index: isize,
    pub shuffle: bool,
    pub repeat: RepeatModeDto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackTickPayload {
    pub position_ms: u64,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EqualizerConfigDto {
    pub enabled: bool,
    pub preamp_db: f32,
    pub bands: Vec<f32>,
    pub preset_name: Option<String>,
}

impl Default for EqualizerConfigDto {
    fn default() -> Self {
        Self {
            enabled: false,
            preamp_db: 0.0,
            bands: vec![0.0; EQ_BAND_COUNT],
            preset_name: Some("Flat".to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EqualizerPresetDto {
    pub id: String,
    pub name: String,
    pub preamp_db: f32,
    pub bands: Vec<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_in: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveEqPresetInput {
    pub name: String,
    pub preamp_db: f32,
    pub bands: Vec<f32>,
    pub built_in: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossfadeConfigDto {
    pub enabled: bool,
    pub duration_ms: u64,
    pub gapless: bool,
    #[serde(default)]
    pub curve: CrossfadeCurve,
}

impl Default for CrossfadeConfigDto {
    fn default() -> Self {
        Self {
            enabled: false,
            duration_ms: 3000,
            gapless: true,
            curve: CrossfadeCurve::EqualPower,
        }
    }
}

// ---------------------------------------------------------------------------
// Audio / Queue / DSP Helpers
// ---------------------------------------------------------------------------

pub fn built_in_eq_presets() -> Vec<EqualizerPresetDto> {
    EqPreset::ALL
        .iter()
        .copied()
        .map(|p| EqualizerPresetDto {
            id: p.id().into(),
            name: p.name().into(),
            preamp_db: p.preamp_db(),
            bands: p.gains().to_vec(),
            built_in: Some(true),
        })
        .collect()
}

pub fn build_queue_dto(
    db: &Database,
    tracks: &[TrackRef],
    keys: &[u64],
    shuffle_order: &[usize],
    current_index: Option<usize>,
    shuffled: bool,
    repeat_mode: RepeatMode,
) -> QueueSnapshotDto {
    let all_records = db.list_tracks().unwrap_or_default();
    let hydrated = hydrate_tracks(db, &all_records);
    let by_id: HashMap<String, TrackDto> = hydrated.into_iter().map(|t| (t.id.clone(), t)).collect();

    let items = tracks
        .iter()
        .map(|tr| {
            by_id
                .get(&tr.id)
                .cloned()
                .unwrap_or_else(|| track_ref_to_fallback_dto(tr))
        })
        .collect();

    let resolved_keys = if keys.len() == tracks.len() {
        keys.to_vec()
    } else {
        (1..=tracks.len() as u64).collect()
    };

    QueueSnapshotDto {
        items,
        keys: resolved_keys,
        shuffle_order: shuffle_order.to_vec(),
        current_index: current_index.map(|i| i as isize).unwrap_or(-1),
        shuffle: shuffled,
        repeat: repeat_mode.into(),
    }
}

pub(crate) fn queue_cache_to_dto(db: &Database, qc: &QueueCache) -> QueueSnapshotDto {
    build_queue_dto(
        db,
        &qc.tracks,
        &qc.keys,
        &qc.shuffle_order,
        qc.current_index,
        qc.shuffled,
        qc.repeat_mode,
    )
}

pub fn snapshot_to_playback_dto(
    db: &Database,
    snap: &EngineSnapshot,
    sleep_timer_remaining_ms: Option<u64>,
) -> PlaybackStateDto {
    state_event_to_playback_dto(
        db,
        snap.status,
        snap.current_track.as_ref(),
        snap.position_ms,
        snap.duration_ms,
        snap.volume,
        snap.muted,
        snap.shuffled,
        snap.repeat_mode,
        sleep_timer_remaining_ms,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn state_event_to_playback_dto(
    db: &Database,
    status: PlaybackStatus,
    track: Option<&TrackRef>,
    position_ms: u64,
    duration_ms: u64,
    volume: u8,
    muted: bool,
    shuffle: bool,
    repeat: RepeatMode,
    sleep_timer_remaining_ms: Option<u64>,
) -> PlaybackStateDto {
    let current_track = track.map(|tr| {
        db.get_track_by_id(&tr.id)
            .ok()
            .flatten()
            .map(|rec| hydrate_track(db, &rec))
            .unwrap_or_else(|| track_ref_to_fallback_dto(tr))
    });
    PlaybackStateDto {
        status,
        current_track_id: track.map(|t| t.id.clone()),
        current_track,
        position_ms,
        duration_ms,
        volume: (volume as f64 / 100.0).clamp(0.0, 1.0),
        muted,
        shuffle,
        repeat: repeat.into(),
        sleep_timer_remaining_ms,
    }
}

pub fn apply_eq_to_engine(engine: &AudioEngine, config: &EqualizerConfigDto) {
    let mut bands = [0.0_f32; EQ_BAND_COUNT];
    for (i, val) in config.bands.iter().take(EQ_BAND_COUNT).enumerate() {
        bands[i] = *val;
    }
    engine.set_eq_config(EqConfig {
        enabled: config.enabled,
        preamp_db: config.preamp_db,
        band_gains: bands,
    });
}

pub fn apply_crossfade_to_engine(engine: &AudioEngine, config: &CrossfadeConfigDto) {
    let secs = if config.enabled {
        (config.duration_ms as f32) / 1000.0
    } else {
        0.0
    };
    engine.set_crossfade(secs, config.curve);
}

pub fn clamp_playback_rate(rate: f32) -> f32 {
    if rate.is_finite() {
        rate.clamp(MIN_PLAYBACK_RATE, MAX_PLAYBACK_RATE)
    } else {
        1.0
    }
}

pub fn apply_playback_rate_to_engine(engine: &AudioEngine, rate: f32) {
    engine.set_playback_rate(clamp_playback_rate(rate));
}

pub fn persist_current_playback_session(state: &AppState) -> AppResult<()> {
    let (queue_track_ids, current_index, position_ms) = if let Some(ref engine) = state.engine {
        let snap = engine.snapshot();
        let qc = lock_unpoisoned(&state.queue_cache);
        let ids: Vec<String> = qc.tracks.iter().map(|t| t.id.clone()).collect();
        let idx = snap
            .current_index
            .or(qc.current_index)
            .map(|i| i as isize)
            .unwrap_or(-1);
        (ids, idx, snap.position_ms)
    } else {
        let qc = lock_unpoisoned(&state.queue_cache);
        let ids: Vec<String> = qc.tracks.iter().map(|t| t.id.clone()).collect();
        let idx = qc.current_index.map(|i| i as isize).unwrap_or(-1);
        (ids, idx, 0)
    };

    if queue_track_ids.is_empty() {
        return Ok(());
    }

    let session = PlaybackSession {
        queue_track_ids,
        current_index,
        position_ms,
        updated_at: unix_now_ms(),
    };
    let db = lock_unpoisoned(&state.db);
    db.save_playback_session(&session)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Playback, Queue, Sleep Timer & DSP Commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn get_playback_state(state: State<'_, AppState>) -> AppResult<PlaybackStateDto> {
    Ok(state.current_playback_state())
}

#[tauri::command]
pub fn get_queue(state: State<'_, AppState>) -> AppResult<QueueSnapshotDto> {
    Ok(state.current_queue_snapshot())
}

#[tauri::command]
pub fn play_track(
    state: State<'_, AppState>,
    track_id: String,
    queue_track_ids: Option<Vec<String>>,
) -> AppResult<PlaybackStateDto> {
    let Some(ref engine) = state.engine else {
        return Err(AppError::AudioEngineUnavailable);
    };

    let (tracks_for_queue, start_index, target_track) = {
        let db = lock_unpoisoned(&state.db);
        let target_rec = db
            .get_track_by_id(&track_id)?
            .ok_or_else(|| AppError::TrackNotFound(track_id.clone()))?;
        let target_ref = track_record_to_ref(&target_rec);

        if let Some(ids) = queue_track_ids.filter(|v| !v.is_empty()) {
            let mut refs = Vec::with_capacity(ids.len());
            for id in ids {
                if let Ok(Some(rec)) = db.get_track_by_id(&id) {
                    refs.push(track_record_to_ref(&rec));
                }
            }
            let idx = refs.iter().position(|t| t.id == track_id).unwrap_or(0);
            (Some(refs), Some(idx), target_ref)
        } else {
            let qc = lock_unpoisoned(&state.queue_cache);
            if let Some(existing_idx) = qc.tracks.iter().position(|t| t.id == track_id) {
                (None, Some(existing_idx), target_ref)
            } else {
                let mut refs = Vec::with_capacity(qc.tracks.len() + 1);
                refs.push(target_ref.clone());
                refs.extend(qc.tracks.iter().cloned());
                (Some(refs), Some(0), target_ref)
            }
        }
    };

    if let Some(refs) = tracks_for_queue {
        engine.set_queue(refs, start_index, true);
    } else if let Some(idx) = start_index {
        engine.play_index(idx);
    }

    let sleep_ms = state.sleep_timer_remaining_ms();
    let db = lock_unpoisoned(&state.db);
    let mut pb = snapshot_to_playback_dto(&db, &engine.snapshot(), sleep_ms);
    pb.status = PlaybackStatus::Playing;
    pb.current_track_id = Some(target_track.id.clone());
    if let Ok(Some(rec)) = db.get_track_by_id(&target_track.id) {
        pb.current_track = Some(hydrate_track(&db, &rec));
    }
    pb.duration_ms = target_track.duration_ms;
    Ok(pb)
}

#[tauri::command]
pub fn toggle_play_pause(state: State<'_, AppState>) -> AppResult<PlaybackStateDto> {
    let mut pb = state.current_playback_state();
    if let Some(ref engine) = state.engine {
        engine.toggle_play_pause();
        if pb.current_track_id.is_some() {
            pb.status = match pb.status {
                PlaybackStatus::Playing => PlaybackStatus::Paused,
                PlaybackStatus::Paused | PlaybackStatus::Stopped => PlaybackStatus::Playing,
            };
        }
    }
    Ok(pb)
}

#[tauri::command]
pub fn next_track(state: State<'_, AppState>) -> AppResult<PlaybackStateDto> {
    if let Some(ref engine) = state.engine {
        engine.next();
    }
    Ok(state.current_playback_state())
}

#[tauri::command]
pub fn prev_track(state: State<'_, AppState>) -> AppResult<PlaybackStateDto> {
    if let Some(ref engine) = state.engine {
        engine.prev();
    }
    Ok(state.current_playback_state())
}

#[tauri::command]
pub fn seek(state: State<'_, AppState>, position_ms: u64) -> AppResult<()> {
    if let Some(ref engine) = state.engine {
        engine.seek_ms(position_ms);
    }
    Ok(())
}

#[tauri::command]
pub fn set_volume(state: State<'_, AppState>, volume: f64) -> AppResult<()> {
    if let Some(ref engine) = state.engine {
        let vol_u8 = (volume.clamp(0.0, 1.0) * 100.0).round() as u8;
        engine.set_volume(vol_u8);
        let mut timer = lock_unpoisoned(&state.sleep_timer);
        if timer.active && !timer.is_fading {
            timer.initial_volume = Some(vol_u8);
        }
    }
    Ok(())
}

#[tauri::command]
pub fn set_muted(state: State<'_, AppState>, muted: bool) -> AppResult<()> {
    if let Some(ref engine) = state.engine {
        engine.set_muted(muted);
    }
    Ok(())
}

#[tauri::command]
pub fn set_shuffle(state: State<'_, AppState>, shuffle: bool) -> AppResult<()> {
    if let Some(ref engine) = state.engine {
        engine.set_shuffled(shuffle);
    }
    Ok(())
}

#[tauri::command]
pub fn set_repeat(state: State<'_, AppState>, repeat: RepeatModeDto) -> AppResult<()> {
    if let Some(ref engine) = state.engine {
        engine.set_repeat_mode(repeat.into());
    }
    Ok(())
}

#[tauri::command]
pub fn reorder_queue(
    state: State<'_, AppState>,
    from_index: usize,
    to_index: usize,
) -> AppResult<QueueSnapshotDto> {
    if let Some(ref engine) = state.engine {
        engine.move_queue_item(from_index, to_index);
    }
    let mut qc = lock_unpoisoned(&state.queue_cache);
    if from_index < qc.tracks.len() && to_index < qc.tracks.len() && from_index != to_index {
        let current_id = qc
            .current_index
            .and_then(|i| qc.tracks.get(i))
            .map(|t| t.id.clone());
        let item = qc.tracks.remove(from_index);
        qc.tracks.insert(to_index, item);
        qc.current_index = current_id.and_then(|id| qc.tracks.iter().position(|t| t.id == id));
    }
    let db = lock_unpoisoned(&state.db);
    Ok(queue_cache_to_dto(&db, &qc))
}

#[tauri::command]
pub fn remove_from_queue(
    state: State<'_, AppState>,
    indices: Vec<usize>,
) -> AppResult<QueueSnapshotDto> {
    if let Some(ref engine) = state.engine {
        engine.remove_queue_indices(indices.clone());
    }
    let mut qc = lock_unpoisoned(&state.queue_cache);
    let remove_set: HashSet<usize> = indices.into_iter().collect();
    let mut new_tracks = Vec::with_capacity(qc.tracks.len());
    let mut old_to_new: Vec<Option<usize>> = vec![None; qc.tracks.len()];
    for (idx, tr) in qc.tracks.iter().enumerate() {
        if !remove_set.contains(&idx) {
            old_to_new[idx] = Some(new_tracks.len());
            new_tracks.push(tr.clone());
        }
    }
    qc.tracks = new_tracks;
    qc.current_index = match qc.current_index {
        None => None,
        Some(_) if qc.tracks.is_empty() => None,
        Some(old_curr) => old_to_new
            .get(old_curr)
            .copied()
            .flatten()
            .or_else(|| {
                (old_curr + 1..old_to_new.len())
                    .find_map(|i| old_to_new[i])
                    .or_else(|| Some(qc.tracks.len() - 1))
            }),
    };
    let db = lock_unpoisoned(&state.db);
    Ok(queue_cache_to_dto(&db, &qc))
}

#[tauri::command]
pub fn enqueue_tracks(
    state: State<'_, AppState>,
    track_ids: Vec<String>,
    play_next: Option<bool>,
) -> AppResult<QueueSnapshotDto> {
    let refs: Vec<TrackRef> = {
        let db = lock_unpoisoned(&state.db);
        track_ids
            .iter()
            .filter_map(|id| db.get_track_by_id(id).ok().flatten())
            .map(|rec| track_record_to_ref(&rec))
            .collect()
    };

    let play_next = play_next.unwrap_or(false);
    if let Some(ref engine) = state.engine {
        if play_next {
            for r in refs.iter().rev() {
                engine.play_next(r.clone());
            }
        } else {
            for r in &refs {
                engine.add_to_queue(r.clone());
            }
        }
    }

    let mut qc = lock_unpoisoned(&state.queue_cache);
    if play_next {
        let insert_at = qc
            .current_index
            .map(|i| (i + 1).min(qc.tracks.len()))
            .unwrap_or(0);
        for (offset, r) in refs.into_iter().enumerate() {
            qc.tracks.insert(insert_at + offset, r);
        }
    } else {
        qc.tracks.extend(refs);
    }

    let db = lock_unpoisoned(&state.db);
    Ok(queue_cache_to_dto(&db, &qc))
}

#[tauri::command]
pub fn set_sleep_timer(
    app: AppHandle,
    state: State<'_, AppState>,
    minutes: Option<u64>,
    end_of_track: Option<bool>,
    fadeout: Option<bool>,
) -> AppResult<()> {
    let snap = state.engine.as_ref().map(|e| e.snapshot());
    let current_vol = snap.as_ref().map(|s| s.volume).unwrap_or(80);

    {
        let mut timer = lock_unpoisoned(&state.sleep_timer);
        if timer.active && timer.is_fading {
            if let (Some(ref eng), Some(orig)) = (&state.engine, timer.initial_volume) {
                eng.set_volume(orig);
            }
        }

        if end_of_track.unwrap_or(false) {
            if let Some(ref s) = snap {
                if let Some(ref tr) = s.current_track {
                    let rem_ms = s.duration_ms.saturating_sub(s.position_ms);
                    *timer = SleepTimerRuntime {
                        active: true,
                        mode: Some(SleepTimerMode::EndOfTrack {
                            track_id: tr.id.clone(),
                        }),
                        fadeout_enabled: fadeout.unwrap_or(true),
                        is_fading: false,
                        initial_volume: Some(current_vol),
                        remaining_ms: rem_ms.max(1000),
                    };
                } else {
                    *timer = SleepTimerRuntime::default();
                }
            } else {
                *timer = SleepTimerRuntime::default();
            }
        } else if let Some(m) = minutes.filter(|&m| m > 0) {
            let secs = m.saturating_mul(60).max(10);
            *timer = SleepTimerRuntime {
                active: true,
                mode: Some(SleepTimerMode::Duration {
                    deadline: Instant::now() + std::time::Duration::from_secs(secs),
                }),
                fadeout_enabled: fadeout.unwrap_or(true),
                is_fading: false,
                initial_volume: Some(current_vol),
                remaining_ms: secs * 1000,
            };
        } else {
            *timer = SleepTimerRuntime::default();
        }
    }

    let pb = state.current_playback_state();
    let _ = app.emit("playback:state", &pb);
    Ok(())
}

#[tauri::command]
pub fn extend_sleep_timer(
    app: AppHandle,
    state: State<'_, AppState>,
    additional_minutes: u64,
) -> AppResult<()> {
    if additional_minutes == 0 {
        return Ok(());
    }
    let add_dur = std::time::Duration::from_secs(additional_minutes.saturating_mul(60));
    {
        let mut timer = lock_unpoisoned(&state.sleep_timer);
        if !timer.active {
            return Ok(());
        }
        let now = Instant::now();
        let new_deadline = match timer.mode {
            Some(SleepTimerMode::Duration { deadline }) => deadline.max(now) + add_dur,
            Some(SleepTimerMode::EndOfTrack { .. }) => {
                now + std::time::Duration::from_millis(timer.remaining_ms) + add_dur
            }
            None => return Ok(()),
        };
        let new_rem_ms = new_deadline.saturating_duration_since(now).as_millis() as u64;
        if timer.is_fading && new_rem_ms > 30_000 {
            if let (Some(ref eng), Some(orig)) = (&state.engine, timer.initial_volume) {
                eng.set_volume(orig);
            }
            timer.is_fading = false;
        }
        timer.mode = Some(SleepTimerMode::Duration {
            deadline: new_deadline,
        });
        timer.remaining_ms = new_rem_ms;
    }
    let pb = state.current_playback_state();
    let _ = app.emit("playback:state", &pb);
    Ok(())
}

#[tauri::command]
pub fn set_equalizer_config(
    state: State<'_, AppState>,
    config: EqualizerConfigDto,
) -> AppResult<()> {
    if let Some(ref engine) = state.engine {
        apply_eq_to_engine(engine, &config);
    }
    let db = lock_unpoisoned(&state.db);
    let mut settings = load_app_settings(&db);
    settings.equalizer = config;
    save_app_settings_to_db(&db, &settings)
}

#[tauri::command]
pub fn get_eq_presets(state: State<'_, AppState>) -> AppResult<Vec<EqualizerPresetDto>> {
    let mut presets = built_in_eq_presets();
    let db = lock_unpoisoned(&state.db);
    let custom = db.list_eq_presets()?;
    for p in custom {
        if !p.is_builtin && !presets.iter().any(|b| b.id == p.id) {
            presets.push(EqualizerPresetDto {
                id: p.id,
                name: p.name,
                preamp_db: p.preamp_db,
                bands: p.bands_db,
                built_in: Some(false),
            });
        }
    }
    Ok(presets)
}

#[tauri::command]
pub fn save_eq_preset(
    state: State<'_, AppState>,
    preset: SaveEqPresetInput,
) -> AppResult<EqualizerPresetDto> {
    let trimmed = preset.name.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation(
            "Preset name cannot be empty".to_string(),
        ));
    }
    if EqPreset::from_name(trimmed).is_some() {
        return Err(AppError::Validation(
            "Cannot overwrite a built-in equalizer preset".to_string(),
        ));
    }
    if preset.bands.len() != EQ_BAND_COUNT {
        return Err(AppError::Validation(format!(
            "Expected {EQ_BAND_COUNT} equalizer bands"
        )));
    }
    let preamp_db = clamp_preamp_db(preset.preamp_db);
    let bands: Vec<f32> = preset
        .bands
        .iter()
        .map(|&b| clamp_band_gain_db(b))
        .collect();

    let db = lock_unpoisoned(&state.db);
    let existing = db
        .list_eq_presets()?
        .into_iter()
        .find(|p| !p.is_builtin && p.name.eq_ignore_ascii_case(trimmed));
    let id = existing
        .map(|p| p.id)
        .unwrap_or_else(|| format!("eq-{}", unix_now_ms()));

    let record = EqPresetRecord {
        id: id.clone(),
        name: trimmed.to_string(),
        preamp_db,
        bands_db: bands.clone(),
        is_builtin: false,
    };
    db.upsert_eq_preset(&record)?;
    Ok(EqualizerPresetDto {
        id,
        name: trimmed.to_string(),
        preamp_db,
        bands,
        built_in: Some(false),
    })
}

#[tauri::command]
pub fn delete_eq_preset(state: State<'_, AppState>, id: String) -> AppResult<bool> {
    if EqPreset::from_name(&id).is_some() {
        return Err(AppError::Validation(
            "Cannot delete a built-in equalizer preset".to_string(),
        ));
    }
    let db = lock_unpoisoned(&state.db);
    Ok(db.delete_eq_preset(&id)?)
}

#[tauri::command]
pub fn set_crossfade_config(
    state: State<'_, AppState>,
    config: CrossfadeConfigDto,
) -> AppResult<()> {
    if let Some(ref engine) = state.engine {
        apply_crossfade_to_engine(engine, &config);
    }
    let db = lock_unpoisoned(&state.db);
    let mut settings = load_app_settings(&db);
    settings.crossfade = config;
    save_app_settings_to_db(&db, &settings)
}

#[tauri::command]
pub fn set_playback_rate(
    app: AppHandle,
    state: State<'_, AppState>,
    rate: f32,
) -> AppResult<f32> {
    let clamped = clamp_playback_rate(rate);
    if let Some(ref engine) = state.engine {
        apply_playback_rate_to_engine(engine, clamped);
        let snap = engine.snapshot();
        let ms_arc = Arc::clone(&state.media_session);
        let _ = app.run_on_main_thread(move || {
            if let Ok(mut guard) = ms_arc.lock() {
                if let Some(ref mut ms) = *guard {
                    let _ = ms.set_playback(snap.status, Some(snap.position_ms));
                }
            }
        });
    }
    let db = lock_unpoisoned(&state.db);
    let mut settings = load_app_settings(&db);
    settings.playback_rate = clamped;
    save_app_settings_to_db(&db, &settings)?;
    Ok(clamped)
}

#[tauri::command]
pub fn save_playback_session(state: State<'_, AppState>) -> AppResult<()> {
    persist_current_playback_session(&state)
}

#[tauri::command]
pub fn get_playback_session(state: State<'_, AppState>) -> AppResult<Option<PlaybackSession>> {
    let db = lock_unpoisoned(&state.db);
    let Some(session) = db.get_playback_session()? else {
        return Ok(None);
    };
    let existing_ids: HashSet<String> = db.list_tracks()?.into_iter().map(|t| t.id).collect();

    let mut resolved_ids = Vec::with_capacity(session.queue_track_ids.len());
    let mut selected_idx: isize = -1;
    for (i, id) in session.queue_track_ids.iter().enumerate() {
        if existing_ids.contains(id) {
            if i as isize == session.current_index {
                selected_idx = resolved_ids.len() as isize;
            }
            resolved_ids.push(id.clone());
        }
    }
    if resolved_ids.is_empty() {
        return Ok(None);
    }
    if selected_idx < 0 {
        selected_idx = 0;
    }
    Ok(Some(PlaybackSession {
        queue_track_ids: resolved_ids,
        current_index: selected_idx,
        position_ms: session.position_ms,
        updated_at: session.updated_at,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_built_in_eq_presets_match_ten_models() {
        let presets = built_in_eq_presets();
        assert_eq!(presets.len(), 10);
        assert_eq!(presets[0].name, "Flat");
        assert!(presets.iter().all(|p| p.bands.len() == EQ_BAND_COUNT));
    }

    #[test]
    fn test_clamp_playback_rate_handles_bounds_and_non_finite() {
        assert!((clamp_playback_rate(1.25) - 1.25).abs() < f32::EPSILON);
        assert!((clamp_playback_rate(0.1) - MIN_PLAYBACK_RATE).abs() < f32::EPSILON);
        assert!((clamp_playback_rate(5.0) - MAX_PLAYBACK_RATE).abs() < f32::EPSILON);
        assert!((clamp_playback_rate(f32::NAN) - 1.0).abs() < f32::EPSILON);
        assert!((clamp_playback_rate(f32::INFINITY) - 1.0).abs() < f32::EPSILON);
    }
}
