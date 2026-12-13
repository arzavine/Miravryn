# Contributing to Miravryn

Principle: **Parity First. Stability Always. Innovation One at a Time.** Bug fixes and compatibility work come before new features. Please open an issue to discuss a larger change before writing it.

## Reporting a bug

Include the Miravryn version, Windows version, Android device and version, connection type (USB or Wi-Fi), the steps to reproduce and what you expected. Command-line output with `-V debug` helps. Remove device serial numbers, IP addresses, file paths and screen content you do not want to share.

## Code changes

- Keep a change focused on one problem.
- Run the checks for the crates you touched, for example `cargo fmt`, `cargo clippy -p <crate>` and `cargo test -p <crate>`. Android server changes need `gradle -p android :server:assembleRelease`.
- Say which device and connection you tested with, or that you could not test on a device.
- See [README.md](README.md#build-from-source) for build prerequisites.

## Licensing of contributions

By contributing you agree that your contribution is licensed under `GPL-3.0-only`, the license of this project. Only submit code you have the right to submit. If you adapt third-party code, keep its copyright and license notices, state that you modified it, and record it in [PROVENANCE.md](PROVENANCE.md).
