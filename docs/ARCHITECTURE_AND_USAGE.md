# MangaX Desktop — Architecture & Usage

## Project Layout

```text
├── src/                        # React + TypeScript frontend
│   ├── components/             # UI modals, library cards, reader, monitoring, diagnostics
│   ├── services/api.ts         # Typed Tauri invoke() IPC client, mangax:// URLs, native dialogs & opener
│   ├── types.ts                # Shared frontend domain types
│   └── App.tsx
├── src-tauri/                  # Native Rust backend & Tauri 2 shell
│   ├── capabilities/           # Least-privilege Tauri 2 permissions (default.json)
│   ├── icons/                  # Cross-platform desktop & tray icons
│   ├── migrations/             # Ordered SQLite migrations (001–006)
│   ├── src/
│   │   ├── commands/           # All Tauri #[tauri::command] IPC handlers
│   │   ├── database/           # rusqlite connection, WAL, migrations, legacy data preservation
│   │   ├── models/             # Serde IPC & domain structs
│   │   ├── services/
│   │   │   ├── cover_storage.rs # Lanczos3 600×800 WebP local cover caching & confinement
│   │   │   ├── monitoring.rs    # Background Tokio release monitor + OS notifications
│   │   │   ├── safe_http.rs     # Host/IP validation, redirect re-checking, response size caps
│   │   │   ├── security.rs      # Ad/tracker domain blocklist and telemetry
│   │   │   └── sources/         # Explicit Rust SourceRegistry & reviewed adapters
│   │   ├── utils/              # URL normalization & FNV-1a chapter hashing
│   │   ├── lib.rs              # Tauri builder, mangax:// custom protocol, system tray
│   │   └── main.rs
│   ├── Cargo.toml
│   └── tauri.conf.json
└── tests/fixtures/             # HTML fixtures used by Rust unit tests
```

## Data Storage & Legacy Preservation

- By default, MangaX stores `manga_x.sqlite` and `covers/` in the operating system's standard application data directory resolved via `app.path().app_data_dir()` (overrideable with `MANGAX_DATA_DIR`).
- On first startup, if the app data directory does not yet have a database and a legacy `./data/manga_x.sqlite` (and optional `./data/covers/`) exists, MangaX copies them into the desktop app data directory without modifying or deleting the original files.

## Security Model

- **No local HTTP server**: All API calls use Tauri IPC (`invoke()`) and images stream through the `mangax://` custom protocol.
- **Least-privilege capabilities**: `src-tauri/capabilities/default.json` grants only window management, native notifications, single-file open dialog, and external HTTP/HTTPS opener.
- **Outbound request safety**: Every remote fetch validates scheme, rejects embedded credentials, resolves DNS and blocks private/loopback/link-local IP addresses, re-validates every redirect hop, enforces timeouts, and caps response sizes.
- **Path confinement**: Local cover filenames must match `^[a-z0-9][a-z0-9_-]*\.webp$` and are confined strictly to the app's `covers/` directory.
