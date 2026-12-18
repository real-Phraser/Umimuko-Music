use tauri::WebviewWindow;

/// Parses a `#RRGGBB` or `#RGB` hex color into Windows `COLORREF` (`0x00BBGGRR`).
pub fn parse_hex_colorref(hex: &str) -> Option<u32> {
    let cleaned = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    let (r, g, b) = if cleaned.len() == 3 {
        let r = u8::from_str_radix(&cleaned[0..1], 16).ok()? * 17;
        let g = u8::from_str_radix(&cleaned[1..2], 16).ok()? * 17;
        let b = u8::from_str_radix(&cleaned[2..3], 16).ok()? * 17;
        (r, g, b)
    } else if cleaned.len() == 6 {
        let r = u8::from_str_radix(&cleaned[0..2], 16).ok()?;
        let g = u8::from_str_radix(&cleaned[2..4], 16).ok()?;
        let b = u8::from_str_radix(&cleaned[4..6], 16).ok()?;
        (r, g, b)
    } else {
        return None;
    };
    Some((u32::from(b) << 16) | (u32::from(g) << 8) | u32::from(r))
}

#[cfg(target_os = "windows")]
#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: isize,
        dw_attribute: u32,
        pv_attribute: *const u32,
        cb_attribute: u32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
#[link(name = "shell32")]
extern "system" {
    fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
}

#[cfg(target_os = "windows")]
#[link(name = "advapi32")]
extern "system" {
    fn RegCreateKeyExW(
        hkey: isize,
        lp_sub_key: *const u16,
        reserved: u32,
        lp_class: *const u16,
        dw_options: u32,
        sam_desired: u32,
        lp_security_attributes: *const core::ffi::c_void,
        phk_result: *mut isize,
        lpdw_disposition: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        hkey: isize,
        lp_value_name: *const u16,
        reserved: u32,
        dw_type: u32,
        lp_data: *const u8,
        cb_data: u32,
    ) -> i32;
    fn RegCloseKey(hkey: isize) -> i32;
}

#[cfg(target_os = "windows")]
fn to_wide_null(s: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    wide.push(0);
    wide
}

/// Gives the Windows process a stable AppUserModelID (`com.umimuko.music`) for taskbar grouping
/// and SMTC, and registers its DisplayName under HKCU so Windows Control Center shows
/// "Umimuko Music" instead of "Unknown app".
pub fn configure_windows_aumid() {
    #[cfg(target_os = "windows")]
    {
        const AUMID: &str = "com.umimuko.music";
        let wide_id = to_wide_null(AUMID);
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(wide_id.as_ptr());

            // Register HKCU\Software\Classes\AppUserModelId\com.umimuko.music -> DisplayName = "Umimuko Music"
            const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
            const KEY_WRITE: u32 = 0x20006;
            const REG_SZ: u32 = 1;
            let subkey = to_wide_null(&format!(r"Software\Classes\AppUserModelId\{AUMID}"));
            let mut hkey: isize = 0;
            let mut disposition: u32 = 0;
            if RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                core::ptr::null(),
                0,
                KEY_WRITE,
                core::ptr::null(),
                &mut hkey,
                &mut disposition,
            ) == 0
            {
                let val_name = to_wide_null("DisplayName");
                let val_data = to_wide_null("Umimuko Music");
                let _ = RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    val_data.as_ptr() as *const u8,
                    (val_data.len() * 2) as u32,
                );
                let _ = RegCloseKey(hkey);
            }
        }
    }
}

/// Removes the Windows 11 DWM rectangular border and corner rounding on the transparent
/// frameless mini-player window so only the webview's rounded pill is visible.
pub fn configure_mini_player_window(window: &WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        if let Ok(hwnd) = window.hwnd() {
            let hwnd_val = hwnd.0 as isize;
            const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
            const DWMWCP_DONOTROUND: u32 = 1;
            const DWMWA_BORDER_COLOR: u32 = 34;
            const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
            unsafe {
                let corner_pref = DWMWCP_DONOTROUND;
                let _ = DwmSetWindowAttribute(
                    hwnd_val,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &corner_pref,
                    std::mem::size_of::<u32>() as u32,
                );
                let border_none = DWMWA_COLOR_NONE;
                let _ = DwmSetWindowAttribute(
                    hwnd_val,
                    DWMWA_BORDER_COLOR,
                    &border_none,
                    std::mem::size_of::<u32>() as u32,
                );
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
    }
}

/// Applies the app's dark/light theme and native title bar / caption colors
/// (macOS `NSAppearance` via `tauri::WebviewWindow::set_theme` and Windows DWM attributes).
pub fn apply_window_theme(
    window: &WebviewWindow,
    dark: bool,
    background_hex: &str,
    text_hex: &str,
) {
    let theme = if dark {
        tauri::Theme::Dark
    } else {
        tauri::Theme::Light
    };
    let _ = window.set_theme(Some(theme));

    #[cfg(target_os = "windows")]
    {
        if window.label() == "mini-player" {
            configure_mini_player_window(window);
            return;
        }
        if let Ok(hwnd) = window.hwnd() {
            let hwnd_val = hwnd.0 as isize;
            let dark_flag: u32 = if dark { 1 } else { 0 };
            unsafe {
                // DWMWA_USE_IMMERSIVE_DARK_MODE = 20 (19 on early Windows 10)
                if DwmSetWindowAttribute(
                    hwnd_val,
                    20,
                    &dark_flag,
                    std::mem::size_of::<u32>() as u32,
                ) != 0
                {
                    let _ = DwmSetWindowAttribute(
                        hwnd_val,
                        19,
                        &dark_flag,
                        std::mem::size_of::<u32>() as u32,
                    );
                }
                if let Some(bg_ref) = parse_hex_colorref(background_hex) {
                    let _ = DwmSetWindowAttribute(
                        hwnd_val,
                        35, // DWMWA_CAPTION_COLOR
                        &bg_ref,
                        std::mem::size_of::<u32>() as u32,
                    );
                }
                if let Some(fg_ref) = parse_hex_colorref(text_hex) {
                    let _ = DwmSetWindowAttribute(
                        hwnd_val,
                        36, // DWMWA_TEXT_COLOR
                        &fg_ref,
                        std::mem::size_of::<u32>() as u32,
                    );
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (background_hex, text_hex);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_hex_colorref() {
        assert_eq!(parse_hex_colorref("#123456"), Some(0x0056_3412));
        assert_eq!(parse_hex_colorref("#abc"), Some(0x00CC_BBAA));
        assert_eq!(parse_hex_colorref("FFFFFF"), Some(0x00FF_FFFF));
        assert_eq!(parse_hex_colorref("invalid"), None);
    }
}
