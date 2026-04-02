<p align="center">
  <img src="Assets/ico.ico" alt="NVIDIA Profile Toggler icon" width="96" />
</p>

<h1 align="center">NVIDIA Profile Toggler</h1>

<p align="center">
  A lightweight Windows utility to create, save, and switch NVIDIA color profiles with global hotkeys.
</p>

<p align="center">
  <a href="https://github.com/Mhawon/NVIDIA-Profile-Toogler/releases">Download latest release</a>
</p>

![NVIDIA Profile Toggler screenshot](https://github.com/Mhawon/NVIDIA-Profile-Toogler/assets/62069239/651e065e-2b47-495c-a5b7-5a13349949d0)


## ✨ Features

- **Profile Management**: Create and save custom color profiles with specific settings for:
  - Digital Vibrance
  - Brightness
  - Contrast
  - Gamma
- **Global Hotkeys**: Configure system-wide hotkeys to:
  - Switch directly to a specific profile.
  - Toggle between two different profiles.
- **Multi-Display Support**: Apply color profiles to one or more selected displays.
- **Tray Integration**: The application can run in the system tray for easy access and minimal footprint.
- **Startup Options**: Configure the application to:
  - Start with Windows.
  - Start minimized to the tray.
  - Hide to the tray when the window is closed.

## 🚀 Getting Started

1.  Go to the [Releases page](https://github.com/Mhawon/NVIDIA-Profile-Toogler/releases).
2.  Download the `NVIDIA-Profile-Toogler.zip` file from the latest release.
3.  Unzip the archive to a location of your choice.
4.  Run `NVIDIA Profile Toggler.exe`.

## 📦 Requirements

- Windows
- NVIDIA GPU
- No separate .NET runtime installation required for the published build

## 🛠️ How to Use

- **Create a Profile**: Click the "➕" button to open the profile editor, give your profile a name, adjust the sliders, and save.
- **Set Hotkeys**: Click the "⌨️" button to open the hotkey manager. You can add a new hotkey, assign it a key combination, and define its logic (switch to a single profile or toggle between two).
- **Apply a Profile**: Click the "▶️" button next to a profile to apply it to your selected displays.
- **Settings**: Click the "⚙️" button to configure startup options and select the displays you want to control.

## 👨‍💻 Building from Source

If you want to build the project yourself, you'll need:

- [.NET 6 SDK](https://dotnet.microsoft.com/download/dotnet/6.0) or later.

To build the release package from the repository root, run:

```bash
./build.ps1
```

This publishes the main app and bundles `ColorApplier` into `NVCP_Avalonia/bin/Release/net6.0-windows/publish/`.

## 🤝 Contributing

Contributions are welcome! If you have a feature request, bug report, or want to contribute to the code, please feel free to open an issue or a pull request.

## 📄 License

This project is licensed under the MIT License. See the [LICENSE](LICENSE) file for details.
