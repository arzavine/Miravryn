<p align="center">
  <img src="logo.png" alt="Miravryn logo" width="128">
</p>

<h1 align="center">Miravryn</h1>
<p align="center"><strong>Beyond Mirroring.</strong></p>

Miravryn mirrors and controls an Android device from a desktop computer over ADB. It has a native launcher, a command-line interface and a small server that runs on the phone only while a session is active. The desktop side is written in Rust, the Android side in Java.

Miravryn is an independent project. It uses [scrcpy](https://github.com/Genymobile/scrcpy) 5.0.1 as its protocol and implementation reference, and its Android server contains code adapted from scrcpy. It is not affiliated with or endorsed by the scrcpy authors or Google.

![Miravryn's manual wireless pairing guide with fictional example values](docs/images/overview.png)

## Features

- Screen mirroring with H.264, H.265 or AV1, using Direct3D 11 hardware decoding on Windows where available.
- Audio forwarding (Opus, AAC, FLAC, PCM) and recording to common containers.
- Keyboard, mouse and touchpad control, clipboard sync, file push and APK install by drag and drop.
- Volume and brightness sync between phone and computer.
- Virtual displays, app launching and camera mirroring on devices that support them.
- Physical HID modes for keyboard, mouse and gamepad.
- A desktop launcher with presets, saved setups and light, dark and glass appearances.
- Wireless QR and six-digit pairing, local discovery, automatic connection, and optional reconnection to remembered devices.
- An interface in English, Bahasa Indonesia, 简体中文, and Español, selectable in **Settings → Language** or matched to the Windows display language.

## Requirements

- Windows 10 or 11, x64.
- An Android device with USB debugging allowed. The device needs Android 5.0 or later; audio needs Android 11 or later and camera mirroring needs Android 12 or later.
- A USB data cable for USB connections. For wireless debugging, use Android 11 or later and a shared local network.

No FFmpeg, Java, Android SDK or Visual C++ redistributable installation is needed to run the release packages.

## Install

Download from the release page of this repository and check the file against `SHA256SUMS.txt`:

```powershell
Get-FileHash .\Miravryn-1.1.0-Windows-x64-Setup.exe -Algorithm SHA256
```

**Installer** (`Miravryn-1.1.0-Windows-x64-Setup.exe`): installs for the current user without administrator rights and adds a Start menu shortcut. Uninstall from Windows Settings; your preferences are kept.

**Portable** (`Miravryn-1.1.0-Windows-x64-Portable.zip`): extract anywhere and open `Miravryn Launcher.exe`. Settings are still stored per Windows user in `%APPDATA%\Miravryn`.

The binaries are not code-signed, so Windows SmartScreen may warn about an unknown publisher.

## Prepare the Android device

1. Open **Settings > About phone** and tap **Build number** seven times to unlock Developer options.
2. In **Developer options**, turn on **USB debugging**.
3. Connect the cable and accept the "Allow USB debugging" prompt on the phone.

Menu names differ between manufacturers. Some devices also require a separate option to allow input control over USB debugging.

## Connect

**USB.** Start Miravryn, select the device and choose **Start session**.

**Wi-Fi, from a USB connection.** With the phone connected by USB and on the same network, use the option on the **Devices** page to enable classic Wi-Fi ADB, or run:

```powershell
.\miravryn.exe --tcpip
```

**Wi-Fi, wireless debugging (Android 11 or later).** Put both devices on the same local network and enable **Wireless debugging** in Android's Developer options. In Miravryn, open **Devices → Wireless pairing** and use Android's **Pair device with QR code** scanner. If the scanner is unavailable, use **Pair device with pairing code** and copy the full address with its pairing port and the six-digit code into **Manual pairing**.

Miravryn connects automatically when it discovers the connection port. If prompted, use the separate address and port from the main **Wireless debugging** screen. **Remembered devices** lets you reconnect, forget a device, or opt in to automatic reconnection. [Connectivity guide](docs/connectivity.md)

Classic Wi-Fi ADB leaves the phone listening on your network until you restart it or run `adb usb`. Use it only on networks you trust.

## Basic use

- Choose a preset (Performance, Balanced or Quality) and a source on **Overview**, then **Start session**.
- **F6** shows or hides the live controls in the launcher. **Left Alt** in the mirroring window captures or releases the mouse.
- For recording, set the folder and name on **Recording** before starting; disconnect to finish the file.
- Command line: `miravryn.exe --help` lists all options. `miravryn.exe -r clip.mp4` records while mirroring.

## Known limitations

- Windows is the only validated desktop platform. Linux and macOS code paths exist but have not been physically validated.
- Physical testing covered a limited range of Android devices. Pairing options and capabilities vary by manufacturer.
- Wi-Fi streaming quality depends on the wireless link to the phone and can stutter. Use USB for smooth playback.
- Virtual display, camera, HID and gamepad features depend on the device and Android version. AOA and gamepad input have not been physically verified.
- End-to-end latency has not been measured with optical equipment.
- The Windows packages have not been verified on a separate clean machine.
- The binaries are unsigned.
- Independent native-speaker review and physical validation of language switching during an active mirroring session are pending.

## Build from source

You need Windows with:

- Rust stable (MSVC toolchain, 1.88 or later) and the Visual Studio C++ build tools and Windows SDK;
- LLVM (for `libclang`);
- the FFmpeg 8.1 LGPL shared SDK, for example from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds);
- JDK 17 or later, Gradle 9 and the Android SDK (platform 36 and platform-tools);
- Python 3.14 and Inno Setup 6 for packaging.

```powershell
gradle -p android :server:assembleRelease
```

```powershell
$env:FFMPEG_DIR = "C:\path\to\ffmpeg-8.1-lgpl-shared"; cargo build --release
```

Packaging also needs the pinned ADB runtime, prepared once:

```powershell
python scripts\fetch-adb.py C:\path\to\work C:\path\to\adb-runtime
```

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1 -AdbDir C:\path\to\adb-runtime
```

The last command builds the release packages into `dist/releases/<version>`; see [packaging/README.md](packaging/README.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems as described in [SECURITY.md](SECURITY.md).

## License

Copyright (c) 2026 Miravryn Contributors.

Miravryn is free software under the [GNU General Public License, version 3 only](LICENSE) (`GPL-3.0-only`), without any warranty. Files adapted from scrcpy keep their Apache License 2.0 notices. Bundled components keep their own licenses; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [PROVENANCE.md](PROVENANCE.md). The name and logo are covered by the [branding policy](TRADEMARK_POLICY.md).
