# Changelog

## 1.0.0

First release. Windows x64 is the validated platform.

### Included

- Android screen mirroring and control over USB and Wi-Fi ADB, compatible with the scrcpy 5.0.1 protocol.
- Direct3D 11 hardware video decoding and presentation, with software and wgpu fallbacks.
- Audio forwarding, playback and recording.
- Keyboard, mouse, touchpad, clipboard, device power, file push and APK install.
- Volume and brightness sync.
- Virtual displays, app launching, camera mirroring and physical HID modes.
- Command-line interface and native desktop launcher.
- Per-user Windows installer and portable ZIP.

### Changes since the 0.8.0 development builds

- Licensed under GPL-3.0-only.
- The Android server is built as a release artifact.
- Packaged builds use the included ADB and no longer depend on build-machine paths.
- The launcher refreshes device status after a session ends or fails, and Refresh clears old errors.

### Known limitations

See [Known limitations](README.md#known-limitations).
