<div align="center">
  <img src="crates/lier-sync-gui/assets/logo_128.png" width="96" height="96" alt="LierSync Logo" />
  <h1>⚡🔄 LierSync v1.5 — Fast P2P File & Clipboard Sync</h1>
  <p><strong>Native cross-platform Desktop (Windows / Linux), CLI, and Android utility for fast file transfers, one-time & background folder synchronization (Local / P2P / FTP / USB MTP), and shared clipboard powered by Rust</strong></p>

  <p>
    <a href="README.md"><img src="https://img.shields.io/badge/Язык-Русский-8B0000?style=flat-square" alt="Русский" /></a>
    <a href="README_EN.md"><img src="https://img.shields.io/badge/Language-English-39C5BB?style=flat-square" alt="English" /></a>
    <a href="https://github.com/LaRCorp/LierSync/releases"><img src="https://img.shields.io/badge/release-v1.5-39C5BB?style=flat-square" alt="Release v1.5" /></a>
    <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20Android-8B0000?style=flat-square" alt="Windows | Linux | Android" />
    <img src="https://img.shields.io/badge/Rust-2024%20%7C%20iced%200.14%20%7C%20Jetpack%20Compose-39C5BB?style=flat-square" alt="Rust + iced + Jetpack Compose" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPLv3-10b981?style=flat-square" alt="GPLv3 License" /></a>
  </p>
</div>

**LierSync** is a lightweight native peer-to-peer utility for instant file transfers, incremental folder synchronization, and shared clipboard between **PC and Android** — with zero cloud accounts and no WebView overhead.

Its shared P2P core is written in **Rust** (`tokio`), the desktop GUI runs on **iced** (GPU-accelerated + system tray), and the Android client is built with **Kotlin + Jetpack Compose** over a native JNI bridge (`libliersync_android.so`). Received files are saved directly into your Downloads directory (`Downloads\LierSync` on PC, `Download/LierSync` on Android).

---

## What's New in v1.5

- 🔀 **Multi-Channel Quick Send (Desktop & Android):** in addition to P2P peers and manual `IP:port`, **Quick Send** now supports **Bluetooth (RFCOMM SPP)**, **FTP** (send & pull to Downloads), **USB Phone (MTP)** (on Desktop), and **Local Folder / USB drive / network share**.
- 🔄 **Multi-Channel Auto Sync (Shared Folders — Desktop & Android):** background and manual shared folder sync now supports discovered P2P peer picking, **Local Folder** (including Android SAF), **FTP**, and **USB Phone (MTP)** (on Desktop) instead of raw `IP:port` only.
- 🗂️ **Old/Extra Files Policy:** clear choice for one-way sync targets — **Keep old files**, **Move to archive** (`.liersync-archive/`), or **Delete extra files**.
- 🛡️ **Incoming & Outgoing Transfer Consent:** interactive approval modal for incoming **P2P & Bluetooth** transfers (`Always ask` / `Auto for trusted` / `Auto-accept all`) with **Accept / Accept all / Reject / Reject all**, plus optional outgoing confirmation before sending.

## What's New in v1.4

- 📂 **One-Time Folder Sync (Desktop & Android):** dedicated **Folder Sync** tab (`Ctrl+2` on PC, **One-Time** tab on Android) for on-demand dual-pane comparison and batch syncing without a background daemon — featuring **Two-Way** and **Mirror (L→R / R→L)** presets, optional **SHA-256** hashing, conflict resolution modal (`.sync-conflict`), and explicit confirmation before file deletions.
- 📱🔌 **Sync PC ↔ Phone Over Any Connection + Built-In FTP Server:**
  - **Local Folder** — compare and mirror two local directories or removable drives.
  - **Remote Peer (P2P)** — encrypted `ChaCha20-Poly1305` folder sync with any LierSync device.
  - **FTP Client & Built-In FTP Server** — async FTP client (`EPSV`/`PASV`, `MLSD`/`LIST`, `MDTM`/`MFMT`, `REST`, `STOR`/`RETR`/`DELE`/`RNTO`) plus a **built-in FTP server** on Desktop, Android, and CLI (`ftp-serve`) for effortless Wi-Fi hotspot or USB tethering sync.
  - **USB Phone (MTP / WPD)** — native Windows Portable Devices (`IPortableDeviceManager`/`IPortableDevice`) COM integration for direct USB-cable sync.
- 🎛️ **Smart Filters, Category Checkboxes & Batch Selection:**
  - Combinable filters by status/direction (`Actionable`, `→ Push`, `← Pull`, `Newer Left/Right`, `Moved`, `Conflicts`, `Deletes`, `Skipped`), subfolder, and file extension, plus multi-word smart search with exclusions (`flac !live`).
  - **Group toggle checkboxes**, **master filtered checkbox**, and per-row checkboxes that remember prior actions (disable an entire group or filtered subset with one click while keeping other filters active).
  - Range selection via **`Shift + Click`**, batch action bar (`→ Right`, `← Left`, `=> Move`, `!= Both`, `× Skip`, `Del L/R`, `↺ Preset`), and windowed 250-row rendering on Desktop for smooth handling of 4,000+ track libraries.
- 🔎 **Moved/Legacy Track Matching & Anti-Echo Safety:** detects renamed or moved files across subfolders by size + SHA-256 (`MoveRight` / `RNTO`), preserves source `mtime` across all transports (`std::fs::File::set_modified`, P2P `file_mtime`, FTP `MFMT`/`MDTM`, Android SAF metadata cache), stages writes via `.liersync_part`, and suppresses self-writes with `SyncEchoGuard` so synced files never overwrite originals or re-trigger reverse sync loops.
- ⏯️ **Pause, Byte-Range Resume & Two-Way Live Feedback:** **Pause / Resume / Cancel** controls and live telemetry (`items`, `bytes`, `speed/s`) on PC and Android, live receiver-side activity banners (P2P + FTP server), partial `.liersync_part` resume (`REST` / `resume_offset`), 45s auto-wait on Wi-Fi drops, and `.liersync-resume.json` session checkpoints for one-click continuation without rescanning.
- ⚡ **Resource-Driven Speedups & Single-Instance Desktop Lock:** cached `(size, mtime) -> sha256` scan/Merkle indexes (`.liersync-scan-cache.json`, `.liersync-merkle-cache.json`), multi-core parallel hashing (`2..=6` threads), parallel Android SAF mirroring, `TCP_NODELAY` + 512 KiB socket tuning, 256 KiB stream buffers, 8-chunk Merkle pipelining, and 2–4 concurrent transfer workers; Desktop enforces single-instance launch (`SingleInstanceGuard`).
- 💻 **CLI `folder-compare`, `folder-sync`, `ftp-serve`, `mtp-devices`:** supports local paths, `ftp://[user[:pass]@]host[:port]/path`, and `mtp://<index_or_id>/path`.

## What's New in v1.3

- ⚡ **Reactive Iced 0.14 UI:** zero-polling `Subscription::run_with` streams for core, UI, and tray events, modular GUI structure (`theme.rs`, `system.rs`, `views/*`), **Dark / Light / System** theme switcher, and collapsible log drawer.
- 🎯 **Drag & Drop Overlay, Toasts & Shortcuts:** live drop-zone highlight on file hover, auto-dismissing in-app toasts, OS notifications for background receives, and keyboard shortcuts (`Ctrl+1..7`, `Ctrl+V`, `Ctrl+Enter`, `Esc`).
- ⏯️ **Transfer Control & Telemetry:** per-file and overall progress bars, live speed & ETA, **Pause / Resume / Cancel** buttons, optional **incoming file approval** modal, transfer history search/filter, and one-click retry.
- 🧩 **`.liersyncignore`, Conflict Policy & Clipboard Preview:** gitignore-style exclusions in Merkle sync & folder watcher, conflict resolution policy (`Keep conflict copy` / `Keep local` / `Take remote`), and live text/PNG clipboard preview.
- 🪟 **Windows Explorer SendTo & Instant Autostart:** one-click add/remove for **Right-click → Send to → LierSync** (with app icon and single-instance `--send` forwarding via `:8768`), plus non-blocking OS autostart via direct Win32 Registry API (`--minimized`).
- 📱 **Android v1.3 (Smooth Scroll & Battery Saver):** `LazyColumn` optimization (`key`/`contentType`, recomposition isolation, zero-shadow cards, R8 release minification ~5 MB), plus **Eco background mode** (`FileObserver` `inotify`, `ConnectivityManager.NetworkCallback`, Rust `power_save` discovery cadence, and battery optimization exemption).

## What's New in v1.1 / v1.2

- 🔐 **Security & Encryption:** **X25519** key exchange + **ChaCha20-Poly1305** authenticated wire encryption, **6-digit PIN** pairing, and a persistent **trusted peer whitelist** (`whitelist_only`).
- 📷 **QR Code Pairing:** Instant `liersync://pair?...` QR code generation on both PC and Android, plus an integrated `Camera2` + `ZXing` QR scanner on Android.
- 📶 **Bluetooth RFCOMM SPP:** Direct file & clipboard transfer over Bluetooth between Windows (Winsock `AF_BTH`) and Android without needing a Wi-Fi router.
- 🖼️ **Images in Clipboard:** Send and pull PNG clipboard images between PC (`arboard` + `image`) and Android (`FileProvider`) with SHA-256 anti-echo protection.
- 🔔 **Folder Change Alerts:** Real-time tracking of added, modified, and removed files (`FolderChangeEvent`) with detailed logs and Android notifications (`liersync_alerts`).
- 📤 **System Share Integration:** Receive files and text directly from Android's system Share sheet (`ShareReceiverActivity` for `ACTION_SEND` / `ACTION_SEND_MULTIPLE`), plus `--send` CLI launch arguments and a Windows **SendTo** shortcut installer on PC.

---

## Core Features

### 📤 Quick Send (Files & Folders)
- Queue any number of files and nested directories, **Drag & Drop** into the desktop window, or trigger transfers straight from Android Share / Windows `SendTo`.
- Multi-channel transport selector right inside **Quick Send**: **Peer (P2P)**, **Bluetooth (RFCOMM SPP)**, **FTP** (send & pull to Downloads), **USB Phone (MTP)** (on Desktop), and **Local Folder / USB drive / network share**.
- Interactive incoming transfer consent (**Accept / Accept all / Reject / Reject all**) for **P2P & Bluetooth** (`Always ask` / `Auto for trusted` / `Auto-accept all`), plus optional confirmation before sending.
- **SHA-256** integrity verification on every transfer and persistent transfer history with **Open** and **Folder** actions.
- Automatic LAN peer discovery via UDP multicast (`239.255.77.88:47788`) with broadcast fallback, manual `IP:port` entry with ping checks, and QR/PIN pairing.

### 🔄 Auto Folder Sync (Merkle Diff / Local / FTP / USB MTP) & Change Tracking
- Connection modes per shared folder: **Peer (P2P)** (discovered peer picker or manual `IP:port` with **128 KiB** Merkle Diff), **Local Folder**, **FTP**, and **USB Phone (MTP)** (on Desktop).
- Per-folder direction modes: **Bidirectional (Shared)**, **Send Only**, and **Receive Only**, plus clear old/extra file policies (**Keep old files**, **Move to `.liersync-archive/`**, or **Delete extra files**).
- Diff preview (*download / upload / conflicts*), conflict preservation (`.sync-conflict-<date>`), and live change alerts when files are added, edited, or deleted.
- Android supports `Download/LierSync`, app storage, and arbitrary custom folders via **SAF (`OpenDocumentTree`)**.

### 📋 Shared Clipboard (Text + Images)
- Background two-way sync for both **text and PNG images** guarded by a **SHA-256 anti-echo cache**.
- Manual **Send** and **Pull** buttons, clipboard history, Android notification quick actions (works without opening the app), and a **Quick Settings** tile.

### 🌐 Channels, Background Tray & Localization
- Routing pipeline: `Wi-Fi / LAN` → `Wi-Fi Direct / USB (ADB forward)` → `Bluetooth (RFCOMM SPP)` → `Internet Relay`.
- **System tray** integration on Windows/Linux: closing the window keeps incoming transfers, folder sync, and clipboard sync active in the background.
- Instant **Russian / English** language switching in **Settings** with full persistence for preferences, trusted peers, shared folders, and transfer history.

---

## CLI Tool (`lier-sync-cli`)

```bash
# Start a headless background node
cargo run -p lier-sync-cli -- serve --port 47789 --out ./LierSync_Inbox --share default=./Shared

# Discover peers on the local network
cargo run -p lier-sync-cli -- discover --seconds 5

# Direct file/folder Quick Send
cargo run -p lier-sync-cli -- send "C:\Docs\archive.zip" "C:\Photos" --to 192.168.1.50:47789

# Compare and synchronize a shared folder (Merkle)
cargo run -p lier-sync-cli -- compare --from 192.168.1.50:47789 --folder-id default --dir ./Shared
cargo run -p lier-sync-cli -- sync --from 192.168.1.50:47789 --folder-id default --dir ./Shared

# Push current clipboard contents
cargo run -p lier-sync-cli -- clipboard --to 192.168.1.50:47789

# One-time folder sync (Local, FTP, or USB MTP) and built-in FTP server
cargo run -p lier-sync-cli -- mtp-devices
cargo run -p lier-sync-cli -- folder-compare --left "C:\Music" --right "ftp://192.168.43.1:2121/Music" --hash
cargo run -p lier-sync-cli -- folder-sync --left "C:\Music" --right "ftp://192.168.43.1:2121/Music" --preset two-way
cargo run -p lier-sync-cli -- ftp-serve --dir "C:\Music" --port 2121
```

---

## Repository Structure

One unified repository holds the shared Rust core, desktop app, CLI, and Android client:

```text
LierSync/
├── crates/
│   ├── lier-sync-core/             # Shared cross-platform P2P core
│   │   └── src/
│   │       ├── bluetooth.rs        # Bluetooth RFCOMM SPP (Winsock AF_BTH)
│   │       ├── channel.rs          # Transport channels & routing policies
│   │       ├── clipboard.rs        # Clipboard (text + PNG) & SHA-256 anti-echo guard
│   │       ├── config.rs           # AppConfig, TrustedPeer, transfer history, folders
│   │       ├── discovery.rs        # UDP multicast/broadcast LAN peer discovery (with power_save)
│   │       ├── ecosystem.rs        # Local HTTP bridge (:8768) & single-instance file queue
│   │       ├── endpoint_sync.rs    # Unified Quick Send / Auto-Sync engine (P2P / Local / FTP / MTP)
│   │       ├── folder_sync.rs      # Dual-pane diff, scan cache & parallel local sync workers
│   │       ├── fs_guard.rs         # SyncEchoGuard, mtime preservation, .liersync_part staging, TCP tuning
│   │       ├── ftp_server.rs       # Built-in async FTP server (MLSD, MDTM/MFMT, REST, live events)
│   │       ├── ftp_sync.rs         # Async FTP client (EPSV/PASV, REST resume, MFMT, 2 concurrent workers)
│   │       ├── identity.rs         # Node identity & Downloads\LierSync target path
│   │       ├── ignore.rs           # .liersyncignore gitignore-style exclusion parser
│   │       ├── merkle.rs           # Cached 128 KiB Merkle hashing, diff & conflict resolution policy
│   │       ├── mtp_sync.rs         # Native Windows Portable Devices (USB MTP) integration
│   │       ├── protocol.rs         # Binary wire protocol, encryption & pairing frames
│   │       ├── resume.rs           # .liersync-resume.json checkpoints & network-drop recovery
│   │       ├── security.rs         # X25519 + ChaCha20-Poly1305, PIN pairing, QR URI/PNG
│   │       ├── transport.rs        # TCP P2P server, Quick Send, 4-worker folder sync, chunk pipelining
│   │       └── watcher.rs          # Folder watcher with SyncEchoGuard anti-loop filtering
│   ├── lier-sync-cli/              # Console client & headless node
│   ├── lier-sync-gui/              # Native desktop GUI (iced 0.14 + tray + Win32 Registry/SendTo)
│   │   └── src/views/
│   │       ├── folder_sync.rs      # One-time sync view (filters, checkboxes, batch ops, FTP server)
│   │       └── target_picker.rs    # Reusable connection selector (P2P / BT / FTP / MTP / Local)
│   └── lier-sync-android/          # JNI bridge for the Android client
├── mobile/                         # Android client (Kotlin + Jetpack Compose)
│   ├── app/src/main/
│   │   ├── java/org/larevole/liersync/
│   │   │   ├── nativebridge/       # LierSyncNative.kt (JNI bindings to Rust)
│   │   │   ├── service/            # LierSyncService (parallel SAF cache, FileObserver), Bluetooth, TileService
│   │   │   └── ui/                 # MainActivity, OneTimeSyncTab, QrScannerActivity, ShareReceiverActivity
│   │   └── AndroidManifest.xml
│   ├── build_rust_android.ps1      # cargo-ndk build script for .so libraries
│   └── build.gradle.kts
├── Cargo.toml
├── LICENSE                         # GNU GPLv3
├── README.md                       # Russian documentation
└── README_EN.md                    # English documentation
```

---

## Tech Stack

| Component | Technology |
| --- | --- |
| P2P Core & CLI | Rust 2024 (`tokio`, `socket2`, `serde`, `walkdir`) |
| Crypto & QR | `x25519-dalek`, `chacha20poly1305`, `sha2`, `qrcode` |
| Desktop GUI | `iced` 0.14, `tray-icon` 0.25, `rfd` 0.17, `arboard` 3.7, `image` |
| Android Client | Kotlin 2.0, Jetpack Compose (Material 3), `Camera2`, `com.google.zxing:core`, JNI |
| Bluetooth | Windows Winsock (`AF_BTH` / `BTHPROTO_RFCOMM`) ↔ Android `BluetoothSocket` (SPP) |

---

## Building from Source

### Desktop & CLI (Windows / Linux)
Requires **Rust stable** (edition 2024):

```bash
git clone https://github.com/LaRCorp/LierSync.git
cd LierSync

# Run workspace unit tests
cargo test --workspace

# Run desktop GUI
cargo run -p lier-sync-gui

# Build optimized release binaries (LTO + strip)
cargo build --release -p lier-sync-gui -p lier-sync-cli
```

Release binaries will be output to `target/release/lier-sync-gui.exe` and `target/release/lier-sync-cli.exe` (without `.exe` on Linux).

### Android APK (`mobile/`)
Requires **Android SDK (API 35)**, **Android NDK**, **JDK 17/21**, **Gradle 8.11+**, and **`cargo-ndk`**:

```powershell
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk

cd mobile
.\build_rust_android.ps1
gradle :app:testDebugUnitTest
gradle assembleRelease
```

The release APK will be generated at `mobile/app/build/outputs/apk/release/app-release.apk` (or use `assembleDebug` for debug).

---

## Data Locations

- **Received Files (Windows):** `%USERPROFILE%\Downloads\LierSync\`
- **Received Files (Android):** `Download/LierSync`
- **Config, Trusted Peers & History (Windows):** `%APPDATA%\LaRevole\LierSync\config.json`

---

## License

Released under the **GNU General Public License v3.0 (GPLv3)** — see [LICENSE](LICENSE).

Copyright (c) 2026 LaRevole.

---

### Related Ecosystem Projects
- 🎵🏷️ **[LaRCorp/LierTags](https://github.com/LaRCorp/LierTags)** — fast local audio tag & cover art editor built with Rust and Tauri 2.
- 🌐 **[LaRCorp/LierEX-Q](https://github.com/LaRCorp/LierEX-Q)** — 1-click browser metadata extractor extension.
- 🎮🎬 **[LaRCorp/Lierkour](https://github.com/LaRCorp/Lierkour)** — local cross-platform catalog for movies, series, anime, and video games.
