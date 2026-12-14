# NVIDIA Profile Toggler

Switch display color profiles — NVIDIA digital vibrance, brightness, contrast and gamma — with global hotkeys.

> **Status: early development.** This is a ground-up rewrite in Rust of the original C#/Avalonia app
> (kept on the [`legacy-csharp`](../../src/branch/legacy-csharp) branch). Display detection and the
> color backends work; profiles, hotkeys and the full UI are next.

## Goals

- **Instant switching**: settings are applied in-process, with no helper executable and no reset flash.
- **Verified**: every change is read back; if Windows or the driver rejects it, you are told why.
- **Safe**: on first run you validate your current display settings as **Default**; it is restored on exit,
  on the next start after a crash, and with a reset hotkey. Re-run the setup any time from the settings.
- **Works on any Windows 10/11 PC**: NVIDIA or not, single or multi-monitor, SDR or HDR. Features a display cannot support are disabled with an explanation.
- **Anti-cheat friendly**: no injection, no graphics hooks; only the same driver and Windows APIs the NVIDIA Control Panel uses.
- **Small**: a single executable, no runtime to install, no network access, no telemetry.

## Troubleshooting

Run a compatibility report from a terminal in the app folder:

```
nvidia-profile-toggler.exe --diagnose                 # read-only
nvidia-profile-toggler.exe --diagnose --write-test    # also tests writes, then restores
nvidia-profile-toggler.exe --reset                    # back to neutral colors on every display
```

Please attach the `--diagnose --write-test` report to bug reports.

## Building

Everything builds on Linux; the Windows binary is cross-compiled.

```sh
# Platform-independent crates: lint and tests
cargo clippy --all-targets -- -D warnings
cargo test

# Windows executable (needs the mingw-w64 toolchain)
cargo build --release --target x86_64-pc-windows-gnu -p nvidia-profile-toggler
```

## Layout

| Crate | Purpose |
|---|---|
| `crates/core` | Profiles, settings, hotkeys, the validated default, legacy import, file storage. Pure Rust, tested on any platform. |
| `crates/display` | Display enumeration and color backends (NVAPI, GDI gamma ramp), verified application. |
| `crates/engine` | Owns the color state: runs hotkey actions, applies profiles and the validated default. |
| `crates/platform` | Windows integration: single instance, autostart, system notifications. |
| `crates/app` | The executable: Slint UI and tray icon. |

## License

MIT — see [LICENSE](LICENSE). The UI is built with [Slint](https://slint.dev) under its royalty-free license.
