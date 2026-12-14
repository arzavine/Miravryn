# Miravryn v1.1.0 — Intelligent Connectivity

Miravryn 1.1.0 makes wireless Android connections easier to set up and adds four interface languages.

## Intelligent Connectivity

- Pair with a QR code or six-digit code using Android 11 or later on the same local network.
- Miravryn discovers the device and its connection port, connects when it can verify the device, and saves authorized devices for later. Automatic reconnection is optional.
- Manual pairing accepts the full address and pairing port in one field. QR and manual pairing both include on-screen guides. If automatic connection cannot finish, the Launcher explains where to find the separate connection port.

## Multilingual interface

Choose English, Bahasa Indonesia, 简体中文, Español, or the Windows display language under **Settings → Language**. The Launcher updates immediately and saves the choice. Each catalog contains 553 entries.

## Installation and upgrades

Download the Windows x64 Setup executable or Portable ZIP and verify it against the release SHA-256 checksums. Before upgrading, close Miravryn and run Setup over the existing installation. For a portable upgrade, extract into a new folder and start **Miravryn Launcher.exe**. Both distributions retain preferences under %APPDATA%/Miravryn and include the required ADB, FFmpeg, and Android server runtime files. Setup and the executables are unsigned.

## Known limitations

- Wireless discovery uses IPv4 local multicast. If multicast is blocked, use the address and port from Android's main **Wireless debugging** screen after pairing.
- QR availability and other Android capabilities vary by manufacturer. Device compatibility has been tested on a limited range of Android hardware.
- Independent native-speaker review and physical validation of switching languages during an active mirroring session are pending.
