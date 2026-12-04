# MangaX — Mobile Architecture & Build Guide (Android & iOS)

MangaX runs as a single unified **Tauri 2 + Rust + React + TypeScript + SQLite** codebase supporting **Desktop (Windows, macOS, Linux)** and **Mobile (Android & iOS)** without requiring a separate backend or Node.js server at runtime.

---

## 1. Unified Mobile + Desktop Architecture

### Shared Core (Rust + SQLite)
- **Database**: Embedded SQLite via `rusqlite` stored inside the OS app data directory (`app_handle.path().app_data_dir()`), preserving the exact same schema, migrations, and chapter deduplication across desktop and mobile.
- **Scraping & Adapters**: All source adapters (`MangaDex`, `Asura Scans`, `Demonic Scans`, `Arena Scan`, `Sample`) and the background update monitor run natively inside the Rust library (`src-tauri/src/lib.rs` with `#[cfg_attr(mobile, tauri::mobile_entry_point)]`).
- **Platform Gating**:
  - System tray icon and desktop menu (`tray-icon`) are conditionally compiled only for desktop targets via `[target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies]` in `src-tauri/Cargo.toml` and `#[cfg(desktop)]` in `src-tauri/src/lib.rs`.
  - Tauri capabilities are split into `capabilities/default.json` (shared core/event permissions), `capabilities/desktop.json` (window management, opener, desktop dialog), and `capabilities/mobile.json` (Android/iOS safe permissions).

### Mobile-Specific Storage, Networking & Media
- **Custom Image Protocol (`mangax://`)**:
  - Desktop macOS/Linux/iOS resolve proxied images via `mangax://localhost/proxy?...` and covers via `mangax://localhost/covers/...`.
  - **Android & Windows WebView** resolve custom protocols via `http://mangax.localhost/...`. `src/services/api.ts` detects the runtime platform automatically so cover art and reader pages load reliably on Android WebView.
- **Bounded Disk Page Cache (`src-tauri/src/services/page_cache.rs`)**:
  - Proxied reader pages are cached to disk under `<app_cache_dir>/reader_pages` with a bounded **120 MB LRU eviction budget** to reduce mobile cellular usage and make re-opening chapters instant.
  - Users can inspect cache usage and clear the cache anytime from **Diagnóstico -> Cache Local de Páginas do Reader**.
- **Mobile Gallery Cover Picker**:
  - Android photo pickers return `content://` URIs that cannot be opened via `std::fs::read`. On mobile viewports/devices, picking a custom cover uses a native file input (`<input type="file" accept="image/*">`) and sends the image bytes to the `import_local_cover_bytes` Rust command, which decodes, resizes, and saves a crisp local PNG/JPEG cover.

### Mobile UX, Navigation & Touch Reader
- **Thumb-Zone Navigation**: On viewports `< md`, the desktop top navigation tabs are replaced by a fixed 4-tab bottom navigation bar (`Biblioteca`, `Monitor`, `Fontes`, `Diagnóstico`) with `env(safe-area-inset-bottom)` padding and `>= 44px` touch targets.
- **Bottom Sheets & Safe Areas**: Modals (`MangaDetailModal`, `AddMangaModal`, `NotificationsDrawer`, `ShortcutsModal`, and Reader Settings) adapt into full-width bottom sheets on mobile with drag handles, safe-area insets (`viewport-fit=cover`), iOS-safe input typography (`>= 16px` on mobile to avoid unwanted Safari/WebView auto-zoom), and zero horizontal overflow.
- **Android Hardware / Gesture Back Support**: `useBackNavigation` (`src/hooks/usePlatform.ts`) integrates with browser history (`popstate`) so the Android back gesture/button cleanly closes overlays in priority order: **Reader -> Manga Detail -> Add Manga -> Notifications -> Shortcuts -> Sub-tabs -> Library**.
- **Battery-Friendly Lifecycle**: Notification and monitoring polling automatically pauses while the app is backgrounded (`document.hidden`) and refreshes cleanly when returning to the foreground (`useAppResume`).
- **Touch-Optimized Reader (`src/components/Reader.tsx`)**:
  - **Tap center**: Toggle top/bottom HUD overlays.
  - **Tap left / right edges** (paged modes): Navigate previous/next page.
  - **Horizontal swipe** (paged modes, at 1x zoom): Next/previous page.
  - **Pinch-to-zoom** (`1x–3x` in paged modes; `1x–2.5x` width scaling in Webtoon mode while preserving zero-gap vertical continuity).
  - **Double-tap**: Quick toggle between `1x` and `2x` zoom.
  - **Drag / pan**: Move around zoomed pages smoothly.
  - **Reader Settings Bottom Sheet**: Access all reading modes (`Single`, `Double`, `Book`, `Webtoon`), themes (`Natural`, `Noturno`, `Sépia`), fit modes (`Largura`, `Altura`, `Original`), and Scroll Snap with one hand.
- **Library Long-Press Quick Actions**: Long-pressing a manga card on touch devices opens a quick action sheet (`Continuar/Começar Leitura`, `Detalhes e Capítulos`, `Verificar Novos Capítulos`).

---

## 2. Prerequisites

Install the shared toolchain first:
- **Node.js 20+** and **npm**
- **Rust (`rustup` + `cargo`)**
- Install JS dependencies:
  ```bash
  npm install
  ```
- Regenerate app icons anytime from `src-tauri/icons/icon.png`:
  ```bash
  npm run tauri:icons
  ```

---

## 3. Building & Running on Android

### Prerequisites
1. Install **Android Studio** with:
   - Android SDK Platform (API 24+ minimum; API 34/35 recommended)
   - Android SDK Platform-Tools (`adb`)
   - Android NDK (Side by Side)
   - Java JDK 17 (bundled with Android Studio)
2. Export environment variables in your shell profile (`~/.bashrc`, `~/.zshrc`, or Windows Environment Variables):
   ```bash
   export JAVA_HOME="/path/to/Android Studio/jbr"
   export ANDROID_HOME="$HOME/Android/Sdk"
   export NDK_HOME="$ANDROID_HOME/ndk/<installed-ndk-version>"
   export PATH="$PATH:$ANDROID_HOME/platform-tools"
   ```
3. Add Rust Android targets:
   ```bash
   rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android
   ```

### Initialize, Develop & Build
1. **Generate the Android Gradle project** (first time only):
   ```bash
   npm run tauri:android:init
   ```
2. **Run on an Android emulator or USB-connected device** (with USB Debugging enabled):
   ```bash
   npm run tauri:android:dev
   ```
   *(Vite automatically binds to `TAURI_DEV_HOST` when Tauri serves over local Wi-Fi/emulator networking.)*
3. **Build signed production APK & Google Play AAB**:
   Configure release signing credentials first (via environment variables `ANDROID_KEYSTORE_PATH`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD` or an untracked `src-tauri/gen/android/keystore.properties` file—see `README.md` for full setup and `keytool` commands), then run:
   ```bash
   # Automatically configures Gradle release signing and builds signed APK + Play Store AAB
   npm run tauri:android:build

   # Or build signed APK only for sideloading / ADB
   npm run tauri:android:build:apk

   # Or build signed AAB only for Google Play Store
   npm run tauri:android:build:aab

   # Verify signature with apksigner
   npm run tauri:android:verify
   ```
   Output artifacts are placed under:
   - `src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk`
   - `src-tauri/gen/android/app/build/outputs/bundle/universalRelease/app-universal-release.aab`

### Signing Configuration
`npm run tauri:android:signing` (also run automatically by `tauri:android:init` and `tauri:android:build*`) patches `src-tauri/gen/android/app/build.gradle.kts` to read credentials from environment variables first and fall back to an untracked `src-tauri/gen/android/keystore.properties` file (see `src-tauri/keystore.properties.example`):
```properties
storeFile=/absolute/path/to/mangax-release.jks
storePassword=<keystore-password>
keyAlias=mangax-release
keyPassword=<key-password>
```
Debug builds (`npm run tauri:android:dev`) keep using the standard Android debug keystore. Release tasks fail fast if signing credentials are missing so Gradle never silently produces an unsigned APK.

---

## 4. Building & Running on iOS (macOS Required)

### Prerequisites
1. A Mac running **Xcode 15+** with the iOS SDK installed (`xcode-select --install`).
2. **CocoaPods** (`brew install cocoapods`).
3. Add Rust iOS targets:
   ```bash
   rustup target add aarch64-apple-ios x86_64-apple-ios aarch64-apple-ios-sim
   ```
4. Set your Apple Developer Team ID in `src-tauri/tauri.conf.json` under `bundle.iOS.developmentTeam` (or export `APPLE_DEVELOPMENT_TEAM`).

### Initialize, Develop & Build
1. **Generate the Xcode project** (first time only):
   ```bash
   npm run tauri:ios:init
   ```
2. **Run on the iOS Simulator or connected iPhone**:
   ```bash
   npm run tauri:ios:dev
   ```
   *(Pass `--open` to launch Xcode directly: `npx tauri ios dev --open`.)*
3. **Build signed IPA for TestFlight / App Store**:
   ```bash
   npm run tauri:ios:build
   ```
   Output artifacts are placed under `src-tauri/gen/apple/build/arm64/`.

---

## 5. Desktop Build (Preserved)

All existing desktop workflows remain unchanged:
```bash
npm run tauri:dev
npm run tauri:build
```
