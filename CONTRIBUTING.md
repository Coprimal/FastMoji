# Contributing to FastMoji

Thanks for helping out! This guide covers building, signing, and the project layout.

## Requirements

- macOS 14 or later
- Xcode 16 or later (the project uses synced folders, `objectVersion = 77`)

## Build and run

Open `FastMoji.xcodeproj` in Xcode and press `⌘R`.

From the command line:

```bash
xcodebuild -project FastMoji.xcodeproj -scheme FastMoji -configuration Debug build
xcodebuild test -project FastMoji.xcodeproj -scheme FastMoji -destination 'platform=macOS'
```

Don't pass `-derivedDataPath`: without it, the CLI and Xcode share the same DerivedData, so neither rebuilds from scratch.

## Signing

Both Debug and Release are signed with "Developer ID Application" (team `86H6CNLN4C`, Manual style) and use the same bundle ID `com.dinhanhthi.FastMoji`. They therefore have an identical designated requirement, so the Xcode `⌘R` build and the copy in `/Applications` share one Accessibility grant. Check it with:

```bash
codesign -d -r- <path/to/FastMoji.app>
```

Only one instance runs at a time: a new launch quits the old one.

If you don't have that certificate, set your own team and signing identity locally in Xcode. Don't commit that change.

To reset the Accessibility permission while debugging:

```bash
tccutil reset Accessibility com.dinhanhthi.FastMoji
```

## Regenerating emoji data

The emoji data comes from [emojibase-data](https://github.com/milesj/emojibase) (MIT), whose labels, keywords and CLDR shortcodes come from [Unicode CLDR](https://cldr.unicode.org) (Unicode License v3). From the repo root:

```bash
scripts/regenerate-emoji-data.sh
```

It rewrites `FastMoji/Resources/emoji.json`, `FastMoji/Resources/symbols.json` and `FastMoji/Resources/EMOJI_LICENSE.txt` (see "Symbols and kaomoji" below). Review the diff and commit it yourself.

- **Pinned:** the emojibase-data 18.0.0 npm tarball, checked against its SHA-256. To update, change the version and hash at the top of the script (and `MAX_EMOJI_VERSION` once macOS ships newer emoji).
- **Untrusted download:** the tarball goes into a fresh `mktemp -d` directory, removed on exit. Nothing from it is executed: it is only extracted with `tar` and read with `jq`.
- **Rows:** English label, tags, github and CLDR shortcodes, plus Vietnamese, French and Spanish keywords and shortcodes. Components, regional indicators and emoji newer than 17.0 are left out (1914 rows for 18.0.0). Each alias belongs to exactly one emoji, by priority github > en > vi > fr > es.
- **Check:** before writing, the script checks that every glyph and alias of the previous `emoji.json` (git `HEAD`, else the file on disk) still resolves to the same glyph. It aborts otherwise, so saved history and old aliases keep working.
- **`--slurpfile`:** pass the data files to `jq` with `--slurpfile` (the value arrives wrapped in an array, `$x[0]`). `--argjson "$(cat file)"` overflows the shell's argument limit with these files.

### Symbols and kaomoji

The same script also writes `FastMoji/Resources/symbols.json` and checks `FastMoji/Resources/kaomoji.json`.

- **Symbol source:** `scripts/data/symbols.json` is FastMoji's own hand-written list (MIT): `emoji` (the symbol), `description` (English name), `category` (one of `Keyboard`, `Arrows`, `Currency`, `Math`, `Typography`, `Checkboxes`), `aliases` and English `tags`. Edit this file, not the generated one.
- **CLDR keywords:** the script pins the cldr-annotations-full 48.2.0 npm tarball (SHA-256 `28576e51225deb51e3ddd734b0f824a0079682cb5d8c27faa9f68149317a14d1`, Unicode License v3, credited in `EMOJI_LICENSE.txt`). It extracts only the vi, fr and es `annotations.json` files and adds their keywords and names to each symbol's `keywords`. Same rules as emojibase: `mktemp -d`, hash checked before extracting, read only with `jq`.
- **Drop rule:** a symbol whose scalars, ignoring U+FE0F, equal an emoji glyph is left out of `symbols.json` (for example `©` vs `©️`, `↔` vs `↔️`, `☑` vs `☑️`), so every glyph belongs to one kind. The script prints the dropped glyphs; such symbols stay reachable through their emoji entry.
- **Kaomoji:** `kaomoji.json` is hand-written and original to FastMoji (MIT); don't copy entries from other projects. Each row has `emoji` (the kaomoji), `description`, `category`, `aliases` and `tags`. A kaomoji is one line of at most 30 UTF-16 units with no control characters. The script only validates this file and never rewrites it.
- **Aliases:** lowercase query characters only (`a-z`, `0-9`, `_`, `-`, `+`), and unique across `emoji.json`, `symbols.json` and `kaomoji.json`. When a name is taken by an emoji, pick another one (`euro_sign`, `tick`). Guillemets are not allowed anywhere in these files.
- **Check:** the script aborts before writing anything when a symbol or kaomoji row breaks one of these rules.

## Project layout

- `FastMoji/Core`: pure logic (search, frecency, trigger detector, settings), unit-tested
- `FastMoji/System`: AppKit / CoreGraphics layer (event tap, caret locator, inserter, panel, permission)
- `FastMoji/UI`: SwiftUI views
- `ports`: the Windows and Linux apps, in Rust (see [ports/README.md](ports/README.md)); `ports/core` follows the rules in `FastMoji/Core`
- `FastMojiTests`: tests (Swift Testing)

## Releasing

The macOS app is built, notarized and published locally, on a Mac, with Sparkle for in-app updates (`scripts/ship.sh`). Publishing the GitHub Release starts `.github/workflows/ports.yml`, which builds the Windows and Linux ports from the same tag and attaches them.

- **Version:** `scripts/bump-version.sh X.Y.Z` sets it for the macOS app and the ports; `scripts/ports-version.sh` checks that they agree.
- **Retry:** if the macOS release is out but the other builds are missing, run `scripts/publish-ports.sh X.Y.Z`.
- **Try the workflow:** a pull request that touches `ports`, or `gh workflow run ports.yml --ref <branch>`, only builds. The files are on the run's page.

## Update feed

- **Feed:** since 1.0.2, `SUFeedURL` is `https://fastmoji.coprimal.dev/appcast.xml`, served by GitHub Pages through `.github/workflows/pages.yml` (Settings > Pages > Source = "GitHub Actions", custom domain `fastmoji.coprimal.dev` with Enforce HTTPS) and a Cloudflare CNAME `fastmoji` → `coprimal.github.io` (DNS only). Its source is the root `appcast.xml` on `main`.
- **Old builds:** the repo moved from `dinhanhthi/FastMoji` to `Coprimal/FastMoji` in 2026-11. Builds <= 1.0.1 read `https://dinhanhthi.github.io/FastMoji/appcast.xml`, which GitHub no longer serves or redirects, so the user site `dinhanhthi/dinhanhthi.github.io` serves a mirror of the feed at `FastMoji/appcast.xml`. `scripts/publish-appcast.sh` updates it on every release through `scripts/sync-feed-mirror.sh`; never edit it by hand. If only that step failed, rerun `scripts/sync-feed-mirror.sh appcast.xml`.
- **Never:** delete the mirror repo or give its site a custom domain, move or rename the root `appcast.xml`, change the Pages source, remove the custom domain, or create or fork a repo named `dinhanhthi/FastMoji` (it would take over the old path and break GitHub's redirects to `Coprimal/FastMoji`).
- **Feed check:** `curl -sI https://fastmoji.coprimal.dev/appcast.xml` shows HTTP 200 without `location`, and both `curl -s https://fastmoji.coprimal.dev/appcast.xml | cmp - appcast.xml` and `curl -sL https://dinhanhthi.github.io/FastMoji/appcast.xml | cmp - appcast.xml` print nothing.

## Commits

Use one-line conventional commits, for example `feat: add paste insertion` or `fix(inline): close on app switch`.

## Issues and pull requests

For bigger changes, open an [issue](https://github.com/Coprimal/FastMoji/issues) first to discuss the idea. Keep pull requests focused on one change.
