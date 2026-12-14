Miravryn @VERSION@ - Beyond Mirroring.
For Windows 10/11 x64.

START
  1. Enable USB debugging on the Android device and connect it by USB.
  2. Open "Miravryn Launcher.exe" (installed copies: Start menu > Miravryn).
  3. Accept the debugging prompt on the device, then start a session.

  For Wi-Fi on Android 11 or later, enable Wireless debugging and open Devices >
  Wireless pairing. Use the QR code or the six-digit code. Select the interface
  language under Settings > Language.

  Command line: miravryn.exe --help

GOOD TO KNOW
  - Settings are stored per Windows user in %APPDATA%\Miravryn, for the installed and the
    ZIP copy alike. The ZIP copy therefore does not carry its settings with it.
  - The included adb.exe is used unless the ADB environment variable names another one.
    If an ADB server is already running, Miravryn connects to it.
  - The ADB server keeps running after Miravryn closes. Before moving or deleting the ZIP
    folder, run:  adb.exe kill-server
  - Wi-Fi mirroring depends on the wireless link to the phone and can stutter. Use USB
    for smooth playback.
  - These binaries are not code-signed. Windows SmartScreen may warn about an unknown
    publisher. Only run files whose SHA-256 matches the checksum you were given.

LICENSE
  Copyright (c) 2026 Miravryn Contributors. Miravryn is free software under the GNU General
  Public License version 3 only, without any warranty. See licenses\GPL-3.0.txt. The
  "licenses" folder also holds the notices of the components included here, and the source
  code is published with each release.
