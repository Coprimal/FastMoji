# FastMoji for Windows and Linux

The macOS app lives in [`../FastMoji`](../FastMoji) and is not affected by anything here. These are native ports in Rust that share its emoji, symbol and kaomoji lists and follow its behavior.

- **[Windows](windows/README.md)**: Windows 10 and 11
- **[Linux](linux/README.md)**: X11 with everything, Wayland with a picker only

## Layout

| Path | What |
| --- | --- |
| `core` | Everything that is not tied to a system: search, trigger and emoticon detection, settings, history, the decision for each key, and the layout of the picker. Unit-tested. Embeds `../FastMoji/Resources/*.json`. |
| `linux` | GTK 3, X11 (RECORD, XTEST, key grabs), AT-SPI, StatusNotifierItem |
| `windows` | Win32: low-level hooks, `SendInput`, UI Automation, Direct2D |

`core` is a port of `FastMoji/Core`: when you change a rule there, change it here, too. `Engine::key` gets each key press and answers with what to do (`Effect`), and `View::draw` says what the picker looks like, so the two apps only read keys, type and paint.

## Build and test

Needs Rust 1.85 or later. From this directory:

```sh
cargo test -p fastmoji-core                      # any system
cargo build --release -p fastmoji-linux          # Linux
cargo build --release -p fastmoji-windows        # Windows
```

The packages to install first, the end-to-end tests and cross-compiling are in each port's README. A plain `cargo build` or `cargo test` covers `core` and `linux`.

## Compared with macOS

Works on both, except as noted for Wayland: inline `::` trigger with search, `::alias:`, hotkey picker, tray icon, multilingual accent-free search, symbols and kaomoji, Frequently Used, custom aliases, skin tones, emoticon and arrow conversion with undo, insert/copy/both per trigger, typing or pasting, ignored apps, pause, launch at login.

Not ported:

- **Ignored websites.** There is no dependable way to ask browsers for the current address. Ignore the whole browser instead.
- **Update checks.** Neither port uses the network. Get new versions by hand.
- **Secure Input indicator.** It is a macOS feature. Password fields are still skipped where the app reports them.
- **Welcome window.** Settings opens on the first start instead, with a test field.
- **Moving settings between systems.** Each port has its own settings file.

## Releases

The ports have the version of the macOS app and ship with it. Publishing a GitHub Release starts [`ports.yml`](../.github/workflows/ports.yml), which builds both and attaches a `.zip` for Windows and a `.tar.gz` for Linux. There are no installers, and the files are not signed.
