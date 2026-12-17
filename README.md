<div align="left">

[ فارسی](README-FA.md)

</div>


<div align="center">

<img src="docs/logo.png" width="96" alt="Umimuko Music logo"/>

# Umimuko Music

**A clean, offline-first music player for Windows, macOS, and Linux — no streaming, no accounts, just your music.**
---------
[![Release](https://img.shields.io/github/v/release/real-Phraser/umimuko-music?style=flat-square&color=00A8BF)](https://github.com/real-Phraser/umimuko-music/releases)
[![Windows](https://img.shields.io/badge/Windows-x64%20%7C%20ARM64-0078d4?style=flat-square&logo=windows&logoColor=white)](https://github.com/real-Phraser/umimuko-music/releases)
[![macOS](https://img.shields.io/badge/macOS-Apple%20Silicon%20%7C%20Intel-3C1163?style=flat-square&logo=apple)](https://github.com/real-Phraser/umimuko-music/releases)
[![Linux](https://img.shields.io/badge/Linux-x86__64%20%7C%20aarch64-FCC624?style=flat-square&logo=linux&logoColor=white)](https://github.com/real-Phraser/umimuko-music/releases)
---------
[![CI](https://img.shields.io/github/actions/workflow/status/real-Phraser/umimuko-music/ci.yml?branch=rewrite/tauri-v2&label=CI&style=flat-square)](https://github.com/real-Phraser/umimuko-music/actions/workflows/ci.yml)
[![Tauri](https://img.shields.io/badge/Tauri-v2-24C8DB?style=flat-square&logo=tauri)](https://v2.tauri.app)
[![Rust](https://img.shields.io/badge/Rust-stable-000000?style=flat-square&logo=rust)](https://www.rust-lang.org)
[![React](https://img.shields.io/badge/React-19-61DAFB?style=flat-square&logo=react&logoColor=black)](https://react.dev)
[![License](https://img.shields.io/github/license/real-Phraser/umimuko-music?style=flat-square)](LICENSE)

</div>

---

## ✨ Features

- 🎵 **Pure-Rust Audio Engine**: Plays MP3, FLAC, AAC/M4A, ALAC, OGG Vorbis, WAV, and AIFF with gapless playback, configurable crossfade (Equal-Power & Linear), 10-band `f64` biquad equalizer, and pitch-preserving WSOLA playback speed (`0.5x–2.0x`)
- 📁 **Rich Library Management**: Organizes by Songs, Albums, Artists, Playlists, and Folders with SQLite WAL storage, duplicate detection, inline tag & cover art editing, and automatic `v0.26.1` data migration
- 🏠 **Home & Discovery**: Pinned albums/playlists, Continue Listening session resume, Recently played, and Recently added shelves
- 🎤 **Synced Lyrics**: Sidecar `.ttml` / `.lrc`, embedded tag lyrics, and optional Spicy Lyrics syllable-by-syllable karaoke view
- 🪟 **Floating Mini Player & System Integration**: Always-on-top mini player, system tray controls, macOS native menu bar, Windows SMTC, MPRIS2, and customizable global/in-app keybindings
- 🎨 **Adaptive & Fixed Themes**: 7 built-in Material 3 themes plus album-art-adaptive 36-bin HSV accent extraction
- 📋 **Virtualized Queue & Library**: Smooth 60fps scrolling for large libraries with drag-to-reorder and multi-select queue management

---

## 📸 Screenshots

<div align="center">

| Home | Now Playing |
|:---:|:---:|
| ![Home](docs/home-dark.png) | ![Now Playing](docs/now-playing.png) |

| Queue | Mini Player / Light Mode |
|:---:|:---:|
| ![Queue](docs/queue.png) | ![Mini Player](docs/mini-player.png) |

</div>

---

## 🛒 Download

Go to the **[Releases](https://github.com/real-Phraser/umimuko-music/releases)** page and download the self-contained installer for your operating system and architecture (no external media runtime required):
- **Windows** (`x64`, `ARM64`): `.msi` (`x64`) or `.exe` NSIS installer.
- **macOS** (Apple Silicon `arm64`, Intel `x64`): `.dmg` package.
- **Linux** (`x86_64`, `aarch64`): `.deb`, `.rpm`, or `.AppImage` (`x86_64`).

---

## 🛠️ Build from source

### Prerequisites
- **Node.js 22+** and **npm**
- **Rust stable** toolchain (`rustup`)
- **Linux only**: WebKitGTK 4.1, ALSA, DBus, and AppIndicator development libraries:
  ```bash
  sudo apt-get update && sudo apt-get install -y \
    libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev \
    libssl-dev libayatana-appindicator3-dev librsvg2-dev \
    libasound2-dev libdbus-1-dev patchelf
  ```

### Development & Production Build
```bash
# Install frontend dependencies
npm ci

# Launch desktop app in dev mode (Vite + Tauri v2)
npm run tauri dev

# Build native release installer for the current OS
npm run tauri build
```

### Verification & Tests
```bash
# Rust backend unit & integration tests
cargo test --manifest-path src-tauri/Cargo.toml

# Rust lints
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings

# Frontend typecheck, Vitest suite, and production bundle
npm run typecheck
npx vitest run
npm run build
```

---

## 🔧 Built with

- [Tauri v2](https://v2.tauri.app) + [Rust](https://www.rust-lang.org)
- [React 19](https://react.dev) + [TypeScript](https://www.typescriptlang.org) + [Zustand](https://zustand-demo.pmnd.rs) + [Tailwind CSS v4](https://tailwindcss.com)
- [Symphonia](https://github.com/pdeljanov/Symphonia) + [CPAL](https://github.com/RustAudio/cpal) + [Rubato](https://github.com/HEnquist/rubato) + [Biquad](https://github.com/kfricke/biquad-rs) + WSOLA time-stretching
- [Lofty](https://github.com/Serial-ATA/lofty-rs) for audio tag & cover art reading/writing
- [Rusqlite](https://github.com/rusqlite/rusqlite) (SQLite WAL) for local library persistence
- [Souvlaki](https://github.com/Sinono3/souvlaki) for native OS media controls (SMTC / MPRemoteCommandCenter / MPRIS2)

See [ARCHITECTURE.md](ARCHITECTURE.md) for a detailed technical overview.

---

## 📄 License

This project is licensed under the terms of the [LICENSE](LICENSE) file.

---

<div align="center">

Made by **[Phraser](https://github.com/real-Phraser)**

Special thanks to **[Genie](https://github.com/actually-genius)** & **[Ari](https://github.com/itsarian)**

[![Telegram](https://img.shields.io/badge/Telegram-@theCodePhraser-2CA5E0?style=flat-square&logo=telegram)](https://t.me/theCodePhraser)
[![GitHub](https://img.shields.io/badge/GitHub-real--Phraser-181717?style=flat-square&logo=github)](https://github.com/real-Phraser)

</div>
