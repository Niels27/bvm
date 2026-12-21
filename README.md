# SAM (Smart Audio Manager)

A small volume mixer and audio device switcher for Windows. Press a shortcut and a panel opens on top of whatever you're doing, games included. It lists every app that's playing audio, each with a 0 to 100 slider and a mute button. A second tab lists your speakers, headphones and microphones, so you can switch the default device without opening Windows settings.

Unlike the Windows mixer and EarTrumpet, SAM remembers each app's volume itself and puts it back every time the app starts making sound again, including after a reboot.

## Using it

- Ctrl + Alt + V opens or closes the panel. You can change the shortcut in Settings; a single key such as F9 works too.
- Drag a slider, scroll the mouse wheel over it, or click the speaker icon to mute. The brighter part of each bar shows how loud the app is playing right now.
- The A to E buttons under the tabs are profiles. Each one keeps its own volume for every app. Click a letter and all volumes switch to what that profile last had. There's nothing to save: any change you make goes into the profile you're on.
- Esc, the X button, or clicking anywhere outside the panel closes it (unless you turned off "Open on top of other windows"). Opening a device's Windows settings is the exception: the panel stays open until you come back to it.
- Drag the empty part of the top of the panel to move it. It opens in its usual spot again next time.
- The list updates by itself while the panel is open, and so does the list of devices. Drag an app's icon to move it up or down; the order is saved. An app appears the first time it plays sound and then stays listed for as long as it's running, even while it's silent (Teams drops its sound session between calls). Apps built on WebView2, such as the new Teams and Outlook, are listed under their own name.
- Point at an app and click the eye after its name to hide it. Click "Show hidden" at the top of the list to see hidden apps in their usual places, with Unhide on each. Hidden apps still get their saved volume.
- The tray icon opens the panel on left-click. Right-click it to switch to one of your starred outputs, or for Settings and Quit.

## Devices

The Devices tab lists outputs first, then microphones. Click "Output" or "Input" to fold that section away or open it again; SAM remembers it. Click "Show disabled" to also list devices that are disabled in Windows; click Enable on one to turn it back on, or Disable above the icons of an enabled one to turn it off. Right-clicking a device does the same. Each row has:

- a dot on the left, filled for the current default device. Click an empty dot, or the device's name, to make that device the default for everything (apps, games, and calls).
- the device's own volume slider with a live level, and a mute button.
- a star after the name (outputs only; it appears when you point at the row). The device switcher tray icon can cycle through starred outputs.
- a test button. On an output it plays a short chime on that device, even if it isn't the default. On a microphone it opens the mic until you click it again or close the panel, so its bar shows what it picks up. Nothing is recorded.
- on an output, a spatial sound button (a dot with sound waves). It is blue when spatial sound is on; click it to pick Off, Windows Sonic, or a Dolby or DTS format the device supports.
- on a microphone, an enhancements button (a waveform) for effects such as Voice clarity that the driver lets apps switch on or off. It is dimmed when the microphone offers none.
- a gear that opens the device's page in Windows Settings, or the classic Sound control panel if you turned that on.

### Device switcher tray icon

Turn on "Show a device switcher icon in the tray" to get a second tray icon with two arrows. It only handles outputs, not microphones. Left-click it to switch to the next output; the setting under the checkbox picks which ones it cycles through: your starred outputs, all of them, or a custom list you tick. If none of the starred or ticked outputs is connected, it cycles through all of them. Right-click it for a list of every output; the current default is ticked, and clicking one makes it the default.

## Settings

| Setting | What it does |
| --- | --- |
| Shortcut to open | Click it, then press the key or key combination you want. |
| More shortcuts | Extra global shortcuts, none set by default. See below. |
| Open on top of other windows | On by default. Turned off, other windows can cover SAM and it stays open when you click elsewhere; the shortcut brings it forward again. |
| Start with Windows | Adds SAM to your user's startup programs (`HKCU\...\Run`). It starts hidden in the tray. |
| Where the panel opens | Bottom right, above the tray, or the center of the screen, on the monitor your mouse is on. Or "Where I left it": drag the panel by its header and it opens in that spot from then on. If that spot's monitor is gone, it opens bottom right. |
| Closing minimizes to tray | On by default: the X button and Alt+F4 hide the panel. Turn it off and they quit SAM. |
| Classic Windows volume icon | Shows the Windows speaker icon in the tray instead of the SAM logo. |
| Move the mouse when opened with the shortcut | Off by default. When you open the panel with the shortcut, the mouse moves onto it. Useful in games that hide or lock the cursor. Opening it from the tray never moves the mouse. Choose where it lands: the middle of the panel, the master volume bar, or the bar of the app you were using when you opened the panel. |
| Device switcher icon | Shows the second tray icon described above. |
| Classic Sound control panel | The gear on a device opens the old Sound window (Playback or Recording tab) instead of Windows Settings. The old window can't jump to one device, so you pick it there. |
| Hide profile buttons | Off by default. Hides A to E; the active profile and any app rules keep working. |
| App rules | Pick a program and a profile: type its name (for example game.exe), point at the name field to choose from the running apps, or click Pick to browse to the .exe. While that program runs, SAM switches to that profile. When it closes, the profile you had before comes back. If several rules match, the one highest in the list wins. |

### More shortcuts

"More shortcuts", next to the shortcut field, can set keys for:

- opening the panel on the Devices tab
- muting all sound, and master volume up or down
- muting the app in front, or turning it up or down
- muting and unmuting chosen apps together
- the next output, a specific output, muting the microphone, the next microphone, or a specific one
- the next profile, or profile A to E

Volume keys move 5% per press. "Next output" cycles the same devices as the switcher tray icon. A key that SAM takes no longer reaches games or other apps.

## How volumes are remembered

Settings and volumes are saved in `%APPDATA%\SAM\config.json`, per profile and keyed by executable name (`spotify.exe`), so every window and process of an app shares one volume. The selected profile and starred devices are saved too.

- The first time SAM sees an app, it saves that app's current volume.
- When an app starts playing audio again (after a restart, a reboot, or reopening the app), SAM applies the saved volume and keeps applying it for 8 seconds, because many apps and games reset their own volume while they load.
- Changes you make in SAM are saved. So are changes made elsewhere, such as in the Windows volume mixer.
- An app that a profile has never seen starts with the volume it had in the profile you came from.

Device volumes and the master volume are not saved by SAM, because Windows already remembers them.

If you used SAM when it was called Earshot, your settings in `%APPDATA%\Earshot` are copied over on first start, and the old startup entry is replaced with the new one.

## Known limits

- Games running in exclusive fullscreen don't let any other window draw on top of them. Borderless or windowed fullscreen works, and so does the "fullscreen" mode of most modern DirectX 12/Vulkan games, which Windows runs as borderless. If the panel doesn't appear over a game, switch that game to borderless.
- Switching the default device uses the same undocumented Windows interface that other audio switchers use. A future Windows update could break it; SAM shows a message if a switch fails.
- Launching SAM a second time does nothing while it's already running. Use the shortcut or the tray icon instead.

Problems are logged to `%APPDATA%\SAM\sam.log`.

## Building

Requires Rust (stable, MSVC toolchain) on Windows.

```powershell
cargo build --release
```

The executable is `target\release\sam.exe`, a single file. `install.ps1` copies it to `%LOCALAPPDATA%\Programs\SAM` and starts it. If you don't use the script, put the exe somewhere permanent before you turn on "Start with Windows", because the startup entry points to wherever the exe is at that moment.

If the project folder has a very long path and linking fails with `LNK1104`, build into a shorter folder:

```powershell
$env:CARGO_TARGET_DIR = "C:\temp\sam-target"; cargo build --release
```

Tests: `cargo test`.

## Code layout

- `src/audio.rs`: background thread that owns all Windows Core Audio objects, lists sessions and devices, restores saved volumes (`reconcile` holds the rules), and switches profiles for app rules.
- `src/devices.rs`: lists output and input devices, sets the default device, enables and disables devices, switches microphone enhancements, runs the speaker and mic tests, and opens Windows sound settings.
- `src/app.rs`: the egui panel, settings, global shortcut, and both tray icons.
- `src/shortcuts.rs` and `src/app/shortcut_screen.rs`: what the extra shortcuts do, and the screen that records them.
- `src/win.rs`: Win32 helpers for placing and focusing the window, app names and icons, and autostart.
- `src/config.rs`: settings file and profiles.
- `src/spatial.rs`: reads and sets the spatial sound format of an output device.
- `assets/sam.ico`, `assets/tray.ico` and `assets/switch.ico`: the app icon, its larger tray variant, and the device switcher icon, embedded in the exe by `build.rs`. `assets/make-icon.ps1` redraws them (`-Tray` and `-Switch` for the tray ones).
