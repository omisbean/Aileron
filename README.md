<p align="center"><img src="docs/logo.png" width="120" alt=""></p>
<h1 align="center">Aileron</h1>
<p align="center">A small, quiet replacement for Gigabyte Control Center on the AERO 16 OLED.<br>Written in Rust. One file, no installer, no network connections.</p>

![The dashboard in the dark theme, with glowing dials for the CPU, the GPU and the fans](docs/dashboard.jpg)

## What it does

- **Fans:** the laptop's four presets (Eco, Normal, Power, Turbo) and your own curves, drawn by hand.
- **Modes:** your own sets of fan curve, power mode, charge limit, display output, GPU MUX switch and pop-outs, with names and icons you pick. Fn+Esc steps through them.
- **Dashboard:** temperatures, load, fan speeds, memory, battery and drives.
- **Storage:** the health, temperature and SMART values of your SSDs.
- **Fn keys:** they all keep working without Gigabyte's app, and a small pop-out shows what changed.
- **Looks:** dark and light glass, any accent color, and as much transparency as you like.

| | |
|---|---|
| ![Fan curves](docs/fans.jpg) | ![Modes](docs/modes.jpg) |
| ![Storage](docs/storage.jpg) | ![The dashboard in the light theme](docs/light.jpg) |

![Pop-outs for a mode, the fans, the volume, the keyboard light, Wi-Fi and airplane mode](docs/popouts.png)

## Before you use it

Aileron changes the fans, the charge limit and the GPU switch through the laptop's firmware. **It has only been tested on one laptop, an AERO 16 OLED BSF.** Other models may use the same commands for something else. On those, Aileron shows a notice and you use it at your own risk.

Not confirmed yet, even on that one: the GPU MUX switch. It takes a restart, and Aileron asks before it does that.

What it does to stay safe:

- It only uses a fixed list of firmware commands, the same ones Gigabyte's app uses. The list is at the top of [`src/firmware.rs`](src/firmware.rs).
- It reads fan and charge settings back, and puts the fans back to what they were if a change fails.
- Whatever curve you draw, the fans run at full speed from 95 °C.

Quit Gigabyte Control Center first, because the two would undo each other's settings.

This is an independent project. It is not made, checked or supported by GIGABYTE.

## Install

1. Download `aileron.zip` from the [latest release](../../releases/latest), unpack it and start `aileron.exe`.
2. Windows may say that it protected your PC, because the program isn't signed. "More info" and then "Run anyway" starts it. You can compare the file with `SHA256.txt` first, or build it yourself.
3. It asks for administrator rights, because the firmware only answers administrators.
4. If you like it, turn on "Start with Windows" in Settings. That puts a copy in Program Files and adds a scheduled task called Aileron, because a normal startup entry can't start a program with those rights.

To remove it, turn "Start with Windows" off, quit it from the tray icon, and delete `aileron.exe`, `C:\Program Files\Aileron` and `%APPDATA%\Aileron`.

## Fn keys

| Key | Does | Key | Does |
|---|---|---|---|
| Esc | Next mode | F7 | Mute |
| F1 | Sleep | F8, F9 | Volume |
| F2 | Wi-Fi | F10 | Touchpad |
| F3, F4 | Brightness | F11 | Airplane mode |
| F5 | Next fan curve | F12 | Dashboard |
| F6 | Screen off | Space | Keyboard light |

If a key does nothing on your keyboard, pick it on the Keys screen and teach it. Pop-outs can be turned off in Settings.

## Privacy

Aileron makes no network connections and collects nothing. Your settings are in `%APPDATA%\Aileron\config.toml`. A short diary, `aileron.log`, is kept beside the program for finding problems. It holds what the app did and which Fn keys it heard, never what you type. Look it over before you share it, because it can contain your Windows user name.

## What it costs

Measured on an AERO 16 OLED BSF with the last test version before 1.1, sitting in the tray: about 3 MB of private memory, and no measurable processor time over a minute. The window is a second process that only exists while it is open. It draws only when something changes, and not at all while nobody can see it.

## Build

Releases are built on Ubuntu 24.04 for Windows, which is also what the [workflow](.github/workflows/build.yml) does:

```sh
sudo apt-get install gcc-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu
cargo build --locked --release --target x86_64-pc-windows-gnu
```

`cargo test --lib` runs the tests. On Linux, `cargo run` opens the window with made-up readings, and on Windows `aileron.exe --sample` does the same. `cargo test --release --test cost -- --nocapture` prints what one picture costs.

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

Aileron's own code is in the public domain under the [Unlicense](LICENSE): do whatever you like with it. The fonts, icons, shaders and packages inside keep their own licenses, collected in [THIRD-PARTY.txt](THIRD-PARTY.txt). `python3 tools/licenses.py` writes that file.

GIGABYTE and AERO are trademarks of GIGA-BYTE Technology Co., Ltd., used here only to say what the program works with.
