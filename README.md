<p align="center"><img src="docs/logo.png" width="112" alt=""></p>
<h1 align="center">Aileron</h1>
<p align="center">
  A more functional replacement for Gigabyte Control Center for AERO series laptops.<br>
  Resource efficient, fully local, no telemetry collection. Everything you need without the bloat.
</p>
<p align="center">
  <a href="../../releases/latest"><b>Download</b></a> &nbsp;·&nbsp;
  <a href="#before-you-use-it">Before you use it</a> &nbsp;·&nbsp;
  <a href="#install">Install</a> &nbsp;·&nbsp;
  <a href="#fn-keys">Fn keys</a> &nbsp;·&nbsp;
  <a href="#build">Build</a> &nbsp;·&nbsp;
  <a href="../../issues">Report a bug</a>
</p>

![The dashboard in the dark theme, with dials for the CPU, the GPU and the fans](docs/dashboard.jpg)

## Features

- **Fans:** the laptop's four presets (Eco, Normal, Power, Turbo) and your own curves.
- **Modes:** customizable modes, both presets and user modes.
- **Dashboard:** temperatures, load, fan speeds, memory, battery and drives.
- **Storage:** the health, temperature and SMART values of your SSDs.
- **Fn keys:** restores Fn key functionality with added customization, and a small pop-out to show what changed.
- **Looks:** dark and light glass, user accent color, and variable transparency.

<table>
  <tr>
    <td width="50%"><img src="docs/fans.jpg" alt="The fans screen with a custom curve"><p align="center">Fans</p></td>
    <td width="50%"><img src="docs/modes.jpg" alt="The modes screen"><p align="center">Modes</p></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/storage.jpg" alt="The storage screen with the health of an SSD"><p align="center">Storage</p></td>
    <td width="50%"><img src="docs/light.jpg" alt="The dashboard in the light theme"><p align="center">Light theme</p></td>
  </tr>
</table>

<p align="center"><img src="docs/popouts.png" alt="Pop-outs for a mode, the fans, the volume, the keyboard light, Wi-Fi and airplane mode"></p>
<p align="center">Pop-outs for a mode, the fans, the volume, the keyboard light, Wi-Fi and airplane mode</p>

## Before you use it

Aileron changes the fans, the charge limit and the GPU switch through the laptop's firmware. **It has only been tested on one laptop, an AERO 16 OLED BSF.** Other models have not been tested, but feedback would be greatly appreciated for other devices. That being said, use at your own risk, and please [report any bugs](../../issues) so that I can go in and fix them.

### Important notes

- It only uses a fixed list of firmware commands, the same ones Gigabyte's app uses. The list is at the top of [`src/firmware.rs`](src/firmware.rs).
- It reads fan and charge settings back, and puts the fans back to what they were if a change fails.
- Whatever curve you draw, the fans run at full speed from 95 °C.

> [!IMPORTANT]
> Before using Aileron, make sure to quit Gigabyte Control Center (GCC), because the two would undo each other's settings. Also make sure to stop GCC from starting on startup.
>
> Ideally, close GCC, turn off GCC on startup, and then restart the laptop before using Aileron, to make sure the two do not interfere.

> [!NOTE]
> Lastly, a disclaimer: this is an independent project. It is not made, checked or supported by GIGABYTE.

## Install

1. Download `aileron.zip` from the [latest release](../../releases/latest), unpack it and start `aileron.exe`. There is no installer.
2. Windows may show a "Windows protected your PC" message, because the program isn't signed. Click **More info**, then **Run anyway**. You can compare the file with `SHA256.txt` first, or [build it yourself](#build).
3. Allow administrator rights when it asks. The firmware only answers administrators.
4. If you want to keep it, turn on **Start with Windows** in Settings. This puts a copy in Program Files and adds a scheduled task called Aileron.

**To remove it,** turn **Start with Windows** off, quit Aileron from its tray icon, and delete `aileron.exe`, `C:\Program Files\Aileron` and `%APPDATA%\Aileron`.

## Fn keys

| Key | What it does | Key | What it does |
|:--|:--|:--|:--|
| **Esc** | Next mode | **F7** | Mute |
| **F1** | Sleep | **F8**, **F9** | Volume |
| **F2** | Wi-Fi | **F10** | Touchpad |
| **F3**, **F4** | Brightness | **F11** | Airplane mode |
| **F5** | Next fan curve | **F12** | Dashboard |
| **F6** | Screen off | **Space** | Keyboard light |

If a key does nothing on your keyboard, pick it on the Keys screen and teach it. Pop-outs can be turned off in Settings.

## Privacy

Aileron makes no network connections and collects nothing. What it keeps stays on your laptop:

- **Your settings,** in `%APPDATA%\Aileron\config.toml`.
- **A small log,** `aileron.log`, next to the program. It holds what the app did and which Fn keys it heard, never what you type. It can contain your Windows user name, so look it over before you attach it to a bug report.

## Resource usage

Measured on an AERO 16 OLED BSF:

| | |
|:--|:--|
| **Memory in the tray** | About 3 MB (private) |
| **CPU in the tray** | Nothing measurable over a minute |
| **Opening the window** | About 0.2 seconds |
| **Program size** | About 6 MB, in one file |

The window is a separate process that only exists while it is open. It draws only when something changes, and not at all while nobody can see it.

## Build

Releases are built on Ubuntu 24.04 for Windows, the same way the [workflow](.github/workflows/build.yml) does it:

```sh
sudo apt-get install gcc-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu
cargo build --locked --release --target x86_64-pc-windows-gnu
```

- `cargo test --lib` runs the tests.
- `cargo run` on Linux, or `aileron.exe --sample` on Windows, opens the window with made-up readings.
- `cargo test --release --test cost -- --nocapture` prints what drawing one picture costs.

<details>
<summary>Where things are</summary>

- `src/config.rs`: modes, fan curves, settings and how they are saved
- `src/hw.rs`: the `Hardware` trait, the only way the app reaches the laptop
- `src/ec.rs`: what to tell the laptop's controller, with read-back and undo. Tested against a pretend controller
- `src/controller.rs`, `src/wishes.rs`: do one thing at a time on the controller, newest click first, readings last
- `src/hands.rs`: the background threads, so the window and the tray never wait for the laptop
- `src/firmware.rs`: the WMI calls. Only the names listed there can be used
- `src/autostart.rs`: starting with Windows
- `src/win.rs`: the real laptop (Windows only)
- `src/tray.rs`: the always-running part: icon, Fn keys, pop-outs. It starts the window as a second process
- `src/listen.rs`, `src/keys.rs`: hear and recognize the Fn keys
- `src/watch.rs`: hears when Windows turns the touchpad or airplane mode on or off, for their pop-outs
- `src/log.rs`: a small diary beside the program. No typed text, stays on the laptop
- `src/flip.rs`: answers a slow switch, like Wi-Fi, at once
- `src/smart.rs`: decodes drive health
- `src/app.rs`, `src/app/screens.rs`: the window, and what each screen shows
- `src/window.rs`, `src/paint.rs`: the window's own loop and its small Direct3D 11 painter. It draws only what changed, and rests while nobody can see it
- `src/look.rs`, `src/widgets.rs`: the dark and light glass, the glowing dials, and the controls
- `src/island.rs`: draws the pop-outs
- `src/icons.rs`: all icons, and the ones to choose from for a mode
- `assets/logo/make.py`: draws the logo and writes all of its files
</details>

## License

Aileron's own code is in the public domain under the [Unlicense](LICENSE). The fonts, icons, shaders and packages inside keep their own licenses, collected in [THIRD-PARTY.txt](THIRD-PARTY.txt).

GIGABYTE and AERO are trademarks of GIGA-BYTE Technology Co., Ltd., used here only to say what the program works with.
