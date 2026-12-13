# Security Policy

## Supported versions

Security fixes are made for the latest released version.

## Reporting a vulnerability

Please report suspected vulnerabilities privately with **Report a vulnerability** on this repository's **Security** tab. Do not open a public issue for a problem that could put users at risk. Include the version, the steps to reproduce and the impact you expect.

## What to keep in mind when using Miravryn

- USB debugging gives an authorized computer broad control of the phone. Authorize only computers you trust, and turn debugging off when you do not need it.
- Classic Wi-Fi ADB (`--tcpip`) leaves an ADB port open on your network until the phone restarts or you run `adb usb`.
- Release binaries are not code-signed. Compare downloads with the published SHA-256 checksums.
