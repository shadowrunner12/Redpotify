# Redpotify v1.0.0

A lightweight, fast, Spotify-style desktop music client built with **Rust + Tauri v2 + Svelte 5** for Windows 11, designed for low RAM usage on older laptops.

## Features
- **Red, Black & White UI** inspired by Spotify, with **Low-Spec Mode** for older laptops.
- **Spotify Free Account Sync**: In-app WebView login + `sp_dc` cookie authentication with RFC 6238 TOTP & updatable Pathfinder GraphQL config (Home Feed, Playlists, Liked Songs, Live Search, and real Like/Unlike sync).
- **Native Rust Audio Engine**: `rodio` + `symphonia` playback with real-time 3-band Equalizer, Seek, Queue, Fisher-Yates Shuffle, and Repeat modes.
- **Modular Audio Sources & Alternative Match**: Smart track matching via Piped / `yt-dlp` with 1-click manual source override saved permanently in SQLite.
- **Synced Lyrics**: Time-synced & plain lyrics from LRCLIB with click-to-seek and local SQLite caching.
- **Offline Downloads**: Download tracks to your Music folder and play directly from disk with zero internet or proxy traffic.
- **Proxy Manager for Restricted Networks**: System Proxy, Manual HTTP/HTTPS/SOCKS5, Split Proxy (Spotify vs. Audio), and live connection tester.
- **Windows 11 Integration**: System Tray with minimize-to-tray background playback, hardware media keys (SMTC), right-click context menu, LRU cache limit enforcement, and keyboard shortcuts (`Space`, `Alt+←/→`, `L`, `Q`, `/`).

## Building a Windows 11 Release Installer on GitHub
1. Open the **Actions** tab in GitHub.
2. Select **Release Windows 11 Installer** and click **Run workflow**.
3. Download the `.exe` or `.msi` installer from the **Releases** page once complete.
