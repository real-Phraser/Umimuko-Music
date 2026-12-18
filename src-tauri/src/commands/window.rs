use super::settings::load_app_settings;
use super::{lock_unpoisoned, AppError, AppResult, AppState};
use crate::library::db::Database;
use crate::os::window_theme::{apply_window_theme, configure_mini_player_window};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager, State};

const SETTINGS_KEY_WINDOW_GEOMETRY: &str = "window_geometry";
static MINI_PLAYER_POSITIONED: AtomicBool = AtomicBool::new(false);

// ---------------------------------------------------------------------------
// Window Geometry & Theme DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowGeometry {
    pub window_width: u32,
    pub window_height: u32,
    pub window_maximized: bool,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            window_width: 1180,
            window_height: 800,
            window_maximized: !cfg!(target_os = "macos"),
        }
    }
}

pub fn load_window_geometry(db: &Database) -> WindowGeometry {
    db.get_setting(SETTINGS_KEY_WINDOW_GEOMETRY)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<WindowGeometry>(&s).ok())
        .map(|mut g| {
            g.window_width = g.window_width.clamp(900, 7680);
            g.window_height = g.window_height.clamp(600, 4320);
            g
        })
        .unwrap_or_default()
}

pub fn save_window_geometry(db: &Database, geom: &WindowGeometry) -> AppResult<()> {
    let json = serde_json::to_string(geom)?;
    db.set_setting(SETTINGS_KEY_WINDOW_GEOMETRY, &json)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Window Commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn set_window_theme(
    app: AppHandle,
    dark: bool,
    background: String,
    text: String,
) -> AppResult<()> {
    let app_clone = app.clone();
    app.run_on_main_thread(move || {
        for label in ["main", "mini-player"] {
            if let Some(win) = app_clone.get_webview_window(label) {
                apply_window_theme(&win, dark, &background, &text);
            }
        }
    })?;
    Ok(())
}

#[tauri::command]
pub fn toggle_mini_player(
    app: AppHandle,
    state: State<'_, AppState>,
    open: Option<bool>,
) -> AppResult<()> {
    let win = app
        .get_webview_window("mini-player")
        .ok_or_else(|| AppError::WindowNotFound("mini-player".to_string()))?;

    let should_show = match open {
        Some(v) => v,
        None => !win.is_visible().unwrap_or(false),
    };

    if should_show {
        let remember_position = {
            let db = lock_unpoisoned(&state.db);
            load_app_settings(&db).remember_mini_player_position
        };

        let width: f64 = 448.0;
        let height: f64 = if cfg!(target_os = "linux") { 68.0 } else { 80.0 };
        let _ = win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(width, height)));
        let _ = win.set_skip_taskbar(true);
        #[cfg(not(target_os = "windows"))]
        let _ = win.set_focusable(false);
        #[cfg(target_os = "windows")]
        let _ = win.set_focusable(true);
        configure_mini_player_window(&win);

        let monitor = app
            .get_webview_window("main")
            .and_then(|m| m.current_monitor().ok().flatten())
            .or_else(|| win.current_monitor().ok().flatten())
            .or_else(|| win.primary_monitor().ok().flatten());

        let previously_positioned = MINI_PLAYER_POSITIONED.swap(true, Ordering::Relaxed);
        if !remember_position || !previously_positioned {
            // Position at BottomEnd of the current monitor's work area.
            if let Some(mon) = monitor {
                let scale = mon.scale_factor();
                let wa = mon.work_area();
                let wa_x = wa.position.x as f64 / scale;
                let wa_y = wa.position.y as f64 / scale;
                let wa_w = wa.size.width as f64 / scale;
                let wa_h = wa.size.height as f64 / scale;
                let margin = 16.0;
                let x = (wa_x + wa_w - width - margin).max(wa_x);
                let y = (wa_y + wa_h - height - margin).max(wa_y);
                let _ =
                    win.set_position(tauri::Position::Logical(tauri::LogicalPosition::new(x, y)));
            }
        } else if let (Some(mon), Ok(outer_pos)) = (monitor, win.outer_position()) {
            // Clamp remembered position into monitor work area if off-screen.
            let scale = mon.scale_factor();
            let wa = mon.work_area();
            let wa_x = wa.position.x as f64 / scale;
            let wa_y = wa.position.y as f64 / scale;
            let wa_w = wa.size.width as f64 / scale;
            let wa_h = wa.size.height as f64 / scale;
            let cur_x = outer_pos.x as f64 / scale;
            let cur_y = outer_pos.y as f64 / scale;
            let max_x = (wa_x + wa_w - width).max(wa_x);
            let max_y = (wa_y + wa_h - height).max(wa_y);
            let clamped_x = cur_x.clamp(wa_x, max_x);
            let clamped_y = cur_y.clamp(wa_y, max_y);
            if (clamped_x - cur_x).abs() > 1.0 || (clamped_y - cur_y).abs() > 1.0 {
                let _ = win.set_position(tauri::Position::Logical(tauri::LogicalPosition::new(
                    clamped_x, clamped_y,
                )));
            }
        }

        win.show()?;
        configure_mini_player_window(&win);
        let _ = app.emit("mini-player-state", true);
    } else {
        win.hide()?;
        if let Some(main) = app.get_webview_window("main") {
            let _ = main.unminimize();
            let _ = main.show();
            let _ = main.set_focus();
        }
        let _ = app.emit("mini-player-state", false);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_window_geometry_roundtrip_and_clamping() {
        let db = Database::open_in_memory().unwrap();
        let def = load_window_geometry(&db);
        assert_eq!(def.window_width, 1180);
        assert_eq!(def.window_height, 800);

        save_window_geometry(
            &db,
            &WindowGeometry {
                window_width: 200,   // below 900 -> clamped to 900
                window_height: 9999, // above 4320 -> clamped to 4320
                window_maximized: true,
            },
        )
        .unwrap();
        let loaded = load_window_geometry(&db);
        assert_eq!(loaded.window_width, 900);
        assert_eq!(loaded.window_height, 4320);
        assert!(loaded.window_maximized);
    }
}
