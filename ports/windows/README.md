# FastMoji for Windows

For Windows 10 (version 1703 or later) and 11, 64-bit. So far the app has been tried only under Wine, not in daily use on Windows: please [report](https://github.com/Coprimal/FastMoji/issues) what you find.

## Install

Releases after 1.0.2 have a build: download `FastMoji-<version>-windows-x64.zip` from [Releases](https://github.com/Coprimal/FastMoji/releases/latest), unzip it, put `fastmoji.exe` where you like and start it. There is no installer. It is not signed, so SmartScreen may warn: choose More info → Run anyway.

## Build

On Windows, install [Rust](https://rustup.rs) 1.85 or later with the Visual Studio Build Tools ("Desktop development with C++", which includes the Windows SDK). Then, from `ports\`:

```bat
cargo build --release -p fastmoji-windows
target\release\fastmoji.exe
```

From Linux:

```sh
sudo apt install gcc-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu
cargo build --release -p fastmoji-windows --target x86_64-pc-windows-gnu
```

## Use

- **Inline**: type `::smile` in any text field, then Enter or Tab. `::smile:` inserts at once.
- **Hotkey**: `Ctrl+;` opens the picker at the caret. (`Win+;` belongs to Windows' own emoji panel.)
- **Tray**: click the icon, search, and press Enter to copy. Windows may hide the icon behind the `^` arrow.

Starting FastMoji again opens Settings. Commands: `fastmoji --pick`, `--settings`, `--pause`, `--resume`, `--quit`, and `--background` to start without a window.

It needs no administrator rights. FastMoji sees your keys to find the trigger; it keeps no record of them and never uses the network. A keyboard hook is also what malware uses, so an antivirus may ask about it.

Settings and usage counts are in `%APPDATA%\FastMoji`. "Launch at login" adds a `FastMoji` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`; turn it off before you delete the program.

## Limits

- **Programs run as administrator** (and the lock screen and UAC prompts) are out of reach, unless FastMoji runs as administrator, too.
- **`Ctrl+;` is taken in some apps**, e.g. it inserts the date in Excel. Change it in Settings → Triggers or ignore the app.
- **Input methods.** Inline typing is paused with a Chinese, Japanese, Korean or Vietnamese keyboard selected, even while it types plain letters. UniKey, EVKey and similar tools work on the English keyboard and rewrite what you type, which may end an inline search. Use the hotkey.
- **Password fields** are skipped when the app reports them (Win32 or UI Automation). Password prompts in a terminal are not detected: ignore those apps if it matters.
- **Flags** appear as two letters: Windows' emoji font has none. They insert correctly.
- **Undo of a conversion** relies on Backspace removing a whole emoji. Old-style text boxes may leave half of one like ❤️ behind.
- **Store apps** may be listed as `ApplicationFrameHost.exe`, so ignoring one ignores others.
- **Caret position.** If an app does not report its caret, the picker opens at the mouse pointer.

## Test

```sh
cargo test -p fastmoji-core
```

On Linux, an end-to-end test types into a real Win32 window under Wine, on a virtual X server:

```sh
sudo apt install wine64 gcc-mingw-w64-x86-64 xvfb xdotool openbox
cargo build -p fastmoji-windows --target x86_64-pc-windows-gnu
python3 windows/tests/wine_smoke.py
```

Wine has no Segoe UI Emoji, so emoji look like boxes there. To check by hand on Windows: Notepad, a browser, Office, Windows Terminal, a password field, two screens with different scaling, dark mode, and the tray icon after restarting Explorer.
