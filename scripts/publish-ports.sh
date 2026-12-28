#!/usr/bin/env bash
#
# publish-ports.sh — Wait until GitHub Actions has attached the Windows and Linux builds to a release.
#
# Publishing the GitHub Release starts .github/workflows/ports.yml, which builds both ports from the
# tag and uploads them. This script builds nothing: it follows that run and checks the result. If the
# run failed or never started, it starts a new one for the same tag.
#
# Re-runnable: when the release already has both files it does nothing. scripts/ship.sh runs it as its
# last step; if it fails, the macOS release is already out, so fix the cause and re-run only this.
#
# Prereqs: gh CLI authenticated with push rights on Coprimal/FastMoji; ports.yml on main.
#
# Usage:
#   scripts/publish-ports.sh 1.2.3
#
set -euo pipefail

GH_REPO="Coprimal/FastMoji"
WORKFLOW="ports.yml"
POLL_SECONDS="${POLL_SECONDS:-10}"

VERSION="${1:-}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "usage: scripts/publish-ports.sh X.Y.Z" >&2; exit 1; }
TAG="v$VERSION"

# Prints the expected files that the release lacks.
missing() {
  local assets name
  assets="$(gh release view "$TAG" --repo "$GH_REPO" --json assets --jq '.assets[].name')" || return 1
  for name in "FastMoji-$VERSION-windows-x64.zip" "FastMoji-$VERSION-linux-x86_64.tar.gz"; do
    grep -qxF "$name" <<<"$assets" || echo "$name"
  done
}

# Prints "<id> <conclusion>" of the newest run for this tag (see run-name in ports.yml), or nothing.
latest_run() {
  gh run list --repo "$GH_REPO" --workflow "$WORKFLOW" --limit 50 --json databaseId,displayTitle,conclusion \
    --jq "[.[] | select(.displayTitle == \"Ports $TAG\")][0] | select(. != null) | \"\(.databaseId) \(.conclusion)\""
}

# Waits for a run other than $1 and prints it. A new run takes a few seconds to be listed.
wait_for_run() {
  local run
  for _ in 1 2 3 4 5 6 7 8 9; do
    run="$(latest_run)" || return 1
    if [[ -n "$run" && "${run%% *}" != "$1" ]]; then echo "$run"; return 0; fi
    sleep "$POLL_SECONDS"
  done
}

LEFT="$(missing)" || { echo "error: no GitHub Release $TAG in $GH_REPO" >&2; exit 1; }
if [[ -z "$LEFT" ]]; then
  echo "Windows and Linux builds are already on $TAG."
  exit 0
fi

RUN="$(wait_for_run "")"
CONCLUSION="${RUN#* }"
if [[ -z "$RUN" || -n "$CONCLUSION" ]]; then
  # Never started, or finished without leaving the files there.
  echo "==> Starting $WORKFLOW for $TAG"
  gh workflow run "$WORKFLOW" --repo "$GH_REPO" --ref main -f "tag=$TAG"
  RUN="$(wait_for_run "${RUN%% *}")"
  [[ -n "$RUN" ]] || { echo "error: the new $WORKFLOW run did not show up" >&2; exit 1; }
fi
RUN_ID="${RUN%% *}"

echo "==> Waiting for https://github.com/$GH_REPO/actions/runs/$RUN_ID"
gh run watch "$RUN_ID" --repo "$GH_REPO" --interval 15 --exit-status >/dev/null \
  || { echo "error: the run failed: gh run view $RUN_ID --repo $GH_REPO --log-failed" >&2; exit 1; }

LEFT="$(missing)"
[[ -z "$LEFT" ]] || { echo "error: the run passed but $TAG still lacks:" $LEFT >&2; exit 1; }
echo "Done. Windows and Linux builds are on https://github.com/$GH_REPO/releases/tag/$TAG"
