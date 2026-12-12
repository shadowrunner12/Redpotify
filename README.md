# Redpotify

A lightweight, fast Spotify-style desktop music client built with **Rust + Tauri v2 + Svelte 5** for Windows 11.

## Phase 2 Highlights
- **Spotube-style Spotify Login**: In-app Spotify WebView login window + direct `sp_dc` cookie login with RFC 6238 TOTP Web Player token exchange.
- **Updatable Endpoint Config**: TOTP parameters and Pathfinder GraphQL hashes can be updated in Settings without rebuilding the app.
- **Live Spotify Sync**: Home Feed (Pathfinder GraphQL + Web API fallback), Playlists, Liked Songs, Live Search, and real Like/Unlike sync back to your Spotify account.
- **Proxy-Aware Networking**: System Proxy, Manual HTTP/HTTPS/SOCKS5, Split Proxy, and live connection test.
- **Red, Black & White Theme + Low-Spec Mode** optimized for older Windows 11 laptops.
