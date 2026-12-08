# LierSync Mobile (Android) — v1.5

**[🇷🇺 Русский README](../README.md) | [🇺🇸 English README](../README_EN.md)**

Android client (`org.larevole.liersync`) built with **Kotlin + Jetpack Compose** and backed by the shared Rust P2P engine (`crates/lier-sync-android` + `crates/lier-sync-core` via JNI).

## Features (v1.5)
- **Multi-Channel Quick Send & Consent:** Choose **Peer (P2P)**, **Bluetooth (RFCOMM SPP)**, **FTP** (send & pull to `Download/LierSync`), or **Local Folder** (including SAF), with `ShareReceiverActivity` (`ACTION_SEND` / `ACTION_SEND_MULTIPLE`), interactive incoming P2P/Bluetooth approval (**Accept / Accept all / Reject / Reject all**), optional outgoing send confirmation, SHA-256 verification, and persistent transfer history.
- **One-Time Folder Sync & Built-in FTP Server:** Compare and sync phone folders locally, via encrypted P2P (`LierSync`), or over FTP; start an embedded FTP server right from the phone so any PC can sync over LAN/Wi-Fi.
- **Multi-Channel Auto Folder Sync & Change Alerts:** Supports discovered P2P peers / manual `IP:port` (128 KiB Merkle Diff), **Local Folder** (including SAF target mirroring), and **FTP**, with bidirectional / send-only / receive-only modes, old/extra file policies (**Keep**, **Archive**, **Delete**), and real-time folder change notifications (`liersync_alerts`).
- **Clipboard Text & Images:** Background text and PNG image sync via `FileProvider` with SHA-256 anti-echo guard, notification quick actions (**Send** / **Pull**), and Quick Settings tile.
- **Security & QR Pairing:** `X25519` + `ChaCha20-Poly1305` encrypted sessions, 6-digit PIN pairing, trusted peer whitelist, QR code generation, and built-in `Camera2` + ZXing QR scanner.
- **Transport Channels:** Wi-Fi / LAN (`MulticastLock`), Wi-Fi Direct / USB (`adb forward`), Bluetooth RFCOMM SPP (`BluetoothSyncManager`), and Internet Relay.

## Build Native Core & APK
```powershell
# From the mobile/ directory
.\build_rust_android.ps1
gradle assembleRelease
```
> **Note:** Open the `mobile/` folder in **Android Studio** or run `gradle assembleRelease` with JDK 17/21 and Android SDK 35 (`ANDROID_HOME` configured).

Licensed under **GNU GPLv3** — Copyright (C) 2026 LaRevole.
