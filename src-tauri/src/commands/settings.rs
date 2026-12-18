use super::audio::{
    apply_crossfade_to_engine, apply_eq_to_engine, apply_playback_rate_to_engine,
    clamp_playback_rate, CrossfadeConfigDto, EqualizerConfigDto,
};
use super::{lock_unpoisoned, unix_now_secs, AppResult, AppState};
use crate::library::db::Database;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tauri::{AppHandle, Emitter, State};

const SETTINGS_KEY_APP: &str = "app_settings";

// ---------------------------------------------------------------------------
// Settings DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingsConfigDto {
    pub play_pause: String,
    pub next_track: String,
    pub prev_track: String,
    pub volume_up: String,
    pub volume_down: String,
    pub toggle_mute: String,
    pub toggle_lyrics: String,
    pub toggle_queue: String,
    pub focus_search: String,
}

impl Default for KeybindingsConfigDto {
    fn default() -> Self {
        Self {
            play_pause: "Space".to_string(),
            next_track: "ArrowRight".to_string(),
            prev_track: "ArrowLeft".to_string(),
            volume_up: "ArrowUp".to_string(),
            volume_down: "ArrowDown".to_string(),
            toggle_mute: "KeyM".to_string(),
            toggle_lyrics: "KeyL".to_string(),
            toggle_queue: "KeyQ".to_string(),
            focus_search: "KeyF".to_string(),
        }
    }
}

fn default_startup_intro() -> bool {
    true
}

fn default_playback_rate() -> f32 {
    1.0
}

fn default_theme_preset() -> String {
    "dynamic".to_string()
}

fn default_lyrics_source() -> String {
    "spicy".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettingsDto {
    pub theme: String,
    #[serde(default = "default_theme_preset")]
    pub theme_preset: String,
    pub adaptive_accent: bool,
    pub folders: Vec<String>,
    #[serde(alias = "spicy_lyrics_api_key")]
    pub spicy_lyrics_api_key: String,
    pub crossfade: CrossfadeConfigDto,
    pub equalizer: EqualizerConfigDto,
    pub keybindings: KeybindingsConfigDto,
    #[serde(default)]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub close_to_tray: bool,
    #[serde(default = "default_startup_intro")]
    pub startup_intro: bool,
    #[serde(default = "default_playback_rate")]
    pub playback_rate: f32,
    #[serde(default)]
    pub show_mini_player_on_close: bool,
    #[serde(default)]
    pub reduce_animations: bool,
    #[serde(default)]
    pub full_player_os_fullscreen: bool,
    #[serde(default)]
    pub remember_mini_player_position: bool,
    #[serde(default = "default_lyrics_source")]
    pub lyrics_source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut_bindings: Option<serde_json::Value>,
}

impl Default for AppSettingsDto {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            theme_preset: default_theme_preset(),
            adaptive_accent: true,
            folders: Vec::new(),
            spicy_lyrics_api_key: String::new(),
            crossfade: CrossfadeConfigDto::default(),
            equalizer: EqualizerConfigDto::default(),
            keybindings: KeybindingsConfigDto::default(),
            minimize_to_tray: false,
            close_to_tray: false,
            startup_intro: true,
            playback_rate: 1.0,
            show_mini_player_on_close: false,
            reduce_animations: false,
            full_player_os_fullscreen: false,
            remember_mini_player_position: false,
            lyrics_source: default_lyrics_source(),
            shortcut_bindings: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Settings Persistence Helpers
// ---------------------------------------------------------------------------

pub fn load_app_settings(db: &Database) -> AppSettingsDto {
    let mut settings = db
        .get_setting(SETTINGS_KEY_APP)
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str::<AppSettingsDto>(&json).ok())
        .unwrap_or_default();

    if settings.spicy_lyrics_api_key.trim().is_empty() {
        for key in [
            "spicyLyricsApiKey",
            "spicy_lyrics_api_key",
            "legacy.spicyLyricsApiKey",
            "legacy.spicy_lyrics_api_key",
            "legacy.apiKey",
        ] {
            if let Ok(Some(val)) = db.get_setting(key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    settings.spicy_lyrics_api_key = trimmed.to_string();
                    break;
                }
            }
        }
    }

    if let Ok(folders) = db.list_folders() {
        let db_folders: Vec<String> = folders.into_iter().map(|f| f.path).collect();
        if !db_folders.is_empty() {
            settings.folders = db_folders;
        }
    }
    settings
}

pub(crate) fn save_app_settings_to_db(
    db: &Database,
    settings: &AppSettingsDto,
) -> AppResult<()> {
    let json = serde_json::to_string(settings)?;
    db.set_setting(SETTINGS_KEY_APP, &json)?;

    let existing_folders: HashSet<String> =
        db.list_folders()?.into_iter().map(|f| f.path).collect();
    let desired: HashSet<String> = settings.folders.iter().cloned().collect();
    let now = unix_now_secs();

    for f in &desired {
        if !existing_folders.contains(f) {
            let _ = db.add_folder(f, now);
        }
    }
    for f in &existing_folders {
        if !desired.contains(f) {
            let _ = db.remove_folder(f);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Settings Commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> AppResult<AppSettingsDto> {
    let db = lock_unpoisoned(&state.db);
    Ok(load_app_settings(&db))
}

#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    mut settings: AppSettingsDto,
) -> AppResult<AppSettingsDto> {
    settings.playback_rate = clamp_playback_rate(settings.playback_rate);
    if let Some(ref engine) = state.engine {
        apply_eq_to_engine(engine, &settings.equalizer);
        apply_crossfade_to_engine(engine, &settings.crossfade);
        apply_playback_rate_to_engine(engine, settings.playback_rate);
    }
    let db = lock_unpoisoned(&state.db);
    save_app_settings_to_db(&db, &settings)?;
    let _ = app.emit("settings:updated", &settings);
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_settings_roundtrip_and_legacy_defaults() {
        let db = Database::open_in_memory().unwrap();

        let defaults = load_app_settings(&db);
        assert!(!defaults.minimize_to_tray);
        assert!(!defaults.close_to_tray);
        assert!(defaults.startup_intro);
        assert!((defaults.playback_rate - 1.0).abs() < f32::EPSILON);

        let custom = AppSettingsDto {
            minimize_to_tray: true,
            close_to_tray: true,
            startup_intro: false,
            playback_rate: 1.5,
            remember_mini_player_position: true,
            ..AppSettingsDto::default()
        };
        save_app_settings_to_db(&db, &custom).unwrap();

        let loaded = load_app_settings(&db);
        assert!(loaded.minimize_to_tray);
        assert!(loaded.close_to_tray);
        assert!(!loaded.startup_intro);
        assert!(loaded.remember_mini_player_position);
        assert!((loaded.playback_rate - 1.5).abs() < f32::EPSILON);

        // Legacy JSON missing new fields should still deserialize with defaults.
        let legacy_json = r#"{
            "theme": "light",
            "adaptiveAccent": false,
            "folders": [],
            "spicyLyricsApiKey": "",
            "crossfade": { "enabled": false, "durationMs": 3000, "gapless": true },
            "equalizer": { "enabled": false, "preampDb": 0.0, "bands": [0,0,0,0,0,0,0,0,0,0], "presetName": "Flat" },
            "keybindings": {
                "playPause": "Space",
                "nextTrack": "ArrowRight",
                "prevTrack": "ArrowLeft",
                "volumeUp": "ArrowUp",
                "volumeDown": "ArrowDown",
                "toggleMute": "KeyM",
                "toggleLyrics": "KeyL",
                "toggleQueue": "KeyQ",
                "focusSearch": "KeyF"
            },
            "minimizeToTray": true,
            "showMiniPlayerOnClose": false
        }"#;
        db.set_setting(SETTINGS_KEY_APP, legacy_json).unwrap();
        let migrated = load_app_settings(&db);
        assert_eq!(migrated.theme, "light");
        assert!(migrated.minimize_to_tray);
        assert!(!migrated.close_to_tray);
        assert!(migrated.startup_intro);
        assert!(!migrated.remember_mini_player_position);
        assert!((migrated.playback_rate - 1.0).abs() < f32::EPSILON);
    }
}
