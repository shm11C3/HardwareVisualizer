#!/usr/bin/env bash
# Checks what macOS reads from the bundle: its identity, which has to be that of
# 1.x, and its languages.
#
# usage: check-app.sh <HardwareVisualizer.app>

set -euo pipefail

app=$1
repository=$(cd "$(dirname "$0")/../.." && pwd)

expect() {
  if [[ "$2" != "$3" ]]; then
    echo "$1 is '$2', expected '$3'" >&2
    exit 1
  fi
  echo "$1: $2"
}

value() {
  plutil -extract "$1" "$2" -o - "$app/Contents/Info.plist"
}

expect CFBundleIdentifier "$(value CFBundleIdentifier raw)" HardwareVisualizer
expect CFBundleExecutable "$(value CFBundleExecutable raw)" hardware-visualizer
expect LSMinimumSystemVersion "$(value LSMinimumSystemVersion raw)" 12.0

# Without this list macOS shows the menu items that it adds itself in English.
languages=$(cd "$repository/hardviz/gpui/lang" && find . -mindepth 1 -maxdepth 1 -type d | sed 's|^\./||' | sort | paste -sd , -)
listed=$(value CFBundleLocalizations json | tr -d '[]" \n' | tr , '\n' | sort | paste -sd , -)
expect CFBundleLocalizations "$listed" "$languages"

test -x "$app/Contents/MacOS/hardware-visualizer"
test -s "$app/Contents/Resources/THIRD_PARTY_NOTICES.md"
