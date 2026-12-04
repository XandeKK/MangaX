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

### Desktop

```bash
npm run tauri build
```

Platform installers and standalone bundles are written to `src-tauri/target/release/bundle/`.

### Android Release Signing & Distribution (APK + Google Play AAB)

Android requires all release APKs and Google Play App Bundles (`.aab`) to be cryptographically signed (unsigned APKs fail installation with `INSTALL_PARSE_FAILED_NO_CERTIFICATES`). Debug builds (`npm run tauri:android:dev`) continue using Android's standard debug keystore automatically.

#### 1. Generate a Release Keystore

Create a dedicated PKCS12/JKS keystore **outside** this repository (for example, in `~/.android-keys/`):

```bash
mkdir -p ~/.android-keys
chmod 700 ~/.android-keys

keytool -genkeypair -v \
  -storetype PKCS12 \
  -keystore ~/.android-keys/mangax-release.jks \
  -alias mangax-release \
  -keyalg RSA \
  -keysize 4096 \
  -validity 10000

chmod 600 ~/.android-keys/mangax-release.jks
```

#### 2. Protect Your Keystore & Credentials

- **Never** commit `.jks`, `.keystore`, `.p12`, `.pk8`, or `keystore.properties` to Git (all are blocked in `.gitignore`).
- **Back up** `mangax-release.jks`, its alias, and its passwords in an encrypted password manager / offline vault. Losing the upload/release key prevents publishing updates for `com.mangax.desktop` to existing users.
- In CI/CD pipelines, store the base64-encoded keystore and passwords as encrypted repository secrets and decode the file into a temporary directory during the release job.

#### 3. Configure Signing Credentials

Choose **either** environment variables (recommended for shells and CI/CD) **or** a local untracked `keystore.properties` file. Environment variables take precedence when both are present.

**Option A — Environment Variables (Recommended):**

```bash
export ANDROID_KEYSTORE_PATH="$HOME/.android-keys/mangax-release.jks"
export ANDROID_KEYSTORE_PASSWORD="your-keystore-password"
export ANDROID_KEY_ALIAS="mangax-release"
export ANDROID_KEY_PASSWORD="your-key-password"
```

**Option B — Local `keystore.properties` File:**

Copy `src-tauri/keystore.properties.example` to `src-tauri/gen/android/keystore.properties` and fill in your local values:

```properties
storeFile=/absolute/path/to/mangax-release.jks
storePassword=your-keystore-password
keyAlias=mangax-release
keyPassword=your-key-password
```

#### 4. Apply Gradle Signing & Build Signed APK / AAB

If you have not initialized the Android Gradle project yet, run:

```bash
npm run tauri:android:init
```

If `src-tauri/gen/android/` already exists, apply (or update) the Gradle signing configuration automatically and build:

```bash
# Build signed release APK + signed Google Play AAB (recommended)
npm run tauri:android:build

# Or build signed release APK only (sideloading / ADB / GitHub releases)
npm run tauri:android:build:apk

# Or build signed release AAB only (required for Google Play Store distribution)
npm run tauri:android:build:aab
```

> Both release APKs and Google Play AABs share the same `release` Gradle `signingConfig` (with APK Signature Schemes v1, v2, and v3 enabled). If credentials are missing or the keystore path is invalid, Gradle fails fast with a descriptive error instead of producing an unsigned APK.

Signed artifacts are written to:
- **Universal Release APK**: `src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk`
- **Google Play Release AAB**: `src-tauri/gen/android/app/build/outputs/bundle/universalRelease/app-universal-release.aab`

#### 5. Verify Signature (`apksigner`) & Install via ADB

Verify the generated APK signature and certificate chain using Android SDK's `apksigner`:

```bash
npm run tauri:android:verify
```

Or run `apksigner` directly:

```bash
"$ANDROID_HOME/build-tools/$(ls -1 "$ANDROID_HOME/build-tools" | sort -V | tail -n1)/apksigner" \
  verify --verbose --print-certs \
  src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk
```

Install the verified release APK onto a USB-connected Android device:

```bash
adb install -r src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk
# Or verify + install in one command:
node scripts/verify-android-apk.mjs --install
```

## Documentation

- [Architecture & Usage](docs/ARCHITECTURE_AND_USAGE.md)
- [Mobile Architecture & Build Guide (Android & iOS)](docs/MOBILE_BUILD_AND_ARCHITECTURE.md)
- [Rust Source Adapter Development](docs/ADAPTER_DEVELOPMENT.md)

