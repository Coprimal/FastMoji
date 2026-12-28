<p align="center">
  <img src="assets/only_object.png" width="128" alt="FastMoji logo">
</p>

<h1 align="center">FastMoji</h1>

<p align="center">A simple, fast way to insert emoji anywhere on macOS, Windows and Linux.</p>

<p align="center">
  <a href="https://github.com/Coprimal/FastMoji/releases/latest"><img src="https://img.shields.io/badge/Download-macOS%2014%2B-black?style=for-the-badge&logo=apple" alt="Download for macOS"></a>
  <a href="#windows-and-linux"><img src="https://img.shields.io/badge/Windows-10%20%26%2011-0078D4?style=for-the-badge" alt="Windows 10 and 11"></a>
  <a href="#windows-and-linux"><img src="https://img.shields.io/badge/Linux-X11%20%26%20Wayland-FCC624?style=for-the-badge&logo=linux&logoColor=black" alt="Linux, X11 and Wayland"></a>
  <a href="CONTRIBUTING.md"><img src="https://img.shields.io/badge/Contributing-guide-blue?style=for-the-badge" alt="Contributing"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-green?style=for-the-badge" alt="License"></a>
</p>

## How to use

This is the macOS app; [Windows and Linux](#windows-and-linux) work the same way with another hotkey.

- **Inline**: type `::` followed by a search term (e.g. `::smile`) in any text field, then press Enter or Tab to replace it with the emoji. Type the full alias with a closing colon (e.g. `::smile:`) to insert it instantly.
- **Hotkey**: press `⌘;` to open the picker at the caret, search, and press Enter to insert.
- **Menubar**: click the menubar icon, search, and press Enter to copy the emoji.

In Cocoa apps, `⌘;` replaces the "Check Document Now" shortcut (Edit → Spelling and Grammar). You can change it in Settings → Triggers.

## Features

- Fuzzy search by name, alias and tag
- Instant insert with `::alias:`
- Custom aliases for your own text, e.g. `¯\_(ツ)_/¯` for `shrug`; add or edit them in Settings → Aliases
- Symbols (macOS keys `⌘` `⌥` `⇧` `⌃`, arrows, currency, math, typography) and kaomoji, with segmented Emoji / Symbols / Kaomoji tabs and a category bar that underlines the current section
- Turn Emoji, Symbols or Kaomoji off in Settings → General → Content to hide them from the pickers, search and `::alias:` (custom aliases always work)
- Search in English, Vietnamese, French and Spanish; accents are optional (e.g. `::cuoi`)
- Emoji up to Unicode 17, showing only those your macOS can display
- "Frequently Used" section when the search is empty
- Default skin tone for people and hand emoji (Settings → General)
- Insert, copy, or both, chosen per trigger
- Customizable inline trigger and hotkey
- Insert by typing or by pasting
- Optional emoticon conversion, e.g. `:)` → 🙂 as you type it, `:D` → 😃 after a space or punctuation; Backspace right after undoes it (off by default, Settings → Triggers)
- Optional text arrows and symbols, e.g. `->` → →, `<=>` → ⇔, `>=` → ≥, `<=` → ≤, `--` → — (em dash, after a space or punctuation); Backspace right after undoes it (off by default, Settings → Triggers; it also changes code)
- Ignore FastMoji in chosen apps (inline trigger, hotkey and conversions) and on chosen websites (inline trigger and conversions)
- Pause FastMoji for 1 hour from the menubar
- Password fields are skipped
- Secure Input indicator in the menubar icon and popover
- Welcome window with a test field (reopen it from Settings → General)
- Launch at login
- Hide the menubar icon (reopen FastMoji from Finder or Spotlight to get back to Settings)

## Permissions

FastMoji needs **Accessibility** access to read the caret position and type the emoji into the current app. Grant it from Settings (or in System Settings → Privacy & Security → Accessibility). FastMoji never records keystrokes.

While another app turns on Secure Input (password fields, Terminal's Secure Keyboard Entry), macOS hides keystrokes from FastMoji, so the typing triggers pause. The menubar icon and popover show when this happens.

The inline `::` trigger, emoticons and text arrows are paused while an input method such as Vietnamese Telex is active; use `⌘;` instead.

## Privacy

Everything stays on your Mac. The only network access is the update check (Sparkle). FastMoji never records keystrokes.

## Install

For Windows and Linux, see [below](#windows-and-linux). On macOS, download the `.dmg` from [Releases](https://github.com/Coprimal/FastMoji/releases/latest) and drag FastMoji to
`/Applications`, or install it with [Homebrew](https://brew.sh):

```sh
brew install --cask coprimal/tap/fastmoji
```

## Requirements

macOS 14 or later, Windows 10 or 11 (64-bit), or Linux (x86-64).

## Windows and Linux

Native ports with the same triggers, search and settings are in [`ports`](ports/README.md). Releases after 1.0.2 include them on the [Releases](https://github.com/Coprimal/FastMoji/releases/latest) page; you can also build them from source.

- **[Windows 10 and 11](ports/windows/README.md)**: unzip `FastMoji-<version>-windows-x64.zip` and start `fastmoji.exe`; the hotkey is `Ctrl+;`. It is not signed, so SmartScreen may warn. So far the app has been tried only under Wine, not in daily use on Windows.
- **[Linux](ports/linux/README.md)**: unpack `FastMoji-<version>-linux-x86_64.tar.gz` into `~/.local`; the hotkey is `Super+;`. Needs GTK 3 and Ubuntu 24.04, Debian 13 or later. X11 has every trigger; Wayland only has the picker, opened from the tray icon or a shortcut you set up.

Ignored websites and update checks are macOS only.

## Credits

Emoji data from [emojibase](https://github.com/milesj/emojibase) (MIT) and [Unicode CLDR](https://cldr.unicode.org) annotations (Unicode License v3), see [FastMoji/Resources/EMOJI_LICENSE.txt](FastMoji/Resources/EMOJI_LICENSE.txt). The symbol and kaomoji lists are FastMoji's own (symbol keywords in other languages come from CLDR).

To build from source, see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT © [Coprimal](https://coprimal.dev), see [LICENSE](LICENSE).

## More apps from Coprimal

[FlyPad](https://flypad.coprimal.dev) · [Histq](https://histq.coprimal.dev) · [Dblore](https://dblore.coprimal.dev) · [Dotlore](https://dotlore.coprimal.dev) · [EchoDiar](https://echodiar.coprimal.dev) · [PopGuy](https://popguy.coprimal.dev) · [Memlore](https://memlore.app) · [Xpense](https://xpense.coprimal.dev) · [LocalChat](https://localchat.coprimal.dev) · [Coding Friend](https://cf.coprimal.dev) · [face-grouper](https://github.com/Coprimal/face-grouper) · [CmdTab](https://github.com/Coprimal/CmdTab) · [SimpleMapper](https://github.com/Coprimal/SimpleMapper) · [OpenDisplay](https://github.com/Coprimal/OpenDisplay) · [SegDown](https://github.com/Coprimal/SegDown) · [Quick Clear](https://github.com/Coprimal/quick-clear-chrome)
