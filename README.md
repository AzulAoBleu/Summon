# Summon

A tiny Windows tray app that gives any program a global hotkey. Press the key and the app **launches even if it isn't running** (or jumps to its window if it is) — like Ctrl+T on a Chromebook, but for anything.

Written in Rust with plain Win32 UI (no web runtime), per-user MSI installer, no admin rights needed.

## What it does

- Lives in the system tray, starts with Windows, listens for your hotkeys.
- **Right-click the tray icon → Open settings** for the full window (left-click also opens it).
- Finds apps for you: Start Menu programs, Microsoft Store apps, any folder of `.exe` files, or add one by hand (an `.exe`, a script, a website URL).
- Per app: hotkey, launch arguments, run as administrator, preload minimized at login, and what to do if it's already running (focus / focus-then-minimize / always open a new window).
- Sounds for success, hotkey conflict and failure. Built-in tones are synthesized (nothing to license); you can pick your own `.wav` globally and per app (turn on "Use custom sounds for this app").
- Toast notifications, import/export of your whole setup as JSON, "Pause hotkeys" in the tray menu.

Settings live in `%APPDATA%\Summon\config.json`.

## Getting the installer (no tools needed on your PC)

1. Create a new GitHub repository and push this folder to it.
2. Open the **Actions** tab → **Build MSI** → wait for it to finish (a few minutes).
3. Download the `Summon-msi` artifact, unzip it, and run `Summon-0.1.0.msi`.

Pushing a tag like `v0.1.0` also attaches the MSI to a GitHub Release.

The MSI isn't code-signed, so Windows SmartScreen may say "unknown publisher" — choose *More info → Run anyway*.

## Building locally instead

Install [Rust](https://rustup.rs) (MSVC toolchain) and run `cargo build --release`; the exe is `target\release\summon.exe` and runs on its own. To make the MSI yourself: `dotnet tool install --global wix --version 5.0.2`, then from the repo root:

```powershell
wix build wix/main.wxs -arch x64 -d Version=0.1.0 -d Root=$PWD -d BinDir=target/release -o Summon.msi
```

`cargo test` runs the unit tests (config, hotkey labels, sound generation, scanner parsing).

## Tips and limits

- **Pick hotkeys with Ctrl/Alt/Shift.** Summon uses Windows' standard `RegisterHotKey`. If another program already owns a combo, Summon tells you (conflict sound + notification). Win-key combos are mostly reserved by Windows and often can't be recorded.
- A hotkey can't be "Ctrl+T only on the empty desktop" — it's global. Ctrl+T would also steal it from your browser, so use something like Ctrl+Alt+T.
- "Already running" detection matches the app's process name, taken from the target file. Apps whose shortcut points at a launcher (e.g. Discord's `Update.exe`) won't match, so fill in **Match process** (e.g. `Discord.exe`).
- Store apps and URLs are simply re-opened; Windows brings an already-open Store app forward itself, and "focus-then-minimize" doesn't apply to them.
- Admin-elevated windows can't be focused by a normal-privilege Summon.
- Preloaded apps start minimized only if they honor the request; some ignore it.
- Custom sounds must be `.wav`. Summon copies them into its config folder.

## Layout

```
src/main.rs      entry point, single-instance check
src/ui.rs        tray, settings window, hotkey registration (native-windows-gui)
src/launcher.rs  focus-or-launch
src/scanner.rs   Start Menu / Store / folder scanning
src/sounds.rs    synthesized tones, custom wav, per-app -> global -> built-in
src/config.rs    settings model + JSON
src/hotkey.rs    hotkey type + labels
wix/main.wxs     per-user MSI (Start Menu shortcut + login startup)
```
