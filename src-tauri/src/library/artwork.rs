use image::{imageops::FilterType, DynamicImage, GenericImageView};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

pub const MAX_COVER_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_IMAGE_PIXELS: u64 = 100_000_000;
const THUMBNAIL_MAX_DIM: u32 = 512;

#[derive(Debug, Error)]
pub enum ArtworkError {
    #[error("Image decode/encode error: {0}")]
    Image(#[from] image::ImageError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid artwork input: {0}")]
    InvalidInput(&'static str),
}

pub type ArtworkResult<T> = Result<T, ArtworkError>;

static COVER_MEMORY_CACHE: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();

fn cover_memory_cache() -> &'static Mutex<HashMap<PathBuf, String>> {
    COVER_MEMORY_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Computes a deterministic 64-bit FNV-1a hex digest.
pub fn fnv1a_hex(data: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Computes a lowercase SHA-256 hex digest matching `ArtworkStore.java`.
pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn is_valid_accent_hex(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() == 7
        && trimmed.starts_with('#')
        && trimmed[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// Saves cover art bytes into `<cache_root>/covers-v1/<sha256>.png` (checking memory and disk
/// caches before decoding) and returns `(cached_path, accent_hex_color)`.
pub fn save_cover_to_cache(
    cache_root: &Path,
    image_bytes: &[u8],
) -> ArtworkResult<(PathBuf, String)> {
    save_cover_to_cache_inner(cache_root, image_bytes).map(|(p, accent, _)| (p, accent))
}

/// Internal helper returning `(cached_path, accent_hex, decoded_image)` so tests can verify
/// that cache hits perform zero image decodes.
pub(crate) fn save_cover_to_cache_inner(
    cache_root: &Path,
    image_bytes: &[u8],
) -> ArtworkResult<(PathBuf, String, bool)> {
    if image_bytes.is_empty() {
        return Err(ArtworkError::InvalidInput("empty cover art payload"));
    }
    if image_bytes.len() > MAX_COVER_BYTES {
        return Err(ArtworkError::InvalidInput("cover art exceeds 16 MiB limit"));
    }

    let key = sha256_hex(image_bytes);
    let covers_dir = cache_root.join("covers-v1");
    let target_path = covers_dir.join(format!("{key}.png"));
    let accent_sidecar = covers_dir.join(format!("{key}.accent"));

    // Step A: In-memory cache hit (0 decodes, 0 image reads)
    if let Ok(guard) = cover_memory_cache().lock() {
        if let Some(accent) = guard.get(&target_path) {
            if target_path.is_file() {
                return Ok((target_path, accent.clone(), false));
            }
        }
    }

    // Step B: Disk cache hit before decoding raw input bytes
    if target_path.is_file() {
        if let Ok(raw_accent) = std::fs::read_to_string(&accent_sidecar) {
            let trimmed = raw_accent.trim().to_string();
            if is_valid_accent_hex(&trimmed) {
                if let Ok(mut guard) = cover_memory_cache().lock() {
                    guard.insert(target_path.clone(), trimmed.clone());
                }
                return Ok((target_path, trimmed, false));
            }
        }

        // Legacy cached PNG without `.accent` sidecar: decode the downscaled thumbnail only
        if let Ok(cached_img) = image::open(&target_path) {
            let accent = extract_dominant_accent_color(&cached_img);
            let _ = std::fs::write(&accent_sidecar, &accent);
            if let Ok(mut guard) = cover_memory_cache().lock() {
                guard.insert(target_path.clone(), accent.clone());
            }
            return Ok((target_path, accent, true));
        }
    }

    // Step C: Cache miss — decode, validate dimensions, resize to max 512px, atomic write
    std::fs::create_dir_all(&covers_dir)?;
    let img = image::load_from_memory(image_bytes)?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 || (u64::from(w) * u64::from(h)) > MAX_IMAGE_PIXELS {
        return Err(ArtworkError::InvalidInput("invalid image dimensions"));
    }

    let resized = if w > THUMBNAIL_MAX_DIM || h > THUMBNAIL_MAX_DIM {
        img.resize(THUMBNAIL_MAX_DIM, THUMBNAIL_MAX_DIM, FilterType::Triangle)
    } else {
        img
    };
    let accent = extract_dominant_accent_color(&resized);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = covers_dir.join(format!("cover-tmp-{}-{nanos}.png", std::process::id()));
    if let Err(err) = resized.save_with_format(&tmp_path, image::ImageFormat::Png) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    if let Err(err) = std::fs::rename(&tmp_path, &target_path) {
        // On Windows, rename over an existing file can fail if a concurrent reader created it.
        if !target_path.is_file() {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err.into());
        }
        let _ = std::fs::remove_file(&tmp_path);
    }

    let _ = std::fs::write(&accent_sidecar, &accent);
    if let Ok(mut guard) = cover_memory_cache().lock() {
        guard.insert(target_path.clone(), accent.clone());
    }

    Ok((target_path, accent, true))
}

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;

    let s = if max == 0.0 { 0.0 } else { delta / max };
    let h = if delta == 0.0 {
        0.0
    } else {
        let mut hue = if (max - rf).abs() < f32::EPSILON {
            (gf - bf) / delta
        } else if (max - gf).abs() < f32::EPSILON {
            2.0 + (bf - rf) / delta
        } else {
            4.0 + (rf - gf) / delta
        };
        hue /= 6.0;
        if hue < 0.0 {
            hue += 1.0;
        }
        hue
    };
    (h, s, max)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    if s <= 0.0 {
        let ch = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        return (ch, ch, ch);
    }
    let h_wrapped = h.rem_euclid(1.0) * 6.0;
    let i = h_wrapped.floor() as i32;
    let f = h_wrapped - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let (rf, gf, bf) = match i {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    (
        (rf.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (gf.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (bf.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
    )
}

/// Extracts a vibrant dominant/accent hex color (`#RRGGBB`) from an album cover image
/// using the exact 36-bin HSV hue-bucketing algorithm from `ArtworkStore.java`.
pub fn extract_dominant_accent_color(img: &DynamicImage) -> String {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return "#9CCAFF".to_string();
    }

    let step_x = (w / 64).max(1) as usize;
    let step_y = (h / 64).max(1) as usize;

    let mut scores = [0.0_f64; 36];
    let mut red = [0.0_f64; 36];
    let mut green = [0.0_f64; 36];
    let mut blue = [0.0_f64; 36];
    let mut weights = [0.0_f64; 36];
    let mut gray = 0.0_f64;
    let mut gray_count = 0_usize;

    for y in (0..h as usize).step_by(step_y) {
        for x in (0..w as usize).step_by(step_x) {
            let [r, g, b, a] = img.get_pixel(x as u32, y as u32).0;
            if a < 128 {
                continue;
            }
            let (hv, sv, vv) = rgb_to_hsv(r, g, b);
            gray += (f64::from(r) + f64::from(g) + f64::from(b)) / 3.0;
            gray_count += 1;

            if sv < 0.24 || vv < 0.12 {
                continue;
            }
            let bin = ((hv * 36.0) as usize).min(35);
            let weight = f64::from(sv) * f64::from(vv).sqrt();
            scores[bin] += weight;
            red[bin] += f64::from(r) * weight;
            green[bin] += f64::from(g) * weight;
            blue[bin] += f64::from(b) * weight;
            weights[bin] += weight;
        }
    }

    let mut best = 0_usize;
    for i in 1..scores.len() {
        if scores[i] > scores[best] {
            best = i;
        }
    }

    if weights[best] == 0.0 {
        if gray_count == 0 {
            return "#9CCAFF".to_string();
        }
        let shade = (gray / gray_count as f64).clamp(55.0, 120.0) as u8;
        return format!("#{shade:02X}{shade:02X}{shade:02X}");
    }

    let r_avg = (red[best] / weights[best]) as u8;
    let g_avg = (green[best] / weights[best]) as u8;
    let b_avg = (blue[best] / weights[best]) as u8;
    let (h2, s2, v2) = rgb_to_hsv(r_avg, g_avg, b_avg);
    // A nearly black but colored cover still needs a visible accent.
    let (rf, gf, bf) = hsv_to_rgb(h2, s2.max(0.35), v2.max(0.42));
    format!("#{rf:02X}{gf:02X}{bf:02X}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn test_extract_dominant_accent_color_vibrant() {
        let img = DynamicImage::ImageRgba8(ImageBuffer::from_pixel(
            32,
            32,
            Rgba([30, 144, 255, 255]),
        ));
        let hex = extract_dominant_accent_color(&img);
        assert!(hex.starts_with('#') && hex.len() == 7);
        assert_eq!(hex, "#1E90FF");
    }

    #[test]
    fn test_artwork_palette_checks_dark_cover_retains_colored_accent() {
        // Port of ArtworkPaletteChecks.java: 100x100 #030303 with 12x30 #1A66C4 corner patch
        let mut buf = ImageBuffer::from_pixel(100, 100, Rgba([3, 3, 3, 255]));
        for y in 0..30 {
            for x in 0..12 {
                buf.put_pixel(x, y, Rgba([0x1A, 0x66, 0xC4, 255]));
            }
        }
        let hex = extract_dominant_accent_color(&DynamicImage::ImageRgba8(buf));
        let r = u8::from_str_radix(&hex[1..3], 16).unwrap();
        let b = u8::from_str_radix(&hex[5..7], 16).unwrap();
        assert!(
            b >= 100 && b > r.saturating_mul(2),
            "Colored region lost to dark background: {hex}"
        );
    }

    #[test]
    fn test_artwork_palette_checks_monochrome_black_fallback() {
        // Port of ArtworkPaletteChecks.java: 50x50 pure black -> visible gray >= 48
        let buf = ImageBuffer::from_pixel(50, 50, Rgba([0, 0, 0, 255]));
        let hex = extract_dominant_accent_color(&DynamicImage::ImageRgba8(buf));
        let r = u8::from_str_radix(&hex[1..3], 16).unwrap();
        let g = u8::from_str_radix(&hex[3..5], 16).unwrap();
        let b = u8::from_str_radix(&hex[5..7], 16).unwrap();
        assert!(r >= 48 && r == g && g == b, "Dark monochrome fallback must be visible gray: {hex}");
    }

    #[test]
    fn test_extract_dominant_accent_color_transparent_fallback() {
        let buf = ImageBuffer::from_pixel(16, 16, Rgba([0, 0, 0, 0]));
        let hex = extract_dominant_accent_color(&DynamicImage::ImageRgba8(buf));
        assert_eq!(hex, "#9CCAFF");
    }

    #[test]
    fn test_save_cover_to_cache_creates_png() {
        let tmp = std::env::temp_dir().join(format!("umimuko_art_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let img = DynamicImage::ImageRgba8(ImageBuffer::from_pixel(
            8,
            8,
            Rgba([220, 60, 80, 255]),
        ));
        let mut bytes = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();

        let (path, hex) = save_cover_to_cache(&tmp, &bytes).unwrap();
        assert!(path.exists());
        assert!(path.to_string_lossy().contains("covers-v1"));
        assert!(hex.starts_with('#'));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_save_cover_to_cache_hits_memory_and_disk_before_decode() {
        let tmp = std::env::temp_dir().join(format!("umimuko_art_hit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let img = DynamicImage::ImageRgba8(ImageBuffer::from_pixel(
            16,
            16,
            Rgba([45, 180, 90, 255]),
        ));
        let mut bytes = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();

        // First store: cache miss -> decodes image
        let (path1, hex1, decoded1) = save_cover_to_cache_inner(&tmp, &bytes).unwrap();
        assert!(decoded1);

        // Second store: memory cache hit -> 0 decodes
        let (path2, hex2, decoded2) = save_cover_to_cache_inner(&tmp, &bytes).unwrap();
        assert_eq!(path1, path2);
        assert_eq!(hex1, hex2);
        assert!(!decoded2);

        // Clear memory cache entry to simulate cold restart: disk .png + .accent hit -> 0 decodes
        if let Ok(mut guard) = cover_memory_cache().lock() {
            guard.remove(&path1);
        }
        let (path3, hex3, decoded3) = save_cover_to_cache_inner(&tmp, &bytes).unwrap();
        assert_eq!(path1, path3);
        assert_eq!(hex1, hex3);
        assert!(!decoded3);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_save_cover_to_cache_downscales_and_validates_limits() {
        let tmp = std::env::temp_dir().join(format!("umimuko_art_lim_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        assert!(save_cover_to_cache(&tmp, &[]).is_err());
        let oversized = vec![0u8; MAX_COVER_BYTES + 1];
        assert!(save_cover_to_cache(&tmp, &oversized).is_err());

        let big = DynamicImage::ImageRgba8(ImageBuffer::from_pixel(
            800,
            600,
            Rgba([200, 100, 40, 255]),
        ));
        let mut bytes = Vec::new();
        big.write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
        let (path, _) = save_cover_to_cache(&tmp, &bytes).unwrap();
        let saved = image::open(&path).unwrap();
        assert!(saved.width() <= 512 && saved.height() <= 512);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
