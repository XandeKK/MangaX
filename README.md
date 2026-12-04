# MangaX Desktop — Tauri 2 + Rust + React

Native desktop manga, manhwa, manhua, and webtoon library manager, release monitor, and integrated ad-protected reader powered by **Tauri 2**, **Rust**, **SQLite (`rusqlite`)**, and **React + TypeScript**.

## Architecture

- **Desktop Shell & Backend (`src-tauri/`)**:
  - Pure Rust backend via Tauri 2 IPC commands (`invoke()`) — no Node.js or Express runtime required.
  - Native SQLite database (`rusqlite` with bundled SQLite, WAL mode, foreign keys, and versioned SQL migrations in `src-tauri/migrations/`).
  - Automatic migration of existing legacy `./data/manga_x.sqlite` and `./data/covers/` into the OS application data directory on first launch without deleting or overwriting user data.
  - Custom asynchronous URI protocol (`mangax://`) serving locally cached 600×800 WebP covers (`/covers/{file}`) and ad-protected remote reader images (`/proxy?url=...`).
  - Background Tokio release monitoring service with configurable interval, concurrency, real-time WebView events, native OS notifications, and system tray integration.
- **Frontend (`src/`)**:
  - React 19 + TypeScript + Tailwind CSS v4.
  - Communicates exclusively with Rust via `@tauri-apps/api/core`, `@tauri-apps/api/event`, `@tauri-apps/api/window`, `@tauri-apps/plugin-dialog`, and `@tauri-apps/plugin-opener`.
- **Reviewed Rust Source Adapters (`src-tauri/src/services/sources/`)**:
  - `SampleMangaSource` (`frank.local`)
  - `MangaDexSource` (`mangadex.org` + official API search)
  - `DemonicScansSource` (`demonicscans.org`)
  - `AsuraScansSource` (`asurascans.com`)
  - `ArenaScansSource` (`arenascan.com`)

## Prerequisites

- **Node.js** 20+
- **Rust** 1.77+ (`rustup`)
- Platform build dependencies required by [Tauri 2](https://v2.tauri.app/start/prerequisites/) (WebView2 on Windows, Xcode Command Line Tools on macOS, WebKitGTK 4.1 + GTK 3 + libayatana-appindicator3 on Linux).

## Development

```bash
npm install
npm run tauri dev
```

## Testing & Verification

```bash
# Run Rust unit, database migration, security, cover storage, and source adapter fixture tests
npm test

# Type-check frontend TypeScript
npm run lint

# Build frontend bundle
npm run build
```

## Production Build

```bash
npm run tauri build
```

Platform installers and standalone bundles are written to `src-tauri/target/release/bundle/`.

## Documentation

- [Architecture & Usage](docs/ARCHITECTURE_AND_USAGE.md)
- [Rust Source Adapter Development](docs/ADAPTER_DEVELOPMENT.md)
