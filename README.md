# BVM - Better Volume Mixer

[![build](https://github.com/Niels27/bvm/actions/workflows/build.yml/badge.svg)](https://github.com/Niels27/bvm/actions/workflows/build.yml)
[![codeql](https://github.com/Niels27/bvm/actions/workflows/codeql.yml/badge.svg)](https://github.com/Niels27/bvm/actions/workflows/codeql.yml)

Set every app's volume, switch speakers and microphones and mute anything with one key, from a panel that opens over whatever you're doing.

BVM is a Windows tray app for people who change audio settings often and don't want to leave a game or a call to do it. It remembers each app's volume itself and applies it again when the app comes back, including after a reboot. It is a mixer and device switcher; it has no equalizer, effects or recording.

| Volume | Devices |
| --- | --- |
| ![Volume tab with a slider and mute button for each app](docs/volume.png) | ![Devices tab with outputs and microphones](docs/devices.png) |

| Settings | Shortcuts |
| --- | --- |
| ![Settings](docs/settings.png) | ![Shortcut list with keys for muting and switching output](docs/shortcuts.png) |

| See-through background with blur |
| --- |
| ![Volume tab over a sunset landscape that shows blurred through its background](docs/blur.png) |

## Compared with the Windows mixer

- Opens with one shortcut, on top of the program you are in.
- Keeps five volume profiles and can switch between them when a chosen program runs.
- Switches the output or microphone in one click, from the panel, the tray or a key.
- Binds keys to mute the app in front, mute chosen apps, mute the microphone and more.
- Lets you hide apps and drag the rest into your own order.
- A compact layout that fits each app on one line.
- Ten themes: one that follows your Windows mode, dark, light, five colors, true black and carbon.
- A see-through background with adjustable opacity and, on Windows 11, blur. Text and controls stay solid.

## Features

### Volume

- A slider, level meter and mute button for every app that plays sound, plus the master volume.
- Saved volumes per app, reapplied after restarts.
- Profiles A to E, each with its own volumes. A profile can follow a program: it switches while that program runs and switches back afterwards. Link programs under Profiles in Settings.
- Apps built on WebView2, such as the new Teams and Outlook, are listed under their own names. Apps stay listed while they run, even when silent.
- Hide an app with the eye that appears next to its name; in the compact layout, right-click its icon. Drag an app's icon to reorder the list.

### Devices

- Click a device's name to make it the default.
- Volume, mute and a level meter for every output and microphone.
- A test sound for outputs and a live test for microphones. Nothing is recorded.
- Spatial sound (Windows Sonic, Dolby, DTS) per output and microphone enhancements such as Voice clarity, where the hardware supports them.
- Star your usual outputs to switch between them from the tray.
- Disable and enable devices, and open Windows' sound settings from the cogwheel next to Output or Input.

### Shortcuts

Ctrl + F12 opens the panel, Ctrl + F11 mutes the app in front and Ctrl + F10 mutes the microphone; all of them can be changed under Shortcuts in Settings. The rest are unset until you choose them:

- open the panel on the Devices tab
- mute all sound, or turn the master volume up and down
- mute the app in front, or turn it up and down
- mute a set of chosen apps together
- next output, a specific output, mute the microphone, next or specific microphone
- next profile, or profile A to E

A key that BVM takes no longer reaches games or other apps. Volume keys move 5% per press.

## Download

Get `BVM.exe` from the [Releases](../../releases) page. It is a single exe with no installer, for 64-bit Windows 10 and 11.

The exe is not code-signed, so Windows SmartScreen may show a warning on first run. See [Security and privacy](#security-and-privacy) for how to verify a download.

## Getting started

1. Put `BVM.exe` in a folder where it can stay, and run it.
2. Press Ctrl + F12, or left-click the tray icon.
3. In Settings (the gear), turn on Start with Windows if you want it running after a reboot.

Esc, the X button or a click outside the panel closes it. Drag the top of the panel to move it. When a list is long enough to scroll, drag the bottom edge to make it taller or shorter.

## How it works

BVM uses the Windows Core Audio interfaces for volumes, meters and mute. When an app starts playing again, BVM applies the saved volume and keeps applying it for 8 seconds, because many apps reset their own volume while loading. Changes made elsewhere, such as in the Windows mixer, are saved too. Master and device volumes are left to Windows, which already remembers them.

Settings and volumes are stored in `%APPDATA%\BVM\config.json`, keyed by executable name.

## Limits

- A game in exclusive fullscreen cannot be drawn over. Borderless or windowed fullscreen works.
- Some games, such as Genshin Impact, block the shortcut unless BVM also runs as administrator. Settings shows a warning sign next to Open on top of other windows when it doesn't; click it to restart that way.
- Switching the default device, and enabling or disabling devices, use an undocumented Windows interface, as other audio switchers do. A Windows update could break it; BVM shows a message if a switch fails.

## Security and privacy

- Network: no telemetry. Once a day, and when you click Check for updates, BVM asks `api.github.com` for the latest release of this repository. When you install an update it downloads `BVM.exe` and `SHA256SUMS.txt` from this repository's release. Turn off Daily next to Check for updates in Settings to stop the daily request.
- Permissions: runs without admin rights. You only need them for games that block the shortcut, and Windows asks you each time BVM is started that way.
- Files: settings, the update check's state and `bvm.log` in `%APPDATA%\BVM`. Start with Windows adds a per-user startup entry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
- Microphone: opened only while you run a mic test. Nothing is recorded or sent.
- Processes: BVM reads the names of running programs, to list apps, apply profile rules and find the app in front.
- Keyboard: BVM registers only the shortcuts you set, with Windows' hotkey function. It does not monitor your typing.

Releases are built by GitHub Actions from this repository. To verify a download, compare its hash with `SHA256SUMS.txt`, or check the build attestation with the [GitHub CLI](https://cli.github.com):

```
gh attestation verify BVM.exe --repo Niels27/bvm
```

To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Uninstall

Turn off Start with Windows, quit BVM from the tray menu and delete the exe. Delete `%APPDATA%\BVM` to remove the settings.

## Building

Requires stable Rust with the MSVC toolchain.

```powershell
cargo test
cargo build --release
```

`install.ps1` copies the built exe to `%LOCALAPPDATA%\Programs\BVM` and starts it. If linking fails with `LNK1104`, set `CARGO_TARGET_DIR` to a short folder such as `C:\bvm-target`.

To release, tag the commit `vX.Y.Z` and push the tag. Tag with `git tag -a vX.Y.Z -m important` for security or data-loss fixes; users then get a prompt.

## License

[MIT](LICENSE)
