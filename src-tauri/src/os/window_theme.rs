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

/// Gives the Windows process a stable AppUserModelID (`Umimuko.Music`) for taskbar grouping and SMTC.
pub fn configure_windows_aumid() {
    #[cfg(target_os = "windows")]
    {
        let mut wide: Vec<u16> = "Umimuko.Music".encode_utf16().collect();
        wide.push(0);
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(wide.as_ptr());
        }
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
