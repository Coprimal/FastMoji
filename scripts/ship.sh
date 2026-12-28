#!/usr/bin/env bash
#
# ship.sh — End-to-end release: build → sign → notarize → GitHub Release → appcast
#           → Homebrew cask, all on this Mac, then wait for GitHub Actions to add the
#           Windows and Linux builds to the release.
#
# Run this AFTER the version-bump commit (project.pbxproj, ports/Cargo.*, CHANGELOG.md) is pushed to main.
# It chains the three release scripts, scripts/publish-cask.sh and scripts/publish-ports.sh in sequence
# with no interactive prompts.
#
# Prereqs (one-time):
#   - "Developer ID Application" cert in the login Keychain
#   - notarytool credential profile (default "fastmoji-notary")
#   - Sparkle EdDSA key (generate_keys --account FastMoji) + SUPublicEDKey in Info.plist
#   - gh CLI authenticated
#   - push rights on the Homebrew tap Coprimal/homebrew-tap (TAP_REPO), for scripts/publish-cask.sh
#
# Usage:
#   scripts/ship.sh
#
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# Tracked files only: untracked files are ignored.
if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
  echo "error: commit or discard changes to tracked files before building a release" >&2
  exit 1
fi
release_sha="$(git rev-parse HEAD)"

# Version from the committed project.pbxproj (tree is clean, so HEAD == working copy).
VERSION="$(git show HEAD:FastMoji.xcodeproj/project.pbxproj \
  | sed -nE 's/^[[:space:]]*MARKETING_VERSION = ([0-9]+\.[0-9]+\.[0-9]+);.*/\1/p' \
  | sort -u)"
[[ -n "$VERSION" ]] || { echo "error: no MARKETING_VERSION found in project.pbxproj" >&2; exit 1; }
[[ "$(printf '%s\n' "$VERSION" | wc -l | tr -d ' ')" == "1" ]] \
  || { echo "error: MARKETING_VERSION differs between configurations in project.pbxproj" >&2; exit 1; }

# The Windows and Linux builds of this tag must carry the same version (the workflow refuses otherwise).
scripts/ports-version.sh >/dev/null
[[ -f .github/workflows/ports.yml ]] \
  || { echo "error: .github/workflows/ports.yml is missing: the release would have no Windows and Linux builds" >&2; exit 1; }

# Refuse before building: a re-run must never overwrite release/export/ or spend a notarization.
TAG="v$VERSION"
if git rev-parse -q --verify "refs/tags/$TAG" >/dev/null \
   || git ls-remote --exit-code --tags origin "refs/tags/$TAG" >/dev/null 2>&1; then
  echo "error: tag $TAG already exists; resume with /cf-ship (Resume)" >&2
  exit 1
fi

# The last step (publish-cask.sh) commits to the tap: check push rights now, not after the release is public.
TAP_REPO="${TAP_REPO:-Coprimal/homebrew-tap}"
export TAP_REPO
[[ "$(gh api "repos/$TAP_REPO" --jq .permissions.push 2>/dev/null)" == "true" ]] \
  || { echo "error: gh has no push rights on the Homebrew tap $TAP_REPO (set TAP_REPO, or use an account that can push)." >&2; exit 1; }

ZIP="release/export/FastMoji-$VERSION.zip"

echo "========================================"
echo "  Shipping FastMoji v$VERSION"
echo "========================================"
echo

# Step 1 — Build, sign, notarize, DMG (Keychain prompt → Always Allow)
echo "==> Step 1/5: build + notarize"
scripts/build-and-notarize.sh

if [[ "$(git rev-parse HEAD)" != "$release_sha" || -n "$(git status --porcelain --untracked-files=no)" ]]; then
  echo "error: source changed during build; release was not published" >&2
  exit 1
fi

# Step 2 — Tag + GitHub Release (zip + DMG uploaded). Publishing it starts .github/workflows/ports.yml.
echo "==> Step 2/5: tag + GitHub Release"
scripts/publish-release.sh --yes "$ZIP"

# Step 3 — Generate + commit + push the appcast
echo "==> Step 3/5: appcast"
scripts/publish-appcast.sh "$ZIP"

# Step 4 — Homebrew cask in the tap (re-runnable on its own if it fails)
echo "==> Step 4/5: Homebrew cask"
# Same repo as publish-release.sh (it hard-codes Coprimal/FastMoji), whatever GH_REPO the shell has.
GH_REPO=Coprimal/FastMoji scripts/publish-cask.sh "$VERSION" \
  || { echo "error: the release and appcast are out, but the cask was not updated." >&2
       echo "       fix the cause, then run: GH_REPO=Coprimal/FastMoji scripts/publish-cask.sh $VERSION" >&2
       echo "       then: scripts/publish-ports.sh $VERSION" >&2; exit 1; }

# Step 5 — Windows and Linux builds, made by GitHub Actions (re-runnable on its own if it fails)
echo "==> Step 5/5: Windows and Linux builds"
scripts/publish-ports.sh "$VERSION" \
  || { echo "error: the macOS release is out, but the Windows and Linux builds are not on it." >&2
       echo "       fix the cause, then run: scripts/publish-ports.sh $VERSION" >&2; exit 1; }

echo
echo "========================================"
echo "  FastMoji v$VERSION shipped!"
echo "  GitHub : https://github.com/Coprimal/FastMoji/releases/tag/v$VERSION"
echo "  Appcast: https://fastmoji.coprimal.dev/appcast.xml (live in ~1 min)"
echo "  Brew   : brew install --cask coprimal/tap/fastmoji"
echo "========================================"
