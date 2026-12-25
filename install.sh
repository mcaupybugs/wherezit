#!/bin/bash
# Installs Wherezit on a Mac. The app downloads its models when it first opens.
set -euo pipefail

RELEASE="${WHEREZIT_RELEASE:-https://github.com/mcaupybugs/wherezit/releases/latest/download}"
APPS="${WHEREZIT_APPS:-/Applications}"
FILE=wherezit-macos-arm64.tar.gz

fail() { echo "Wherezit: $1" >&2; exit 1; }

main() {
  [ "$(uname -s)" = Darwin ] || fail "only runs on a Mac."
  [ "$(sw_vers -productVersion | cut -d. -f1)" -ge 15 ] || fail "needs macOS 15 or later."
  [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] || fail "needs a Mac with an Apple chip (M1 or later)."
  [ -w "$APPS" ] || fail "no permission to write to $APPS. Use an administrator account."

  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  echo "Downloading Wherezit"
  curl -fL --progress-bar -o "$work/$FILE" "$RELEASE/$FILE" || fail "could not download the app."
  curl -fsSL -o "$work/sums" "$RELEASE/SHA256SUMS" || fail "could not download the checksums."
  [ "$(shasum -a 256 "$work/$FILE" | cut -d' ' -f1)" = "$(awk -v file="$FILE" '$2 == file { print $1 }' "$work/sums")" ] ||
    fail "the app was damaged on the way. Run this again."
  tar -xzf "$work/$FILE" -C "$work"
  codesign --verify --deep --strict "$work/Wherezit.app" || fail "the app is damaged."

  pkill -f "$APPS/Wherezit.app/Contents/MacOS/" 2>/dev/null || true
  if [ -d "$APPS/Wherezit.app" ] && [ "$APPS" = /Applications ]; then
    # macOS ties these permissions to one exact build. Clear Wherezit's old ones so it can ask again.
    for permission in Accessibility ScreenCapture; do
      tccutil reset "$permission" com.mcaupybugs.wherezit >/dev/null 2>&1 || true
    done
  fi
  rm -rf "$APPS/Wherezit.app"
  mv "$work/Wherezit.app" "$APPS/Wherezit.app"
  sleep 1
  [ -n "${WHEREZIT_NO_OPEN:-}" ] || open "$APPS/Wherezit.app"
  echo
  echo "Installed. Wherezit opens and walks you through the setup."
}

main "$@"
