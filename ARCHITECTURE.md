# Umimuko Music — Architecture

Umimuko Music (`0.26.1`) is an offline-first desktop music player built with **Tauri v2**, a **Rust** audio/library backend (`src-tauri/`), and a **React 19 + TypeScript + Zustand + Tailwind CSS v4** frontend (`src/`).

---

## 1. High-Level System Overview

```
┌──────────────────────────────────────────────────────────────────────────┐
│ Frontend (WebView: React 19 + Zustand + Tailwind v4)                     │
│  ├── Main Window (index.html)                                            │
│  │    ├── HomeScreen, LibraryView (virtualized), QueueDrawer (virtualized)│
│  │    ├── PlayerBar (isolated progress), FullPlayer, SpicyLyricsView     │
│  │    └── Dialogs (Settings, EQ, SleepTimer, Stats, Duplicates, TagEdit) │
│  └── MiniPlayer Window (index.html?window=mini-player)                   │
├──────────────────────────────────────────────────────────────────────────┤
│ Tauri v2 IPC Bridge (Commands & Events + Asset Protocol)                 │
├──────────────────────────────────────────────────────────────────────────┤
│ Rust Backend (src-tauri/src/)                                            │
│  ├── audio/   Symphonia → Rubato → WSOLA → f64 Biquad EQ → CPAL          │
│  ├── library/ SQLite WAL (db.rs), lock-free scanner, artwork, duplicates │
│  ├── lyrics/  TTML / LRC / Spicy JSON parser + SpicyLyricsService        │
│  ├── os/      Souvlaki MediaSession, Tray, macOS MenuBar, WindowTheme    │
│  └── commands/ {mod,audio,library,lyrics,settings,window}.rs + lib.rs    │
└──────────────────────────────────────────────────────────────────────────┘
```

---

## 2. Rust Backend (`src-tauri/src/`)

### 2.1 Audio Engine & DSP (`src-tauri/src/audio/`)
- **`decoder.rs`**: `Symphonia` multi-format decoder supporting MP3, FLAC, AAC/M4A, ALAC, OGG Vorbis, WAV, and AIFF/AIF, with accurate frame-level seeking.
- **`dsp.rs`**:
  - 10-band `f64` Direct-Form II Transposed peaking biquad `Equalizer` (`31 Hz`–`16 kHz`), preamp (`-15..+15 dB`), band gains (`-12..+12 dB`), and 10 built-in presets (`Flat`, `Bass Boost`, `Rock`, `Pop`, `Jazz`, `Classical`, `Vocal`, `Electronic`, `Acoustic`, `Club`).
  - `CrossfadeMath`: trigger guards (`RepeatMode::One` excluded, `duration_ms > 3000`, `crossfade_ms > 200`, `COMPLETE_REMAINING_MS = 40`, rate-adjusted remaining time) and `EqualPower` (`cos/sin`) / `Linear` gain curves.
- **`time_stretch.rs`**: Pure-Rust WSOLA (`WsolaTimeStretcher`) pitch-preserving time stretching (`0.5x–2.0x`) with zero-copy `1.0x` passthrough.
- **`queue.rs`**: `EditableQueue` with monotonic `u64` entry `keys`, deterministic seeded `shuffle_order`, `RepeatMode::{Off, All, One}`, `play_next`, `add_to_queue`, `reorder`, and active-index-safe `remove_indices`.
- **`engine.rs`**: Dual-slot (`active_slot`) decode thread + lock-free `ringbuf` sized from negotiated `(device_sr, device_ch)`, `rubato` resampling, synchronized `flush_req`/`flush_ack` tokens, ~5ms de-click gain ramping, true gapless pre-opening (`crossfade_secs == 0.0`), and `cpal` stream recovery.

### 2.2 Library, SQLite WAL, Cover Art & Migration (`src-tauri/src/library/`)
- **`db.rs`**: SQLite configured with `PRAGMA journal_mode = WAL`, `PRAGMA synchronous = NORMAL`, `PRAGMA busy_timeout = 5000`, and `PRAGMA foreign_keys = ON`. Provides `upsert_tracks_batch` (single-transaction cached prepared statement) and `list_track_file_signatures` for fast incremental scans. Platform directories are resolved via `app_data_dir()` and `app_cache_dir()` (`dirs::cache_dir()`).
- **`scanner.rs`**: `scan_folders_with_batches` walks directories, skips unchanged tracks (`file_size`, `modified_at`, and artwork presence), reads tags with `lofty`, falls back to folder covers (`cover.jpg`, `folder.jpg`, etc.), and flushes 250-track batches to SQLite without holding `state.db` across disk I/O.
- **`artwork.rs`**: Content-addressed (`SHA-256`) 512px PNG cover cache under `<cache_dir>/covers-v1/` with in-memory `COVER_MEMORY_CACHE` and `.accent` sidecars so cache hits perform **zero** image decodes. Implements 36-bin HSV hue-bucketing (`extract_dominant_accent_color`) ported from `ArtworkStore.java`.
- **`duplicates.rs`**: 4-tier duplicate detection (normalized path, SHA-256 quick hash on head+tail, normalized metadata + duration tolerance, size + duration) executed off the DB lock inside `tokio::task::spawn_blocking`.
- **`metadata.rs` & `cover_art.rs`**: Atomic backup/rollback tag & picture writing (`lofty`), plus multi-provider artwork downloader (iTunes → Deezer → MusicBrainz/CAA) with strict `reqwest` timeouts and 16 MiB payload caps.
- **`migration.rs`**: One-time idempotent importer for legacy `v0.26.1` (`PixelPlayerDesktop` / `Umimuko Music`) `.properties` and `.json` files with post-scan foreign-key resolution.

### 2.3 Lyrics & OS Integration (`src-tauri/src/lyrics/`, `src-tauri/src/os/`)
- **`lyrics/parser.rs` & `service.rs`**: Supports Spicy JSON (syllable/line/static + credits), TTML (`x-bg`, `ttm:agent` duet alignment, inter-span whitespace), and LRC (`[offset:+/-ms]`, multi-timestamp lines). Resolves in order: memory cache → `spicy-lyrics-v2` disk cache (remote only) → Spicy Lyrics API → local sidecars (`.ttml`/`.lrc`) → embedded tags.
- **`os/media_session.rs` & `window_theme.rs`**: Cross-platform `souvlaki` media controls, Windows AUMID + DWM caption theming, macOS `NSAppearance` + native MenuBar, system tray, and persisted `WindowGeometry`.

---

## 3. Frontend (`src/`)

- **State Management (`src/store/`)**:
  - `usePlayerStore`: Subscribes to `playback:tick`, `playback:state`, `queue:updated`, `mini-player-state`, and `playback:error`. Tick updates are isolated so only `PlayerBarProgress`, `FullPlayerProgressBar`, and `SpicyLyricsView` subscribe to `playback.positionMs`; all other components use narrow primitive selectors.
  - `useLibraryStore` & `useSettingsStore`: Manage tracks, playlists, Home pins, sort state, dialogs, equalizer, crossfade, theme presets, and keybindings.
- **Virtualization & `rAF` Motion**:
  - `src/utils/useVirtualList.ts`: Prefix-sum + binary-search virtualizer (`LibraryView` and `QueueDrawer`) with `pinnedIndices` support so active `@dnd-kit/sortable` drag items and open context menus never unmount during scroll.
  - `src/components/BouncingText.tsx`: Mutates `style.transform = translate3d(...)` directly inside `requestAnimationFrame` with `ResizeObserver` measurement and zero React state ticks.
- **Theming (`src/theme/ThemeProvider.tsx`)**: 7 fixed Material 3 presets + album-adaptive accent palette generation + WCAG contrast resolver in `FullPlayer.tsx`.

---

## 4. Security & Testing

- **Security Hardening**: Explicit Tauri v2 CSP in `src-tauri/tauri.conf.json`, canonicalized/sanitized folder & track paths (`sanitize_dir_path`, `canonicalize_clean`, library-root containment check on `delete_track` with `delete_file = true`), bounded `reqwest` timeouts and response size caps, and zero non-test `.unwrap()`/`.expect()` calls.
- **Testing & CI**:
  - Rust: `cargo test --manifest-path src-tauri/Cargo.toml` (100+ unit & integration tests) and `cargo clippy --all-targets -- -D warnings`.
  - Frontend: `npx vitest run` (40+ unit & SSR component tests), `npm run typecheck`, and `npm run build`.
  - GitHub Actions (`.github/workflows/ci.yml` & `release.yml`): 6-target matrix across Linux (`x64`, `arm64`), macOS (`arm64`, `x64`), and Windows (`x64`, `arm64`).
