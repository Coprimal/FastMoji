# FastMoji for Linux

## What works where

| | X11 | Wayland |
| --- | --- | --- |
| `::smile`, `::smile:`, emoticons, arrows | yes | no |
| Hotkey (`Super+;`) | yes | bind `fastmoji --pick` yourself |
| Picker opens at the caret | yes, if the app reports it | the compositor places it |
| Insert into the app | yes | with `wtype` on Sway, Hyprland and other wlroots compositors; otherwise copied, paste it |
| Tray icon | yes | yes |

Wayland does not let apps watch the keyboard or type into others, by design. To check your session: `echo $XDG_SESSION_TYPE`. Many desktops offer an "X11" or "Xorg" session on the login screen.

**On Wayland**, add a keyboard shortcut for `fastmoji --pick`:

- GNOME: Settings → Keyboard → View and Customize Shortcuts → Custom Shortcuts
- KDE: System Settings → Keyboard → Shortcuts → Add New → Command
- Sway: `bindsym $mod+semicolon exec fastmoji --pick`

## Install

Releases after 1.0.2 have a build for x86-64, for Ubuntu 24.04, Debian 13 or other systems with glibc 2.39 or later. Download `FastMoji-<version>-linux-x86_64.tar.gz` from [Releases](https://github.com/Coprimal/FastMoji/releases/latest), then:

```sh
sudo apt install libgtk-3-0t64 libatspi2.0-0t64 fonts-noto-color-emoji   # most desktops have them
mkdir -p ~/.local && tar -xzf FastMoji-*-linux-x86_64.tar.gz -C ~/.local --strip-components=1
~/.local/bin/fastmoji
```

To update, quit FastMoji and do the same with the new file. To remove it, delete `bin/fastmoji`, `share/doc/fastmoji`, `share/applications/dev.coprimal.FastMoji.desktop` and `share/icons/hicolor/256x256/apps/dev.coprimal.FastMoji.png` from `~/.local`.

## Build and install from source

Debian 13, Ubuntu 24.04 or later:

```sh
sudo apt install build-essential pkg-config libgtk-3-dev libatspi2.0-dev fonts-noto-color-emoji
```

Fedora:

```sh
sudo dnf install gcc pkgconf gtk3-devel at-spi2-core-devel google-noto-color-emoji-fonts
```

Arch:

```sh
sudo pacman -S base-devel gtk3 at-spi2-core noto-fonts-emoji
```

You also need Rust 1.85 or later, from your distribution or [rustup.rs](https://rustup.rs). Then, from `ports/`:

```sh
cargo run --release -p fastmoji-linux   # try it
linux/install.sh                        # install into ~/.local (--uninstall removes it)
```

## Use

- **Inline**: type `::smile` in any text field, then Enter or Tab. `::smile:` inserts at once.
- **Hotkey**: `Super+;` opens the picker at the caret.
- **Tray**: click the icon, search, and press Enter to copy.

Starting FastMoji again opens Settings. `fastmoji --help` lists the commands (`--pick`, `--settings`, `--pause`, `--resume`, `--quit`).

No special permissions are needed: do not run it as root or join the `input` group. FastMoji sees your keys to find the trigger; it keeps no record of them and never uses the network.

Settings are in `~/.config/fastmoji/settings.json`, the usage counts behind Frequently Used in `~/.local/share/fastmoji/history.json`.

## Limits

- **Password fields** are skipped when the app reports them through the accessibility service (AT-SPI, package `at-spi2-core`). GTK apps do. Some Qt, Chromium and Electron apps report nothing until accessibility is turned on (`QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1`, `--force-renderer-accessibility`). There FastMoji cannot tell a password field and opens at the mouse pointer. Password prompts in a terminal are not detected, either: add apps where this matters to Settings → Ignored.
- **X11 shows typed text before it is replaced.** The closing `:` appears for a moment and is then deleted with the rest.
- **Input methods.** With an IBus or Fcitx input method such as Telex or Pinyin active, inline typing is paused. Use the hotkey.
- **Hotkey taken.** If another program already uses `Super+;`, choose another in Settings → Triggers.
- **GNOME** shows tray icons only with the [AppIndicator extension](https://extensions.gnome.org/extension/615/appindicator-support/).
- **Pasting** is not possible in xterm, urxvt and st, so FastMoji always types there.
- **XWayland.** On Wayland, FastMoji uses the Wayland mode even for X11 apps.
- **Fonts.** Only emoji that your fonts can draw are listed.

## Test

```sh
cargo test -p fastmoji-core -p fastmoji-linux

sudo apt install xvfb xdotool openbox xclip dbus at-spi2-core python3-gi gir1.2-gtk-3.0
cargo build -p fastmoji-linux && python3 linux/tests/x11_smoke.py
```

The second test types into a real GTK window on a virtual X server, away from your desktop and settings. `FASTMOJI_SCREENSHOTS=dir` saves pictures.
