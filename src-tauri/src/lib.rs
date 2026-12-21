pub mod audio;
pub mod commands;
pub mod library;
pub mod lyrics;
pub mod os;

use crate::audio::engine::{AudioEngine, AudioEvent, PlaybackStatus};
use crate::audio::queue::RepeatMode;
use crate::commands::{
    apply_crossfade_to_engine, apply_eq_to_engine, apply_playback_rate_to_engine, build_queue_dto,
    load_app_settings, load_window_geometry, persist_current_playback_session,
    save_window_geometry, sleep_remaining_ms, state_event_to_playback_dto, AppState,
    PlaybackTickPayload, QueueCache, SleepTimerMode, SleepTimerRuntime,
};
use crate::library::db::{app_data_dir, Database, PlaybackSession};
use crate::library::migration::migrate_legacy_v0261;
use crate::lyrics::service::SpicyLyricsService;
use crate::os::media_session::{MediaSession, MediaSessionEvent};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::menu::{MenuBuilder, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent, Wry};

struct TrayHandles {
    tray: TrayIcon<Wry>,
    track_item: MenuItem<Wry>,
    play_pause_item: MenuItem<Wry>,
    next_item: MenuItem<Wry>,
    prev_item: MenuItem<Wry>,
    mute_item: MenuItem<Wry>,
    toggle_window_item: MenuItem<Wry>,
}

fn load_tray_icon() -> Option<tauri::image::Image<'static>> {
    let img = image::load_from_memory(include_bytes!("../icons/umimuko.png")).ok()?;
    let rgba = img.into_rgba8();
    let (width, height) = rgba.dimensions();
    Some(tauri::image::Image::new_owned(rgba.into_raw(), width, height))
}

fn restore_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        if let Some(tray) = app.try_state::<TrayHandles>() {
            let _ = tray.toggle_window_item.set_text("Hide Window");
        }
    }
}

fn queue_nav_availability(
    len: usize,
    current_index: Option<usize>,
    repeat_mode: RepeatMode,
) -> (bool, bool) {
    if len == 0 {
        return (false, false);
    }
    let has_next = repeat_mode != RepeatMode::Off
        || current_index.map(|i| i + 1 < len).unwrap_or(false);
    let has_prev = repeat_mode != RepeatMode::Off
        || current_index.map(|i| i > 0).unwrap_or(false);
    (has_next, has_prev)
}

fn unix_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Default)]
struct ListeningStatsTracker {
    track_id: Option<String>,
    duration_ms: u64,
    accumulated_ms: u64,
    last_pos_ms: u64,
    last_tick_at: Option<Instant>,
    is_playing: bool,
}

impl ListeningStatsTracker {
    fn finalize(&mut self, db: &Database) {
        let Some(ref tid) = self.track_id else {
            self.accumulated_ms = 0;
            self.last_tick_at = None;
            return;
        };
        let listened = self.accumulated_ms;
        let dur = self.duration_ms;
        if listened >= 10_000 || (dur > 0 && listened >= dur / 2) {
            let _ = db.record_play(tid, unix_now_ms(), listened as i64);
        } else if (1_000..10_000).contains(&listened) {
            let _ = db.record_skip(tid, unix_now_ms());
        }
        self.accumulated_ms = 0;
        self.last_tick_at = None;
    }

    fn on_tick(&mut self, db: &Database, position_ms: u64, duration_ms: u64) {
        if duration_ms > 0 {
            self.duration_ms = duration_ms;
        }
        if !self.is_playing || self.track_id.is_none() {
            self.last_pos_ms = position_ms;
            self.last_tick_at = None;
            return;
        }

        let now = Instant::now();
        if let Some(prev_at) = self.last_tick_at {
            let delta_ms = now.duration_since(prev_at).as_millis() as u64;
            self.accumulated_ms = self.accumulated_ms.saturating_add(delta_ms.min(2_000));
        }
        self.last_tick_at = Some(now);

        // RepeatMode::One loop-around detection
        if position_ms < 2_000 && self.last_pos_ms > 5_000 && self.accumulated_ms >= 1_000 {
            let current_tid = self.track_id.clone();
            let current_dur = self.duration_ms;
            self.finalize(db);
            self.track_id = current_tid;
            self.duration_ms = current_dur;
            self.last_tick_at = Some(now);
        }
        self.last_pos_ms = position_ms;
    }

    fn on_state(
        &mut self,
        db: &Database,
        status: PlaybackStatus,
        track_id: Option<&str>,
        position_ms: u64,
        duration_ms: u64,
    ) {
        let changed_track = match (self.track_id.as_deref(), track_id) {
            (Some(prev), Some(next)) => prev != next,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => false,
        };
        if changed_track || status == PlaybackStatus::Stopped {
            self.finalize(db);
            if status == PlaybackStatus::Stopped && track_id.is_none() {
                self.track_id = None;
                self.duration_ms = 0;
            }
        }
        if let Some(tid) = track_id {
            if self.track_id.as_deref() != Some(tid) {
                self.track_id = Some(tid.to_string());
                self.accumulated_ms = 0;
            }
            self.duration_ms = duration_ms;
        }
        self.is_playing = status == PlaybackStatus::Playing;
        self.last_pos_ms = position_ms;
        self.last_tick_at = if self.is_playing {
            Some(Instant::now())
        } else {
            None
        };
    }
}

fn calculate_faded_volume(base_vol: u8, remaining_secs: u64, fade_secs: u64) -> u8 {
    let factor = (remaining_secs as f64 / fade_secs.max(1) as f64).clamp(0.0, 1.0);
    (f64::from(base_vol) * factor).round().clamp(0.0, 100.0) as u8
}

/// Returns only the cover-art cache directories that should be exposed via `asset://`.
/// Never allows `data_dir` itself (which contains `library.db` and API keys).
fn asset_scope_dirs(cache_root: &Path, data_dir: &Path) -> Vec<PathBuf> {
    let target_covers = cache_root.join("covers-v1");
    let legacy_covers = data_dir.join("cache").join("covers-v1");
    let mut dirs = vec![target_covers.clone()];
    if legacy_covers != target_covers && legacy_covers.is_dir() {
        dirs.push(legacy_covers);
    }
    dirs
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    os::window_theme::configure_windows_aumid();
    let builder = tauri::Builder::default();
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        restore_main_window(app);
    }));
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app_data_dir().unwrap_or_else(|_| {
                app.path()
                    .app_data_dir()
                    .unwrap_or_else(|_| PathBuf::from(".umimuko"))
            });
            let _ = std::fs::create_dir_all(&data_dir);

            let db_path = data_dir.join("library.db");
            let db = Database::open_at(&db_path).map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            if let Err(err) = migrate_legacy_v0261(&db) {
                tracing::warn!("Legacy v0.26.1 migration skipped or failed: {err}");
            }

            let initial_settings = load_app_settings(&db);
            let cache_root = crate::library::db::app_cache_dir()
                .unwrap_or_else(|_| data_dir.join("cache"));
            let legacy_covers = data_dir.join("cache").join("covers-v1");
            let target_covers = cache_root.join("covers-v1");
            if legacy_covers != target_covers
                && legacy_covers.is_dir()
                && !target_covers.exists()
                && std::fs::create_dir_all(&target_covers).is_ok()
            {
                if let Ok(entries) = std::fs::read_dir(&legacy_covers) {
                    for entry in entries.flatten() {
                        let src = entry.path();
                        if src.is_file() {
                            if let Some(name) = src.file_name() {
                                let _ = std::fs::copy(&src, target_covers.join(name));
                            }
                        }
                    }
                }
            }
            let _ = std::fs::create_dir_all(&target_covers);

            // On Linux/macOS, Tauri's default asset scope glob ("**") sets
            // require_literal_leading_dot = true, which blocks dot-directories like
            // ~/.cache and ~/.local. Explicitly allow only the cover-cache directory
            // (never data_dir, which holds library.db) so cached album covers load safely.
            let asset_scope = app.asset_protocol_scope();
            for dir in asset_scope_dirs(&cache_root, &data_dir) {
                if let Err(err) = asset_scope.allow_directory(&dir, true) {
                    tracing::warn!(
                        "Failed allowing cover cache dir {} on asset protocol scope: {err}",
                        dir.display()
                    );
                }
            }

            let db_arc = Arc::new(Mutex::new(db));
            let media_session_arc: Arc<Mutex<Option<MediaSession>>> = Arc::new(Mutex::new(None));
            let sleep_timer: Arc<Mutex<SleepTimerRuntime>> =
                Arc::new(Mutex::new(SleepTimerRuntime::default()));
            let queue_cache: Arc<Mutex<QueueCache>> = Arc::new(Mutex::new(QueueCache::default()));

            let app_handle = app.handle().clone();
            let db_ev = Arc::clone(&db_arc);
            let ms_ev = Arc::clone(&media_session_arc);
            let sleep_ev = Arc::clone(&sleep_timer);
            let qc_ev = Arc::clone(&queue_cache);
            let stats_tracker: Arc<Mutex<ListeningStatsTracker>> =
                Arc::new(Mutex::new(ListeningStatsTracker::default()));
            let stats_ev = Arc::clone(&stats_tracker);
            let last_media_track_id: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

            let engine = match AudioEngine::new(Arc::new(move |ev: AudioEvent| match ev {
                AudioEvent::PlaybackTick {
                    position_ms,
                    duration_ms,
                    ..
                } => {
                    {
                        let db = db_ev.lock().unwrap_or_else(|e| e.into_inner());
                        let mut tracker = stats_ev.lock().unwrap_or_else(|e| e.into_inner());
                        tracker.on_tick(&db, position_ms, duration_ms);
                    }
                    let _ = app_handle.emit(
                        "playback:tick",
                        PlaybackTickPayload {
                            position_ms,
                            duration_ms,
                        },
                    );
                }
                AudioEvent::PlaybackState {
                    status,
                    track,
                    position_ms,
                    duration_ms,
                    volume,
                    muted,
                    ..
                } => {
                    {
                        let db = db_ev.lock().unwrap_or_else(|e| e.into_inner());
                        let mut tracker = stats_ev.lock().unwrap_or_else(|e| e.into_inner());
                        tracker.on_state(
                            &db,
                            status,
                            track.as_ref().map(|t| t.id.as_str()),
                            position_ms,
                            duration_ms,
                        );
                    }

                    {
                        let ms_for_main = Arc::clone(&ms_ev);
                        let last_ms_for_main = Arc::clone(&last_media_track_id);
                        let track_for_main = track.clone();
                        let app_for_tray = app_handle.clone();
                        let _ = app_handle.run_on_main_thread(move || {
                            if let Ok(mut ms_guard) = ms_for_main.lock() {
                                if let Some(ref mut ms) = *ms_guard {
                                    let track_id = track_for_main.as_ref().map(|t| t.id.clone());
                                    let mut last_ms_id = last_ms_for_main
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    if *last_ms_id != track_id {
                                        *last_ms_id = track_id;
                                        if let Some(ref tr) = track_for_main {
                                            if let Err(err) = ms.set_metadata(
                                                Some(&tr.title),
                                                Some(&tr.artist),
                                                Some(&tr.album),
                                                Some(tr.duration_ms),
                                                tr.artwork_path.as_deref(),
                                            ) {
                                                tracing::warn!("MediaSession set_metadata failed: {err}");
                                            }
                                        } else {
                                            let _ = ms.clear();
                                        }
                                    }
                                    if track_for_main.is_none() || status == PlaybackStatus::Stopped {
                                        let _ = ms.clear();
                                    } else {
                                        let _ = ms.set_playback(status, Some(position_ms));
                                    }
                                }
                            }
                            if let Some(tray) = app_for_tray.try_state::<TrayHandles>() {
                                let (track_label, tooltip) = match track_for_main {
                                    Some(ref tr) => (
                                        format!("{} - {}", tr.title, tr.artist),
                                        format!("Umimuko Music • {} - {}", tr.title, tr.artist),
                                    ),
                                    None => (
                                        "Umimuko Music".to_string(),
                                        "Umimuko Music".to_string(),
                                    ),
                                };
                                let _ = tray.track_item.set_text(&track_label);
                                let _ = tray.tray.set_tooltip(Some(&tooltip));
                                let _ = tray.play_pause_item.set_text(
                                    if status == PlaybackStatus::Playing {
                                        "Pause"
                                    } else {
                                        "Play"
                                    },
                                );
                                let _ = tray
                                    .play_pause_item
                                    .set_enabled(track_for_main.is_some());
                                let _ = tray.mute_item.set_text(if muted || volume == 0 {
                                    "Unmute"
                                } else {
                                    "Mute"
                                });
                            }
                        });
                    }

                    let (shuffled, repeat_mode) = {
                        let qc = qc_ev.lock().unwrap_or_else(|e| e.into_inner());
                        (qc.shuffled, qc.repeat_mode)
                    };
                    let sleep_ms = sleep_remaining_ms(&sleep_ev);
                    let dto = {
                        let db = db_ev.lock().unwrap_or_else(|e| e.into_inner());
                        state_event_to_playback_dto(
                            &db,
                            status,
                            track.as_ref(),
                            position_ms,
                            duration_ms,
                            volume,
                            muted,
                            shuffled,
                            repeat_mode,
                            sleep_ms,
                        )
                    };
                    let _ = app_handle.emit("playback:state", &dto);
                    if !matches!(status, PlaybackStatus::Playing) {
                        let qc = qc_ev.lock().unwrap_or_else(|e| e.into_inner());
                        if !qc.tracks.is_empty() {
                            let ids: Vec<String> = qc.tracks.iter().map(|t| t.id.clone()).collect();
                            let idx = qc.current_index.map(|i| i as isize).unwrap_or(-1);
                            let db = db_ev.lock().unwrap_or_else(|e| e.into_inner());
                            let _ = db.save_playback_session(&PlaybackSession {
                                queue_track_ids: ids,
                                current_index: idx,
                                position_ms,
                                updated_at: unix_now_ms(),
                            });
                        }
                    }
                }
                AudioEvent::QueueUpdated {
                    tracks,
                    keys,
                    shuffle_order,
                    current_index,
                    repeat_mode,
                    shuffled,
                } => {
                    let (has_next, has_prev) =
                        queue_nav_availability(tracks.len(), current_index, repeat_mode);
                    {
                        let mut qc = qc_ev.lock().unwrap_or_else(|e| e.into_inner());
                        qc.tracks = tracks.clone();
                        qc.keys = keys.clone();
                        qc.shuffle_order = shuffle_order.clone();
                        qc.current_index = current_index;
                        qc.repeat_mode = repeat_mode;
                        qc.shuffled = shuffled;
                    }
                    let app_for_tray = app_handle.clone();
                    let _ = app_handle.run_on_main_thread(move || {
                        if let Some(tray) = app_for_tray.try_state::<TrayHandles>() {
                            let _ = tray.next_item.set_enabled(has_next);
                            let _ = tray.prev_item.set_enabled(has_prev);
                        }
                    });
                    let dto = {
                        let db = db_ev.lock().unwrap_or_else(|e| e.into_inner());
                        if !tracks.is_empty() {
                            let ids: Vec<String> = tracks.iter().map(|t| t.id.clone()).collect();
                            let idx = current_index.map(|i| i as isize).unwrap_or(-1);
                            let _ = db.save_playback_session(&PlaybackSession {
                                queue_track_ids: ids,
                                current_index: idx,
                                position_ms: 0,
                                updated_at: unix_now_ms(),
                            });
                        }
                        build_queue_dto(
                            &db,
                            &tracks,
                            &keys,
                            &shuffle_order,
                            current_index,
                            shuffled,
                            repeat_mode,
                        )
                    };
                    let _ = app_handle.emit("queue:updated", &dto);
                }
                AudioEvent::Error { message } => {
                    tracing::error!("AudioEngine error: {message}");
                    let _ = app_handle.emit("playback:error", &message);
                }
            })) {
                Ok(eng) => {
                    apply_eq_to_engine(&eng, &initial_settings.equalizer);
                    apply_crossfade_to_engine(&eng, &initial_settings.crossfade);
                    apply_playback_rate_to_engine(&eng, initial_settings.playback_rate);
                    Some(Arc::new(eng))
                }
                Err(err) => {
                    tracing::warn!("AudioEngine initialization failed (running without audio output): {err}");
                    None
                }
            };

            if let Some(ref eng) = engine {
                let eng_ms = Arc::clone(eng);
                #[cfg(target_os = "windows")]
                let hwnd = app
                    .get_webview_window("main")
                    .and_then(|w| w.hwnd().ok())
                    .map(|h| h.0);
                #[cfg(not(target_os = "windows"))]
                let hwnd = None;

                match MediaSession::new("Umimuko Music", "com.umimuko.music", hwnd, move |ev| {
                    match ev {
                        MediaSessionEvent::Play => eng_ms.play(),
                        MediaSessionEvent::Pause => eng_ms.pause(),
                        MediaSessionEvent::Toggle => eng_ms.toggle_play_pause(),
                        MediaSessionEvent::Next => eng_ms.next(),
                        MediaSessionEvent::Previous => eng_ms.prev(),
                        MediaSessionEvent::Stop => eng_ms.stop(),
                        MediaSessionEvent::SeekByMs(delta) => {
                            let snap = eng_ms.snapshot();
                            let next_pos = (snap.position_ms as i64 + delta).max(0) as u64;
                            eng_ms.seek_ms(next_pos);
                        }
                        MediaSessionEvent::SetPositionMs(pos) => eng_ms.seek_ms(pos),
                    }
                }) {
                    Ok(ms) => {
                        *media_session_arc.lock().unwrap_or_else(|e| e.into_inner()) = Some(ms);
                    }
                    Err(err) => {
                        tracing::warn!("MediaSession initialization failed: {err}");
                    }
                }

                // Background sleep timer monitor (500ms tick, 30s linear fade-out, EndOfTrack, 1s UI ticks)
                let eng_sleep = Arc::clone(eng);
                let sleep_bg = Arc::clone(&sleep_timer);
                let app_sleep = app.handle().clone();
                let db_sleep = Arc::clone(&db_arc);
                let qc_sleep = Arc::clone(&queue_cache);
                std::thread::Builder::new()
                    .name("umimuko-sleep-timer".to_string())
                    .spawn(move || {
                        let mut tick_count: u8 = 0;
                        loop {
                            std::thread::sleep(Duration::from_millis(500));
                            tick_count = tick_count.wrapping_add(1);

                            let snap = eng_sleep.snapshot();
                            let (should_finish, saved_vol, fade_target_vol, emit_tick) = {
                                let mut guard = sleep_bg.lock().unwrap_or_else(|e| e.into_inner());
                                if !guard.active {
                                    continue;
                                }
                                let mut finish = false;
                                let mut fade_vol: Option<u8> = None;

                                match guard.mode.clone() {
                                    Some(SleepTimerMode::Duration { deadline }) => {
                                        let now = Instant::now();
                                        let rem_ms = if deadline > now {
                                            deadline.duration_since(now).as_millis() as u64
                                        } else {
                                            0
                                        };
                                        guard.remaining_ms = rem_ms;
                                        let rem_secs = rem_ms / 1000;
                                        if rem_ms == 0 {
                                            finish = true;
                                        } else if guard.fadeout_enabled && rem_secs <= 30 {
                                            guard.is_fading = true;
                                            let base = guard.initial_volume.unwrap_or(snap.volume);
                                            fade_vol = Some(calculate_faded_volume(base, rem_secs, 30));
                                        } else if !guard.is_fading {
                                            guard.initial_volume = Some(snap.volume);
                                        }
                                    }
                                    Some(SleepTimerMode::EndOfTrack { ref track_id }) => {
                                        let cur_id = snap.current_track.as_ref().map(|t| t.id.as_str());
                                        if cur_id != Some(track_id.as_str()) {
                                            finish = true;
                                        } else if snap.status == PlaybackStatus::Playing
                                            && snap.duration_ms > 1000
                                        {
                                            let rem_ms = snap.duration_ms.saturating_sub(snap.position_ms);
                                            guard.remaining_ms = rem_ms;
                                            let rem_secs = rem_ms / 1000;
                                            if rem_ms <= 400 {
                                                finish = true;
                                            } else if guard.fadeout_enabled && rem_secs <= 30 {
                                                guard.is_fading = true;
                                                let base = guard.initial_volume.unwrap_or(snap.volume);
                                                fade_vol = Some(calculate_faded_volume(base, rem_secs, 30));
                                            } else if !guard.is_fading {
                                                guard.initial_volume = Some(snap.volume);
                                            }
                                        }
                                    }
                                    None => {}
                                }

                                let saved = guard.initial_volume;
                                if finish {
                                    *guard = SleepTimerRuntime::default();
                                }
                                (finish, saved, fade_vol, tick_count.is_multiple_of(2))
                            };

                            if let Some(fv) = fade_target_vol {
                                eng_sleep.set_volume(fv);
                            }

                            if should_finish {
                                eng_sleep.pause();
                                std::thread::sleep(Duration::from_millis(150));
                                if let Some(orig) = saved_vol {
                                    eng_sleep.set_volume(orig);
                                }
                                let post_snap = eng_sleep.snapshot();
                                let (shuffled, repeat_mode) = {
                                    let qc = qc_sleep.lock().unwrap_or_else(|e| e.into_inner());
                                    (qc.shuffled, qc.repeat_mode)
                                };
                                let dto = {
                                    let db = db_sleep.lock().unwrap_or_else(|e| e.into_inner());
                                    state_event_to_playback_dto(
                                        &db,
                                        PlaybackStatus::Paused,
                                        post_snap.current_track.as_ref(),
                                        post_snap.position_ms,
                                        post_snap.duration_ms,
                                        post_snap.volume,
                                        post_snap.muted,
                                        shuffled,
                                        repeat_mode,
                                        None,
                                    )
                                };
                                let _ = app_sleep.emit("playback:state", &dto);
                            } else if emit_tick {
                                let rem_opt = sleep_remaining_ms(&sleep_bg);
                                let (shuffled, repeat_mode) = {
                                    let qc = qc_sleep.lock().unwrap_or_else(|e| e.into_inner());
                                    (qc.shuffled, qc.repeat_mode)
                                };
                                let dto = {
                                    let db = db_sleep.lock().unwrap_or_else(|e| e.into_inner());
                                    state_event_to_playback_dto(
                                        &db,
                                        snap.status,
                                        snap.current_track.as_ref(),
                                        snap.position_ms,
                                        snap.duration_ms,
                                        fade_target_vol.unwrap_or(snap.volume),
                                        snap.muted,
                                        shuffled,
                                        repeat_mode,
                                        rem_opt,
                                    )
                                };
                                let _ = app_sleep.emit("playback:state", &dto);
                            }
                        }
                    })
                    .ok();

                // Periodic playback session persistence every 10s while playing
                let eng_sess = Arc::clone(eng);
                let db_sess = Arc::clone(&db_arc);
                let qc_sess = Arc::clone(&queue_cache);
                std::thread::Builder::new()
                    .name("umimuko-session-persist".to_string())
                    .spawn(move || loop {
                        std::thread::sleep(Duration::from_secs(10));
                        let snap = eng_sess.snapshot();
                        if snap.status == PlaybackStatus::Playing {
                            let (ids, idx) = {
                                let qc = qc_sess.lock().unwrap_or_else(|e| e.into_inner());
                                let ids: Vec<String> =
                                    qc.tracks.iter().map(|t| t.id.clone()).collect();
                                let idx = snap
                                    .current_index
                                    .or(qc.current_index)
                                    .map(|i| i as isize)
                                    .unwrap_or(-1);
                                (ids, idx)
                            };
                            if !ids.is_empty() {
                                let db = db_sess.lock().unwrap_or_else(|e| e.into_inner());
                                let _ = db.save_playback_session(&PlaybackSession {
                                    queue_track_ids: ids,
                                    current_index: idx,
                                    position_ms: snap.position_ms,
                                    updated_at: unix_now_ms(),
                                });
                            }
                        }
                    })
                    .ok();
            } else {
                // Keep unused imports clean when engine is None
                let _ = RepeatMode::Off;
            }

            let lyrics_service = SpicyLyricsService::new(&cache_root);
            let scan_in_progress = Arc::new(AtomicBool::new(false));

            // Background library watcher: automatically detects newly added or modified
            // audio files (both on startup and while running, including NTFS/FUSE/mounted
            // drives where inotify can miss events) and rescans without UI flicker when idle.
            {
                let watch_db = Arc::clone(&db_arc);
                let watch_cache = cache_root.clone();
                let watch_app = app.handle().clone();
                let watch_flag = Arc::clone(&scan_in_progress);
                std::thread::Builder::new()
                    .name("umimuko-library-watcher".to_string())
                    .spawn(move || {
                        use crate::commands::LibraryScanProgressDto;
                        use crate::library::migration::resolve_pending_migration_fks;
                        use crate::library::scanner::{
                            scan_files_with_batches, SCAN_DB_BATCH_SIZE,
                        };
                        use crate::library::watcher::{
                            file_signature, filter_pending_for_scan, find_pending_changes,
                            snapshot_audio_files, update_last_attempted, DiskFileSnapshot,
                            ScanFlagGuard,
                        };

                        const WATCHER_POLL_INTERVAL: Duration = Duration::from_secs(10);
                        const WATCHER_DEBOUNCE_DELAY: Duration = Duration::from_millis(800);

                        let mut last_attempted = DiskFileSnapshot::new();
                        std::thread::sleep(Duration::from_millis(1_000));

                        loop {
                            let (folders, db_sigs) = {
                                let db = watch_db.lock().unwrap_or_else(|e| e.into_inner());
                                let dirs = db
                                    .list_folders()
                                    .unwrap_or_default()
                                    .into_iter()
                                    .map(|r| PathBuf::from(r.path))
                                    .filter(|p| p.is_dir())
                                    .collect::<Vec<_>>();
                                if dirs.is_empty() {
                                    (dirs, DiskFileSnapshot::new())
                                } else {
                                    let sigs = db
                                        .list_track_size_mtime_signatures()
                                        .unwrap_or_default();
                                    (dirs, sigs)
                                }
                            };

                            if !folders.is_empty() {
                                let snap1 = snapshot_audio_files(&folders);
                                let pending1 =
                                    find_pending_changes(&snap1, &db_sigs, &mut last_attempted);

                                if !pending1.is_empty() {
                                    // Debounce so files being copied/downloaded finish writing.
                                    std::thread::sleep(WATCHER_DEBOUNCE_DELAY);
                                    let settled = pending1.iter().all(|(p, sig)| {
                                        file_signature(Path::new(p)) == Some(*sig)
                                    });

                                    if settled {
                                        if let Some(_guard) =
                                            ScanFlagGuard::try_acquire(&watch_flag)
                                        {
                                            let fresh_sigs = {
                                                let db = watch_db
                                                    .lock()
                                                    .unwrap_or_else(|e| e.into_inner());
                                                db.list_track_file_signatures().unwrap_or_default()
                                            };

                                            let files_to_scan =
                                                filter_pending_for_scan(&pending1, &fresh_sigs);

                                            if files_to_scan.is_empty() {
                                                update_last_attempted(
                                                    &mut last_attempted,
                                                    &pending1,
                                                    &[],
                                                    &[],
                                                );
                                            } else {
                                                let total = files_to_scan.len();
                                                let _ = watch_app.emit(
                                                    "library:progress",
                                                    LibraryScanProgressDto {
                                                        scanning: true,
                                                        scanned: 0,
                                                        total,
                                                        current_file: Some(
                                                            "Updating library...".to_string(),
                                                        ),
                                                    },
                                                );

                                                let db_for_batch = Arc::clone(&watch_db);
                                                let app_for_prog = watch_app.clone();
                                                let outcome = scan_files_with_batches(
                                                    &fresh_sigs,
                                                    &files_to_scan,
                                                    &watch_cache,
                                                    SCAN_DB_BATCH_SIZE,
                                                    |prog| {
                                                        let _ = app_for_prog.emit(
                                                            "library:progress",
                                                            LibraryScanProgressDto {
                                                                scanning: true,
                                                                scanned: prog.scanned_files,
                                                                total: prog.total_files,
                                                                current_file: Some(
                                                                    prog.current_path,
                                                                ),
                                                            },
                                                        );
                                                    },
                                                    |batch| {
                                                        let db = db_for_batch
                                                            .lock()
                                                            .unwrap_or_else(|e| e.into_inner());
                                                        db.upsert_tracks_batch(batch)
                                                            .map(|_| ())
                                                            .map_err(|e| e.to_string())
                                                    },
                                                );

                                                for err in outcome.result.errors.iter().take(10) {
                                                    tracing::warn!(
                                                        "Library watcher scan error: {err}"
                                                    );
                                                }
                                                if outcome.result.errors.len() > 10 {
                                                    tracing::warn!(
                                                        "Library watcher scan had {} additional error(s)",
                                                        outcome.result.errors.len() - 10
                                                    );
                                                }

                                                update_last_attempted(
                                                    &mut last_attempted,
                                                    &pending1,
                                                    &outcome.failed_read_paths,
                                                    &outcome.failed_upsert_paths,
                                                );

                                                if outcome.result.imported_tracks > 0 {
                                                    let db = watch_db
                                                        .lock()
                                                        .unwrap_or_else(|e| e.into_inner());
                                                    let _ = resolve_pending_migration_fks(&db);
                                                }

                                                let _ = watch_app.emit(
                                                    "library:progress",
                                                    LibraryScanProgressDto {
                                                        scanning: false,
                                                        scanned: outcome.result.total_files,
                                                        total: outcome.result.total_files,
                                                        current_file: None,
                                                    },
                                                );
                                            }
                                        }
                                    }
                                }
                            }

                            std::thread::sleep(WATCHER_POLL_INTERVAL);
                        }
                    })
                    .ok();
            }

            app.manage(AppState {
                db: db_arc.clone(),
                engine,
                media_session: media_session_arc,
                lyrics_service,
                cache_root,
                sleep_timer,
                queue_cache,
                scan_in_progress,
            });
            app.manage(stats_tracker);

            // System Tray matching Main.kt
            let track_item = MenuItem::with_id(app, "tray_track", "Umimuko Music", false, None::<&str>)?;
            let play_pause_item = MenuItem::with_id(app, "tray_play_pause", "Play", false, None::<&str>)?;
            let next_item = MenuItem::with_id(app, "tray_next", "Next", false, None::<&str>)?;
            let prev_item = MenuItem::with_id(app, "tray_prev", "Previous", false, None::<&str>)?;
            let mute_item = MenuItem::with_id(app, "tray_mute", "Mute", true, None::<&str>)?;
            let toggle_window_item =
                MenuItem::with_id(app, "tray_toggle_window", "Hide Window", true, None::<&str>)?;
            let quit_item =
                MenuItem::with_id(app, "tray_quit", "Quit Umimuko Music", true, None::<&str>)?;

            let tray_menu = MenuBuilder::new(app)
                .item(&track_item)
                .separator()
                .item(&play_pause_item)
                .item(&next_item)
                .item(&prev_item)
                .separator()
                .item(&mute_item)
                .separator()
                .item(&toggle_window_item)
                .item(&quit_item)
                .build()?;

            let last_unmuted_vol = Arc::new(Mutex::new(80_u8));
            let mut tray_builder = TrayIconBuilder::with_id("main-tray")
                .menu(&tray_menu)
                .tooltip("Umimuko Music")
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        restore_main_window(tray.app_handle());
                    }
                })
                .on_menu_event(move |app, event| {
                    let state = app.state::<AppState>();
                    match event.id().as_ref() {
                        "tray_play_pause" => {
                            if let Some(ref eng) = state.engine {
                                eng.toggle_play_pause();
                            }
                        }
                        "tray_next" => {
                            if let Some(ref eng) = state.engine {
                                eng.next();
                            }
                        }
                        "tray_prev" => {
                            if let Some(ref eng) = state.engine {
                                eng.prev();
                            }
                        }
                        "tray_mute" => {
                            if let Some(ref eng) = state.engine {
                                let snap = eng.snapshot();
                                if snap.muted || snap.volume == 0 {
                                    eng.set_muted(false);
                                    if snap.volume == 0 {
                                        let restore_vol = *last_unmuted_vol
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner());
                                        eng.set_volume(restore_vol.clamp(5, 100));
                                    }
                                } else {
                                    *last_unmuted_vol
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner()) = snap.volume;
                                    eng.set_muted(true);
                                }
                            }
                        }
                        "tray_toggle_window" => {
                            if let Some(win) = app.get_webview_window("main") {
                                if win.is_visible().unwrap_or(true) {
                                    let _ = win.hide();
                                    if let Some(tray) = app.try_state::<TrayHandles>() {
                                        let _ = tray.toggle_window_item.set_text("Show Window");
                                    }
                                } else {
                                    restore_main_window(app);
                                }
                            }
                        }
                        "tray_quit" => {
                            if let Some(tracker) = app.try_state::<Arc<Mutex<ListeningStatsTracker>>>() {
                                let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
                                let mut guard = tracker.lock().unwrap_or_else(|e| e.into_inner());
                                guard.finalize(&db);
                            }
                            let _ = persist_current_playback_session(&state);
                            app.exit(0);
                        }
                        _ => {}
                    }
                });

            if let Some(icon) = load_tray_icon() {
                tray_builder = tray_builder.icon(icon);
            } else if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }

            let tray = tray_builder.build(app)?;
            app.manage(TrayHandles {
                tray,
                track_item,
                play_pause_item,
                next_item,
                prev_item,
                mute_item,
                toggle_window_item,
            });

            // Restore persisted window geometry (windowWidth, windowHeight, windowMaximized)
            {
                let geom = {
                    let db = db_arc.lock().unwrap_or_else(|e| e.into_inner());
                    load_window_geometry(&db)
                };
                if let Some(main_win) = app.get_webview_window("main") {
                    let _ = main_win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(
                        f64::from(geom.window_width),
                        f64::from(geom.window_height),
                    )));
                    if geom.window_maximized {
                        let _ = main_win.maximize();
                    }
                }
            }

            // macOS native MenuBar
            #[cfg(target_os = "macos")]
            {
                use tauri::menu::{PredefinedMenuItem, SubmenuBuilder};
                let app_submenu = SubmenuBuilder::new(app, "Umimuko Music")
                    .about(None)
                    .separator()
                    .text("menu_settings", "Settings…")
                    .separator()
                    .services()
                    .separator()
                    .hide()
                    .hide_others()
                    .show_all()
                    .separator()
                    .quit()
                    .build()?;
                let file_submenu = SubmenuBuilder::new(app, "File")
                    .text("menu_add_folder", "Add Music Folder…")
                    .separator()
                    .close_window()
                    .build()?;
                let edit_submenu = SubmenuBuilder::new(app, "Edit")
                    .undo()
                    .redo()
                    .separator()
                    .cut()
                    .copy()
                    .paste()
                    .select_all()
                    .build()?;
                let playback_submenu = SubmenuBuilder::new(app, "Playback")
                    .text("menu_play_pause", "Play / Pause")
                    .text("menu_next", "Next Track")
                    .text("menu_prev", "Previous Track")
                    .build()?;
                let window_submenu = SubmenuBuilder::new(app, "Window")
                    .minimize()
                    .item(&PredefinedMenuItem::maximize(app, Some("Zoom"))?)
                    .fullscreen()
                    .build()?;
                let menu = MenuBuilder::new(app)
                    .items(&[
                        &app_submenu,
                        &file_submenu,
                        &edit_submenu,
                        &playback_submenu,
                        &window_submenu,
                    ])
                    .build()?;
                app.set_menu(menu)?;
                app.on_menu_event(|app_handle, event| {
                    match event.id().as_ref() {
                        "menu_settings" => {
                            let _ = app_handle.emit("menu:open-settings", ());
                        }
                        "menu_add_folder" => {
                            let _ = app_handle.emit("menu:add-folder", ());
                        }
                        "menu_play_pause" => {
                            let state = app_handle.state::<AppState>();
                            if let Some(ref eng) = state.engine {
                                eng.toggle_play_pause();
                            }
                        }
                        "menu_next" => {
                            let state = app_handle.state::<AppState>();
                            if let Some(ref eng) = state.engine {
                                eng.next();
                            }
                        }
                        "menu_prev" => {
                            let state = app_handle.state::<AppState>();
                            if let Some(ref eng) = state.engine {
                                eng.prev();
                            }
                        }
                        _ => {}
                    }
                });
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "mini-player" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                    let app_handle = window.app_handle();
                    if let Some(main) = app_handle.get_webview_window("main") {
                        let _ = main.unminimize();
                        let _ = main.show();
                        let _ = main.set_focus();
                    }
                    let _ = app_handle.emit("mini-player-state", false);
                }
                return;
            }
            if window.label() != "main" {
                return;
            }
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    let state = window.state::<AppState>();
                    let _ = persist_current_playback_session(&state);
                    {
                        let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
                        let maximized = window.is_maximized().unwrap_or(false);
                        let mut geom = load_window_geometry(&db);
                        geom.window_maximized = maximized;
                        if !maximized {
                            if let (Ok(size), Ok(scale)) =
                                (window.inner_size(), window.scale_factor())
                            {
                                let lw = (size.width as f64 / scale).round() as u32;
                                let lh = (size.height as f64 / scale).round() as u32;
                                if lw >= 640 && lh >= 480 {
                                    geom.window_width = lw;
                                    geom.window_height = lh;
                                }
                            }
                        }
                        let _ = save_window_geometry(&db, &geom);
                    }
                    let close_to_tray = {
                        let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
                        load_app_settings(&db).close_to_tray
                    };
                    if close_to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                        if let Some(tray) = window.app_handle().try_state::<TrayHandles>() {
                            let _ = tray.toggle_window_item.set_text("Show Window");
                        }
                    } else {
                        if let Some(tracker) =
                            window.app_handle().try_state::<Arc<Mutex<ListeningStatsTracker>>>()
                        {
                            let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
                            let mut guard = tracker.lock().unwrap_or_else(|e| e.into_inner());
                            guard.finalize(&db);
                        }
                        // Explicitly exit so the hidden mini-player window does not keep a zombie process & tray icon alive.
                        api.prevent_close();
                        window.app_handle().exit(0);
                    }
                }
                WindowEvent::Resized(_) => {
                    if window.is_minimized().unwrap_or(false) {
                        let minimize_to_tray = {
                            let state = window.state::<AppState>();
                            let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
                            load_app_settings(&db).minimize_to_tray
                        };
                        if minimize_to_tray {
                            let _ = window.hide();
                            if let Some(tray) = window.app_handle().try_state::<TrayHandles>() {
                                let _ = tray.toggle_window_item.set_text("Show Window");
                            }
                        }
                    } else {
                        let state = window.state::<AppState>();
                        let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
                        let maximized = window.is_maximized().unwrap_or(false);
                        let mut geom = load_window_geometry(&db);
                        geom.window_maximized = maximized;
                        if !maximized {
                            if let (Ok(size), Ok(scale)) =
                                (window.inner_size(), window.scale_factor())
                            {
                                let lw = (size.width as f64 / scale).round() as u32;
                                let lh = (size.height as f64 / scale).round() as u32;
                                if lw >= 640 && lh >= 480 {
                                    geom.window_width = lw;
                                    geom.window_height = lh;
                                }
                            }
                        }
                        let _ = save_window_geometry(&db, &geom);
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_tracks,
            commands::scan_folders,
            commands::add_folder,
            commands::remove_folder,
            commands::get_unmounted_sources,
            commands::unlock_and_mount_source,
            commands::toggle_like_track,
            commands::get_track_tags,
            commands::fetch_cover_art,
            commands::update_track_tags,
            commands::delete_track,
            commands::get_pinned_track_ids,
            commands::toggle_pin_track,
            commands::get_home_pins,
            commands::toggle_home_pin,
            commands::move_home_pin,
            commands::get_playlists,
            commands::create_playlist,
            commands::rename_playlist,
            commands::add_track_to_playlist,
            commands::remove_track_from_playlist,
            commands::delete_playlist,
            commands::get_playback_state,
            commands::get_queue,
            commands::play_track,
            commands::toggle_play_pause,
            commands::next_track,
            commands::prev_track,
            commands::seek,
            commands::set_volume,
            commands::set_muted,
            commands::set_shuffle,
            commands::set_repeat,
            commands::reorder_queue,
            commands::remove_from_queue,
            commands::enqueue_tracks,
            commands::set_sleep_timer,
            commands::extend_sleep_timer,
            commands::get_lyrics,
            commands::refresh_lyrics,
            commands::clear_lyrics_cache,
            commands::set_equalizer_config,
            commands::get_eq_presets,
            commands::save_eq_preset,
            commands::delete_eq_preset,
            commands::set_crossfade_config,
            commands::set_playback_rate,
            commands::find_duplicates,
            commands::get_listening_stats,
            commands::get_settings,
            commands::save_settings,
            commands::save_playback_session,
            commands::get_playback_session,
            commands::set_window_theme,
            commands::toggle_mini_player,
        ])
        .run(tauri::generate_context!())
        .unwrap_or_else(|err| {
            eprintln!("Fatal error while running Umimuko Music: {err}");
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::db::TrackRecord;

    fn make_test_track(id: &str) -> TrackRecord {
        TrackRecord {
            id: id.to_string(),
            path: format!("/music/{id}.mp3"),
            title: "Song".to_string(),
            artist: "Artist".to_string(),
            album: "Album".to_string(),
            album_artist: "Artist".to_string(),
            genre: "Pop".to_string(),
            year: Some(2024),
            track_num: Some(1),
            disc_num: Some(1),
            duration_ms: 120_000,
            artwork_path: None,
            accent_color: None,
            added_at: 1000,
            file_size: 1024,
            modified_at: 1000,
        }
    }

    #[test]
    fn test_calculate_faded_volume_linear_boundaries() {
        assert_eq!(calculate_faded_volume(80, 30, 30), 80);
        assert_eq!(calculate_faded_volume(80, 15, 30), 40);
        assert_eq!(calculate_faded_volume(80, 0, 30), 0);
    }

    #[test]
    fn test_listening_stats_tracker_play_skip_and_short_track_rules() {
        let db = Database::open_in_memory().unwrap();
        db.upsert_track(&make_test_track("t1")).unwrap();
        db.upsert_track(&make_test_track("t2")).unwrap();

        let mut tracker = ListeningStatsTracker {
            track_id: Some("t1".to_string()),
            duration_ms: 120_000,
            accumulated_ms: 5_000, // 1s..10s -> recorded as skip
            ..Default::default()
        };
        tracker.finalize(&db);
        let totals = db.track_play_totals().unwrap();
        assert_eq!(totals.get("t1"), Some(&(0, 1, 0, None)));

        // >= 50% of a short 12s track -> recorded as play
        tracker.track_id = Some("t2".to_string());
        tracker.duration_ms = 12_000;
        tracker.accumulated_ms = 6_500;
        tracker.finalize(&db);
        let totals2 = db.track_play_totals().unwrap();
        assert_eq!(totals2.get("t2").map(|x| x.0), Some(1));
    }

    #[test]
    fn test_queue_nav_availability_respects_repeat_mode() {
        assert_eq!(queue_nav_availability(0, None, RepeatMode::Off), (false, false));
        assert_eq!(queue_nav_availability(3, Some(0), RepeatMode::Off), (true, false));
        assert_eq!(queue_nav_availability(3, Some(2), RepeatMode::Off), (false, true));
        assert_eq!(queue_nav_availability(3, Some(0), RepeatMode::All), (true, true));
    }

    #[test]
    fn test_asset_scope_dirs_excludes_data_dir_and_gates_legacy_covers() {
        let tmp =
            std::env::temp_dir().join(format!("umimuko_asset_scope_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let data_dir = tmp.join("data");
        let cache_root = tmp.join("cache");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&cache_root).unwrap();
        let db_path = data_dir.join("library.db");

        // Without legacy covers dir, only cache_root/covers-v1 is allowed.
        let dirs = asset_scope_dirs(&cache_root, &data_dir);
        assert_eq!(dirs, vec![cache_root.join("covers-v1")]);
        assert!(!dirs.iter().any(|d| db_path.starts_with(d)));

        // When legacy covers dir exists, it is included without exposing data_dir or library.db.
        let legacy = data_dir.join("cache").join("covers-v1");
        std::fs::create_dir_all(&legacy).unwrap();
        let dirs_with_legacy = asset_scope_dirs(&cache_root, &data_dir);
        assert_eq!(dirs_with_legacy, vec![cache_root.join("covers-v1"), legacy]);
        assert!(!dirs_with_legacy.iter().any(|d| db_path.starts_with(d)));
        assert!(!dirs_with_legacy.contains(&data_dir));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
