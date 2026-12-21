# Earshot

A small per-app volume mixer for Windows. Press a shortcut and a panel opens on top of whatever you're doing, games included. It lists every app that's playing audio, each with a 0 to 100 slider and a mute button.

Unlike the Windows mixer and EarTrumpet, Earshot remembers each app's volume itself and puts it back every time the app starts making sound again, including after a reboot.

## Using it

- Ctrl + Alt + V opens or closes the panel. You can change the shortcut in Settings; a single key such as F9 works too.
- Drag a slider, scroll the mouse wheel over it, or click the speaker icon to mute. The brighter part of each bar shows how loud the app is playing right now.
- The A to E buttons at the top are profiles. Each one keeps its own volume for every app. Click a letter and all volumes switch to what that profile last had. There's nothing to save: any change you make goes into the profile you're on.
- Esc, the X button, or clicking anywhere outside the panel, closes it.
- The list updates by itself while the panel is open: apps appear and disappear as they start or stop using audio, and so do output devices. Apps built on WebView2, such as the new Teams and Outlook, are listed under their own name.
- The tray icon opens the panel on left-click. Right-click it for Settings and Quit.

## Settings

| Setting | What it does |
| --- | --- |
| Shortcut to open | Click it, then press the key or key combination you want. |
| Start with Windows | Adds Earshot to your user's startup programs (`HKCU\...\Run`). It starts hidden in the tray. |
| Where the panel opens | Bottom right, above the tray, or the center of the screen. Either way it opens on the monitor your mouse is on. |
| Closing minimizes to tray | On by default: the X button and Alt+F4 hide the panel. Turn it off and they quit Earshot. |
| Classic Windows volume icon | Shows the Windows speaker icon in the tray instead of the Earshot logo. |
| Move the mouse when opened with the shortcut | When you open the panel with the shortcut, the mouse moves onto it. Useful in games that hide or lock the cursor. Opening it from the tray never moves the mouse. Choose where it lands: the middle of the panel, the master volume bar, or the bar of the app you were using when you opened the panel. |
| Spatial sound | Off, Windows Sonic, or whatever Dolby or DTS formats your output device supports. This is the same setting as in Windows Sound settings. |
| Hide the profile buttons | Hides A to E in the panel. The active profile and any app rules keep working. |
| App rules | Pick a program (for example game.exe) and a profile. While that program runs, Earshot switches to that profile. When it closes, the profile you had before comes back. If several rules match, the one highest in the list wins. |

## How volumes are remembered

Settings and volumes are saved in `%APPDATA%\Earshot\config.json`, per profile and keyed by executable name (`spotify.exe`), so every window and process of an app shares one volume. The selected profile is saved too, so it's still active after a reboot.

- The first time Earshot sees an app, it saves that app's current volume.
- When an app starts playing audio again (after a restart, a reboot, or reopening the app), Earshot applies the saved volume and keeps applying it for 8 seconds, because many apps and games reset their own volume while they load.
- Changes you make in Earshot are saved. So are changes made elsewhere, such as in the Windows volume mixer.
- An app that a profile has never seen starts with the volume it had in the profile you came from.

The master volume is shown for convenience. Windows already remembers that one, so Earshot doesn't save it.

## Known limits

- Games running in exclusive fullscreen don't let any other window draw on top of them. Borderless or windowed fullscreen works, and so does the "fullscreen" mode of most modern DirectX 12/Vulkan games, which Windows runs as borderless. If the panel doesn't appear over a game, switch that game to borderless.
- Launching Earshot a second time does nothing while it's already running. Use the shortcut or the tray icon instead.

Problems are logged to `%APPDATA%\Earshot\earshot.log`.

## Building

Requires Rust (stable, MSVC toolchain) on Windows.

```powershell
cargo build --release
```

The executable is `target\release\earshot.exe`, a single file with no installer. Put it somewhere permanent before you turn on "Start with Windows", because the startup entry points to wherever the exe is at that moment.

If the project folder has a very long path and linking fails with `LNK1104`, build into a shorter folder:

```powershell
$env:CARGO_TARGET_DIR = "C:\temp\earshot-target"; cargo build --release
```

Tests: `cargo test`.

## Code layout

- `src/audio.rs`: background thread that owns all Windows Core Audio objects, lists sessions, and restores saved volumes (`reconcile` holds the rules), and switches profiles for app rules.
- `src/app.rs`: the egui panel, settings, global shortcut, and tray icon.
- `src/win.rs`: Win32 helpers for placing and focusing the window, app names and icons, and autostart.
- `src/config.rs`: settings file and profiles.
- `src/spatial.rs`: reads and sets the spatial sound format of the default output device.
- `assets/earshot.ico` and `assets/tray.ico`: the app icon and its larger tray variant, embedded in the exe by `build.rs`. `assets/make-icon.ps1` redraws them (`-Tray` for the tray one).
