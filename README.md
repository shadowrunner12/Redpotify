# Redpotify

A lightweight, fast Spotify-style desktop music client built with **Rust + Tauri v2 + Svelte 5** for Windows 11 (designed for low RAM usage on older laptops).

## Features (Phase 1 — Foundation)
- **Red, Black & White UI** inspired by Spotify, powered by Svelte 5 & Tailwind CSS.
- **Native Rust Backend** with SQLite (`rusqlite` bundled) for settings, track cache, manual source matches, and offline downloads schema.
- **Advanced Proxy Manager** built for restricted networks:
  - System Proxy (Windows)
  - Manual `HTTP`, `HTTPS`, or `SOCKS5` proxy
  - Split Proxy option (separate proxy for Spotify API vs. Audio Source)
  - Built-in live connection test
- **Low-Spec Mode** toggle (disables animations & reduces visual overhead for older laptops).
- **Automated GitHub Actions CI/CD**:
  - `ci.yml`: Runs `cargo fmt --check`, `cargo clippy`, `cargo test`, and frontend typecheck/build on every push & PR.
  - `release.yml`: Automatically builds Windows 11 installers (`.msi` & `.exe`) and publishes a GitHub Release on `v*` tags (e.g., `v0.1.0`).

## Local Development on Windows 11

### Prerequisites
1. [Rust](https://rustup.rs/) (stable toolchain)
2. [Node.js 20+](https://nodejs.org/)
3. Visual Studio Build Tools (Desktop development with C++) — WebView2 is pre-installed on Windows 11.

### Run in Development Mode
```bash
npm install
npm run tauri dev
```

### Run Backend Tests
```bash
cd src-tauri
cargo test
```

### Build Windows Installer
```bash
npm run tauri build
```

## Automatic GitHub Release
Push a version tag to trigger an automated Windows 11 release build:
```bash
git tag v0.1.0
git push origin v0.1.0
```
