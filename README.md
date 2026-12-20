<div align="center">

<img src="assets/icon.png" width="96" alt="">

# NVIDIA Profile Toggler

Switch your display colors with a hotkey: digital vibrance, brightness, contrast and gamma.

**[Download the latest release](../../releases/latest)** · Windows 10/11 · MIT

<img src="docs/screenshots/profiles.png" alt="Main window: a scene split between the Tarkov profile and Default, with the list of profiles below">

</div>

Make one profile per game or per use, then switch between them without opening the NVIDIA Control Panel.
Your normal colors are saved as **Default** and always brought back.

## Features

- **Instant**: settings are applied in-process, with no helper executable and no reset flash.
- **Global hotkeys**: switch to a profile, toggle between two, cycle through several, or reset to Default.
- **Preview before you apply**: compare each profile with Default on a simulated picture, or try it on the real screen.
- **Per display**: choose which displays each profile applies to.
- **Default is restored** when you quit, with a reset hotkey, and on the next start after a crash.
- **Verified**: every change is read back; if Windows or the driver rejects it, you are told why.
- **Small**: a single executable with a tray icon. No runtime to install, no network access, no telemetry.
- **No injection, no graphics hooks**: only driver and Windows display APIs.

| Profile editor | Hotkeys |
|---|---|
| ![Profile editor with sliders, tone curve and preview](docs/screenshots/editor.png) | ![List of global hotkeys and their actions](docs/screenshots/hotkeys.png) |

## Requirements

Windows 10 or 11, 64-bit. Digital vibrance needs an NVIDIA GPU; brightness, contrast and gamma do not.
Features a display cannot support are disabled with an explanation.

## Install

1. Download `NVIDIA-Profile-Toggler-2.0.0-win-x64.zip` from the [latest release](../../releases/latest).
2. Extract it where you want to keep the app.
3. Run `nvidia-profile-toggler.exe`.

The executable is not code-signed, so Windows SmartScreen may show a warning on first start.

### Coming from version 1

Version 2 is a complete rewrite in Rust of the original C# app, whose code is kept on the
[`legacy-csharp`](../../tree/legacy-csharp) branch. To import your settings, put your old `config.json`
next to the new executable before its first start.

## Usage

On first start, the app shows what your displays use now. Save it as your **Default**, or pick neutral colors.

![First start: confirm that your screens look normal](docs/screenshots/setup.png)

Then use the hotkeys or the tray menu to switch profiles. In the window, click a picture to apply its
profile and drag the divider to compare it with Default. Hotkeys are recorded by pressing them.

### Configuration file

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

`default` always means your validated Default.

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
