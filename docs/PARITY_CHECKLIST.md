# Umimuko Music (`rewrite/tauri-v2`) — 110% Parity Checklist

Tracks all P0, P1, and P2 parity items audited from `main` (v0.26.1 Kotlin/Compose Desktop) to `rewrite/tauri-v2` (Tauri v2 + Rust + React 19).

---

## Wave 1A — Audio Engine, DSP, Formats, Crossfade & EQ (P0)
- [x] Enable `isomp4` and `aiff` features in `src-tauri/Cargo.toml` (`symphonia`) + add `"aiff"`/`"aif"` to `scanner.rs` so `.m4a` (AAC/ALAC) and `.aiff`/`.aif` play cleanly.
- [x] Unify `dsp.rs`, `commands.rs`, and `src/api/tauri.ts` to the exact 10 `EqualizerModel.kt` presets (`Flat`, `Bass Boost`, `Rock`, `Pop`, `Jazz`, `Classical`, `Vocal`, `Electronic`, `Acoustic`, `Club`) + default `EqConfig::default().enabled = false`.
- [x] Upgrade `Equalizer` (`dsp.rs`) biquad coefficients & DF2T state to `f64` precision.
- [x] Fix `engine.rs` crossfade handoff using dual-slot (`active_slot`) architecture so `cons_b` samples are never silenced/discarded on transition.
- [x] Port all `CrossfadeMath.kt` trigger guards (`RepeatMode::One` excluded, `duration_ms > 3000`, `position_ms > 0`, `crossfade_ms > 200`, wall-clock remaining time `50..=crossfade_ms`, `COMPLETE_REMAINING_MS = 40`, cancel on `SeekMs`/`Prev`).
- [x] Implement synchronized flush tokens (`flush_req`/`flush_ack`) to eliminate seek/track-change flush races + smooth ~5ms gain ramping (de-clicking).
- [x] Dynamic ringbuffer sizing from negotiated `(device_sr, device_ch)` + whole-frame alignment.
- [x] Pure-Rust high-quality resampling (`rubato`) + pure-Rust WSOLA pitch-preserving playback speed (`0.5x–2.0x`) + cumulative rate-safe `position_ms` tracking.
- [x] True gapless playback (`crossfade_secs == 0.0`) pre-opening next track on primary EOF without flushing `prod`.
- [x] Fix `RemoveQueueIndices` when active track is removed + auto-play when enqueueing into empty queue + default volume `80%` + `cmd_rx.recv_timeout` idle power savings + `cpal` stream error recovery.
- [x] Add `delete_eq_preset`, `set_playback_rate`, case-insensitive custom EQ preset overwrite + built-in name guard, `CrossfadeCurve` backend wiring (`EqualPower` / `Linear`), and graceful DB open error in `lib.rs`.
- [x] Restore Playback Speed slider + Delete Preset button + Crossfade Curve backend wiring in `EqualizerDialog.tsx` and `SettingsDialog.tsx`.

## Wave 1B — Library, Metadata, Cover Art, Duplicates & Migration (P0)
- [x] Port `CoverArtDownloader.kt` (iTunes → Deezer → MusicBrainz/CAA) + `Auto-Fetch Artwork` + `Disc #` + `Lyrics` editor in `TagEditorDialog.tsx` & `metadata.rs`.
- [x] Fix `DuplicatesDialog.tsx` (`deleteFile = true` after `pickBestKeeper` quality ranking) + SHA-256 quick hash + metadata normalization (`[...]`/`(...)`/`feat.`) + Tier 3 `SIZE_AND_DURATION`.
- [x] Fix `metadata.rs` atomic temp-file backup/rollback on tag write + properly clearing `year`/`track_num`/`disc_num` + updating `file_size`/`modified_at` & active queue/MediaSession.
- [x] Fix `migration.rs` for all 5 real `v0.26.1` schemas (`library-v1.properties`, `home-v1/*.properties`, `eq-presets-v1.json`, `listening-stats-v1.json`, `keybindings-v1.json`) + `PixelPlayerDesktop` fallback + post-scan FK resolution.
- [x] Fix `remove_folder` to prune tracks from DB & active queue + folder cover fallback (`cover.jpg`, `folder.jpg`, etc.) + `opus`/`wma` support or graceful handling.
- [x] Implement `HomeCoordinator` playback session persistence (`save_playback_session` / `get_playback_session` / `CONTINUE LISTENING`).

## Wave 1C — Sleep Timer, Stats, Lyrics & System Integration (P0)
- [x] Upgrade Sleep Timer backend (`lib.rs`, `commands.rs`, `SleepTimerDialog.tsx`) for 30s linear fade-out + volume restore, true `EndOfTrack`, live 1s countdown ticks, and `extend_sleep_timer`.
- [x] Upgrade Listening Stats (`lib.rs`, `db.rs`, `commands.rs`) for `>= 10s || >= 50%` play rule, `skip_count` (`1s..10s`), `RepeatMode::One` recount, and `SUM(duration_played_ms)`.
- [x] Implement `clear_lyrics_cache` (`service.rs` + `commands.rs` + `SettingsDialog.tsx`) and stop disk-caching sidecar/embedded lyrics.
- [x] Fix `SpicyLyricsParser` (`[offset:+/-ms]`, TTML inter-span whitespace, `x-bg`, `agent != "v1"`, Spicy JSON `StartTime`/`EndTime`/`SongWriters`/`Uploader`) & `SpicyLyricsView` (`playbackRate`, duet `oppositeAligned`, light theme contrast, `hasApiKey`, credits).
- [x] Unify `KeybindingManager` persistence in SQLite `AppSettings`, capture-phase `keydown` + `keyup` consumption, `!combo.hasModifiers()` input suppression, and macOS system shortcuts.

## Wave 1D — Frontend P0 Bugs, Contrast & Theme (P0)
- [x] Fix `QueueDrawer.tsx` `"Save as playlist"` modal immediately closing (`useEffect` dependency bug).
- [x] Port `FullPlayer` exact WCAG contrast resolver (`FullPlayerContrastTest.kt`) + fix `LIGHT_MINIMAL` hardcoded `hover:bg-white/10` and untinted `appIconUrl`.
- [x] Port `FullPlayer` 4-ellipse ambient drift (`13s`/`17s`/`21s`) + drifting blurred cover + remove unwanted center spotlight; restore `secondary`/`onSecondary` on all 7 fixed theme presets.
- [x] Port `DialogMotion` (`170ms` fade + `0.96 -> 1.0` scale) across all dialogs and `QueueDrawer`.
- [x] Port `WindowTheme.kt` (Windows DWM dark/caption color + macOS `NSAppearance`) and persist `themePreset` + `startupIntro` in SQLite `AppSettings` (fixing `adaptiveAccent` & `Follow System` conflicts).

## Wave 2 — P1 Functional, Motion & Cross-Platform Parity
- [x] Port `HomeHero` launch choreography, staggered `Modifier.entrance`, `EmphasizedDecelerate` (`cubic-bezier(0.05, 0.7, 0.1, 1.0)`), and `HomeSkeleton`.
- [x] Port `LibraryIndex` + `ArtistNames` collaborator splitting, folder-fallback album grouping, and all 8 `TrackSortingSystem` sort modes + tie-breakers + `nullsLast`.
- [x] Complete playlist ops (rename, remove track from playlist, pin/unpin playlist to Home, sort inside playlist) + ordered `(type, id)` Home pins + `Move pin left/right` + album detail navigation.
- [x] Fix `FloatingPlayer` (`MiniPlayer`) `448x80`, `focusable: false`, `BottomEnd`, `PlayerBar` collapse/expand (`130ms`/`150ms`), Linux non-transparent fallback, and `CloseRequested` restore.
- [x] Add monotonic queue entry `key`s, shuffled order visibility in `QueueDrawer`, `DragOverlay`, and fullscreen `QueueTheme`.
- [x] Add `AutoHideListScrollbar` (`ScrollIndicators.kt`), `HoverLinkText`, `Artwork` `active` state + `size/4` radius, `PlayerBar` error banner & `Add to playlist` modal.
- [x] Add window geometry persistence (`windowWidth`, `windowHeight`, `windowMaximized`), macOS native MenuBar, Windows AUMID, `MediaSession` clear/tag-refresh/playback-rate sync, and `tauri-plugin-opener` for external links.

## Wave 3 — P2 Performance, Virtualization, Tests & Cross-Platform CI
- [x] Release `state.db` mutex before disk scans/hashing; batch scanner SQLite transactions + WAL mode; cache cover art check before decode + 36-bin HSV accent extraction + `dirs::cache_dir()`.
- [x] Virtualize `LibraryView` & `QueueDrawer` lists; fix $O(N^2)$ `queueIds` in `LibraryView.tsx`; isolate `BouncingText` (`rAF` DOM transform) and playback-tick subscriptions.
- [x] Expand Rust unit/integration tests (34 → 100+) and Vitest frontend test suite (0 → 40+).
- [x] Migrate `.github/workflows/ci.yml` and `release.yml` to Tauri v2 + Rust + Node 22 matrix (`x64` & `arm64` on macOS, Windows, Linux).
- [x] Final panic/security audit (`.unwrap()`, `reqwest` timeouts, path sanitization) + `README.md` / `ARCHITECTURE.md` update.
