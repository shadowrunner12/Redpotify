<div align="center">

<img src="static/logo.svg" width="96" alt="Redpotify logo" />

# Redpotify (ردپاتیفای)

**A lightweight, fast, Spotify-style desktop music client**

Built with Rust • Tauri v2 • Svelte 5 — made for Windows 11 and low-RAM older laptops

[![Tauri](https://img.shields.io/badge/Tauri-v2-FFC131?logo=tauri&logoColor=white)](#)
[![Rust](https://img.shields.io/badge/Rust-2021-E50914?logo=rust&logoColor=white)](#)
[![Svelte](https://img.shields.io/badge/Svelte-5-FF3E00?logo=svelte&logoColor=white)](#)
[![Platform](https://img.shields.io/badge/Windows-11-0078D4?logo=windows11&logoColor=white)](#)
[![Release](https://img.shields.io/github/v/release/shadowrunner12/Redpotify?color=E50914)](https://github.com/shadowrunner12/Redpotify/releases)

[🇮🇷 فارسی](README.md) &nbsp;|&nbsp; 🇬🇧 English

</div>

---

## 📸 Screenshots

<div align="center">
<img src="docs/screenshots/home.jpg" width="95%" alt="Home" />
<br/><br/>
<img src="docs/screenshots/lyrics.jpg" width="47%" alt="Lyrics & Equalizer" />
<img src="docs/screenshots/settings.jpg" width="47%" alt="Settings & Proxy" />

<sub>Home • Synced lyrics & equalizer • Settings & proxy manager</sub>
</div>

> The images above are design mockups and may differ slightly from the exact current UI.

## ✨ Features

| | |
|---|---|
| 🎨 **Red, Black & White UI** | Spotify-inspired, with a **Low-Spec Mode** for older laptops and low RAM usage |
| 🔄 **Spotify Free Account Sync** | In-app WebView login or `sp_dc` cookie with RFC 6238 TOTP and an updatable Pathfinder GraphQL config; Home Feed, Playlists, Liked Songs, live Search, real Like/Unlike sync |
| 🔊 **Native Rust Audio Engine** | `rodio` + `symphonia` playback, real-time 3-band Equalizer, Seek, Queue, Fisher-Yates Shuffle, Repeat modes |
| 🎯 **Modular Audio Sources** | Smart track matching via Piped / `yt-dlp`, 1-click manual source override saved permanently in SQLite |
| 🎤 **Synced Lyrics** | Time-synced & plain lyrics from LRCLIB, click-to-seek, local SQLite cache |
| ⬇️ **Offline Downloads** | Save to your Music folder and play from disk with zero internet or proxy traffic |
| 🌐 **Proxy Manager** | System Proxy, Manual HTTP/HTTPS/SOCKS5, Split Proxy (Spotify vs. Audio), live connection tester |
| 🪟 **Windows 11 Integration** | System Tray with background playback, hardware media keys (SMTC), context menu, LRU cache limit, shortcuts: `Space`, `Alt+←/→`, `L`, `Q`, `/` |

## 🛠️ Tech Stack

**Backend:** Rust • Tauri v2 • Tokio • Reqwest (rustls, SOCKS) • Rusqlite • Rodio / Symphonia
**Frontend:** Svelte 5 • TypeScript • Vite • Tailwind CSS • Lucide

## 🚀 Build & Run

**Requirements:** Node.js, Rust (stable) and the [Tauri v2 prerequisites](https://v2.tauri.app/start/prerequisites/)

```bash
npm install
npm run tauri dev      # development
npm run tauri build    # build installer
```

### 📦 Building a Windows 11 installer on GitHub

1. Open the **Actions** tab in GitHub.
2. Select **Release Windows 11 Installer** and click **Run workflow**.
3. Download the `.exe` or `.msi` from the **Releases** page once complete.

## ⚖️ Legal Note

This is an independent project, not affiliated with or endorsed by Spotify. Users are responsible for complying with applicable laws and services' terms.

<div align="center">

⭐ If you like this project, give it a star!

</div>
