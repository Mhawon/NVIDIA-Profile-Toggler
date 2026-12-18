# NVIDIA Profile Toggler

Switch display color profiles — NVIDIA digital vibrance, brightness, contrast and gamma — with global hotkeys.

> **Status: early development.** This is a ground-up rewrite in Rust of the original C#/Avalonia app
> (kept on the [`legacy-csharp`](../../src/branch/legacy-csharp) branch). The app is
> usable: tray, global hotkeys, Default setup, profile and hotkey editors. Packaging is next.

## Goals

- **Instant switching**: settings are applied in-process, with no helper executable and no reset flash.
- **Verified**: every change is read back; if Windows or the driver rejects it, you are told why.
- **Safe**: on first run you validate your current display settings as **Default**; it is restored on exit,
  on the next start after a crash, and with a reset hotkey. Re-run the setup any time from the settings.
- **Works on any Windows 10/11 PC**: NVIDIA or not, single or multi-monitor, SDR or HDR. Features a display cannot support are disabled with an explanation.
- **Anti-cheat friendly**: no injection, no graphics hooks; only the same driver and Windows APIs the NVIDIA Control Panel uses.
- **Small**: a single executable, no runtime to install, no network access, no telemetry.

## Usage

On first start, the setup shows what your displays use now: validate it as your **Default**
(or pick the driver defaults). Then use the hotkeys or the tray menu to switch profiles.

The window shows one sample scene through each profile: click a picture to apply it, and drag the
divider to compare it with Default. The editor previews your changes on a small copy of your screen
or on the sample scene (or, with *Try on the real screen*, on the screen itself), and sets the
displays the profile applies to. Hotkeys are recorded by pressing them, and can
switch to a profile, toggle between two, cycle through several, or reset to Default.

Everything is stored in `config.toml` (button *Edit config file*), which can also be edited by
hand; changes are picked up as soon as the file is saved. For example:

```toml
[[profiles]]
id = "tarkov"
name = "Tarkov"
vibrance = 90        # 0–100, 50 is the driver default
brightness = 0.55    # 0–1, 0.5 is neutral
contrast = 0.7       # 0–1, 0.5 is neutral
gamma = 2.8          # 0.4–2.8, 1.0 is neutral

[[hotkeys]]
keys = "Ctrl+F3"
action = { toggle = ["default", "tarkov"] }   # or { switch = "id" }, { cycle = [...] }, "reset"
```

`default` always means your validated Default. The previous app's `config.json`, if placed next to
the executable, is imported on first start.

Files: `%APPDATA%\NVIDIA Profile Toggler\config.toml`; Default, session and logs (kept 7 days) in
`%LOCALAPPDATA%\NVIDIA Profile Toggler`. Put an empty file named `portable` next to the executable
to keep everything in a `data` folder beside it instead.

`--background` starts the app in the tray without its window (used by *Start with Windows*).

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
scripts/build-release.sh
```

The script puts the executable in `dist/`, then deletes `target/`, which grows to several GB.
Use `scripts/build-release.sh --keep-cache` to keep it and make the next build faster.

The window can be rendered to PNG files on any platform, with made-up data:

```sh
cargo run -p nvidia-profile-toggler --example screens -- <folder> [width height scale]
```

`scripts/make-assets.py` generates the sample scene and the icon.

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
The bundled font, Hanken Grotesk, is under the [SIL Open Font License](assets/fonts/OFL.txt).
