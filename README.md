<p align="center">
  <img src="assets/aetherplay-mark.svg" alt="AetherPlay Logo" width="84" />
</p>

<h1 align="center">AetherPlay</h1>

<p align="center">
  <strong>A native, GPU-accelerated YouTube Music &amp; synced-lyrics desktop player built in Rust.</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/rust-2021-orange.svg" alt="Rust 2021" />
  <img src="https://img.shields.io/badge/UI-iced%200.14%20(wgpu)-blue.svg" alt="iced 0.14" />
  <img src="https://img.shields.io/badge/audio-libmpv-purple.svg" alt="libmpv" />
  <img src="https://img.shields.io/badge/license-GPL--3.0--or--later-green.svg" alt="GPL-3.0-or-later" />
</p>

---

## Overview

**AetherPlay** is a lightweight, frameless Linux desktop music player powered by **iced (`wgpu` / Vulkan)** and **`libmpv`**. It integrates directly with YouTube Music for streaming, library management, and watch-history telemetry, while delivering fluid, word-level synced lyrics with ambient GPU shaders.

---

## Key Features

- **YouTube Music Integration**
  - Browse Home shelves, search tracks/albums/artists/playlists, and manage your library (likes, playlists, local playlists, and queue).
  - **Google OAuth 2.0** support (1-click browser PKCE login & Device Flow) with local credential storage (`~/.config/aetherplay/`).
  - **History & Recap Sync** — reports playback and watch-time telemetry back to YouTube Music.
  - **Spotify Import** — import playlists via Spotify URL or PKCE auth with automatic YouTube Music track matching.
  - **SponsorBlock** integration for skipping non-music segments.

- **Apple Music–Style Synced Lyrics**
  - Multi-provider fetching (**LyricsPlus**, **LRCLIB**, **YouTube Music**) with duration-aware matching.
  - Supports plain, line-synced (LRC/ELRC), and word-level (TTML/XML) lyrics with monotonic PLL clock & per-track sync offset controls.
  - **Automatic Audio-to-Lyrics Alignment** — out-of-process `faster-whisper` word-level consensus and YTM-reference alignment.
  - **Romanization** — built-in Japanese (`kakasi`) and Chinese (`pinyin`) romanization.
  - **Silky GPU Rendering** — custom WGSL ambient mesh background shader (`ambient_mesh.wgsl`) and subpixel Gaussian-glow glyph sprites.

- **Lean Native Audio & Desktop Integration**
  - **libmpv FFI Engine** with local audio caching and optional `yt-dlp` fallback.
  - **MPRIS2 (`mpris-server`)** D-Bus integration for system media keys, lock screen, and desktop widgets.
  - **Lean Memory Footprint** — tuned `jemalloc`/`glibc` arena settings (`mallopt` + `malloc_trim`) and single-backend hardware Vulkan ICD selection.

---

## Workspace Architecture

AetherPlay is structured as a modular 5-crate Rust workspace:

| Crate | Responsibility |
| :--- | :--- |
| [`aether-core`](crates/aether-core) | Configuration, SQLite database (`rusqlite`), auth/OAuth token store, domain models, and artwork color palette extraction |
| [`aether-ytm`](crates/aether-ytm) | YouTube Music client, Google OAuth 2.0, browse/search/library/history APIs, stream resolution, SponsorBlock, and Spotify import |
| [`aether-audio`](crates/aether-audio) | `libmpv` FFI playback engine, audio stream caching, and playback state management |
| [`aether-lyrics`](crates/aether-lyrics) | Lyrics providers, LRC/TTML/XML parsers, Japanese/Chinese romanization, PLL sync, and `faster-whisper` word alignment |
| [`aether-desktop`](crates/aether-desktop) | `iced` 0.14 (`wgpu`) GUI, WGSL ambient mesh shader, synced-lyrics widget, thumbnail cache, and MPRIS2 service |

---

## Prerequisites

### System Dependencies (Linux)
- **Rust toolchain** (stable, edition 2021)
- **`libmpv`** (`libmpv.so.2` / `mpv` development headers)
- **Vulkan ICD** (Intel, AMD, or NVIDIA) or Wayland/X11 compositor
- **SQLite3** & **OpenSSL / pkg-config**

### Optional Runtime Tools
- **`yt-dlp`** — fallback stream resolver
- **`python3` + `faster-whisper`** — out-of-process word-level lyrics alignment

---

## Build & Install

```bash
# 1. Clone the repository
git clone https://github.com/Rasyid2567/AetherPlay.git
cd AetherPlay

# 2. Build the release binary (LTO + stripped)
cargo build --release -p aether-desktop

# 3. Install binary, icon, and desktop entry for the current user
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/scalable/apps
install -m 755 target/release/aether-desktop ~/.local/bin/aetherplay
install -m 644 assets/aetherplay.svg ~/.local/share/icons/hicolor/scalable/apps/aetherplay.svg

cat <<EOF > ~/.local/share/applications/aetherplay.desktop
[Desktop Entry]
Version=1.0
Type=Application
Name=AetherPlay
Comment=YouTube Music & Synced Lyrics Player
Exec=$HOME/.local/bin/aetherplay
Icon=aetherplay
Terminal=false
Categories=AudioVideo;Audio;Music;Player;
Keywords=music;youtube;lyrics;player;aether;
StartupWMClass=aether-desktop
EOF

update-desktop-database ~/.local/share/applications 2>/dev/null || true
```

Run from your application launcher (**AetherPlay**) or terminal:

```bash
aetherplay
```

---

## License

Licensed under the **GNU General Public License v3.0 or later** (`GPL-3.0-or-later`).
