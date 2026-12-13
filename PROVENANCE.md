# Miravryn Source Provenance Policy

> **Reference Baseline**: `scrcpy 5.0.1` (`references/scrcpy/`, unmodified)

Miravryn is **not** a clean-room implementation: `references/scrcpy/` was thoroughly audited in Phase 00 and serves as the authoritative technical reference for wire protocol parity and Android hidden API compatibility.

## Component Provenance Classification

| Path | Authoring Origin | License Status | Attribution & Modification Policy |
|---|---|---|---|
| `crates/miravryn-protocol/` | Independently authored in idiomatic Rust (`#![forbid(unsafe_code)]`) for `scrcpy 5.0.1` wire compatibility | GPL-3.0-only + scrcpy protocol attribution | Zero copied C code; bounded parsing & allowlists enforced |
| `crates/miravryn-adb/` | Independently authored in Rust (TCP `127.0.0.1:5037` smart-socket client + safe CLI fallback) | GPL-3.0-only | Replicates ADB smart-socket & safe tunnel lifecycle semantics |
| `crates/miravryn-media/` | Independently authored Rust wrapper + audited dynamic LGPL FFmpeg FFI | GPL-3.0-only + dynamically linked LGPL-3.0-or-later FFmpeg | No `--enable-gpl` builds permitted |
| `crates/miravryn-core/`, `miravryn-cli/`, `miravryn-render/`, `miravryn-gui/` | Independently authored Rust architecture (`miravryn-render/` active GPU presenter; `miravryn-gui/` native iced launcher) | GPL-3.0-only | CPAL output is lazy and uses no external async runtime. Phase 06 uses gilrs for gamepad input and adapts the Apache-2.0 HID report descriptors from scrcpy. |
| `android/server/` | **Adapted / Derived from `scrcpy 5.0.1` Java server** (`Workarounds`, `FakeContext`, `CleanUp`, `DisplayManager`, `ScreenCapture`, `SurfaceEncoder`, `DisplayMonitor`, `IDisplayWindowListener.aidl`, `LogUtils`, codec enums, Phase 05 audio source selection, AudioRecord timing and capture, MediaCodec audio configuration) | Adapted files: **Apache License 2.0**; Miravryn's additions: GPL-3.0-only | Original Genymobile / Romain Vimont / AOSP headers preserved verbatim + `Modified for Miravryn` notices (`Apache-2.0 §4(b)`) |
| `logo.png` | Official Miravryn visual brand asset | Proprietary / Project Asset | Immutable source asset |
| `references/scrcpy/` | Upstream `scrcpy 5.0.1` reference source (kept in the development repository, not in release source archives) | Apache License 2.0 | Immutable reference archive (`387` files, untouched) |
