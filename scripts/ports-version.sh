#!/usr/bin/env bash
#
# ports-version.sh — Print the version of the Windows and Linux ports, after checking that
# ports/Cargo.toml, ports/Cargo.lock and MARKETING_VERSION (the macOS app) all agree.
#
# Used by scripts/ship.sh and .github/workflows/ports.yml. scripts/bump-version.sh X.Y.Z sets all of them.
#
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

APP="$(sed -nE 's/^[[:space:]]*MARKETING_VERSION = ([0-9]+\.[0-9]+\.[0-9]+);.*/\1/p' \
  FastMoji.xcodeproj/project.pbxproj | sort -u)"
TOML="$(awk -F'"' '/^\[/{s=$0} s=="[workspace.package]" && /^version = /{print $2}' ports/Cargo.toml)"
LOCK="$(awk -F'"' '/^name = /{n=$2} /^version = / && n ~ /^fastmoji-/{print $2}' ports/Cargo.lock | sort -u)"

if [[ -z "$APP" || "$TOML" != "$APP" || "$LOCK" != "$APP" ]]; then
  echo "error: the versions differ; set them all with scripts/bump-version.sh X.Y.Z" >&2
  echo "  macOS app:" $APP >&2
  echo "  ports/Cargo.toml:" $TOML >&2
  echo "  ports/Cargo.lock:" $LOCK >&2
  exit 1
fi
printf '%s\n' "$APP"
