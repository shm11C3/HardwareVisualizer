#!/usr/bin/env bash
# The same as signed.ps1 on macOS: signed.sh app|dmg sqlite|native
set -uo pipefail
kind=$1 from=$2
mkdir -p result
failures=0
check() { # <name> <detail> <command>...
  local name=$1 detail=$2
  shift 2
  if "$@"; then echo "PASS  $name  $detail"; else echo "FAIL  $name  $detail"; failures=$((failures + 1)); fi
}
bundle=/Applications/HardwareVisualizer.app
data="$HOME/Library/Application Support/HardwareVisualizer"
sqlite="$data/hv-database.db" native="$data/hv-database.duckdb"
minutes() { python3 trial/minutes.py "$1" 2>/dev/null || echo 0; }
running() { pgrep -f MacOS/hardware-visualizer >/dev/null; }
stop() { pkill -TERM -f MacOS/hardware-visualizer; sleep 8; pkill -KILL -f MacOS/hardware-visualizer; sleep 2; }
screen() { screencapture -x "result/$1.png"; }
unpack() { rm -rf "$bundle" unpacked; mkdir unpacked; tar -xzf "$1" -C unpacked; ditto unpacked/*.app "$bundle"; }
if [[ $from == sqlite ]]; then
  unpack old/v1.10.1/*.app.tar.gz; open "$bundle"; sleep 60; stop
  [[ $(minutes "$sqlite") == 0 ]] && python3 trial/seed.py "$sqlite"
fi
unpack old/v1.14.0/*.app.tar.gz
open "$bundle"
if [[ $from == sqlite ]]; then sleep 40; else sleep 150; fi
screen 1-v1.14.0
stop
if [[ $from == sqlite ]]; then before=$(minutes "$sqlite"); else before=$(minutes "$native"); fi
check "v1.14.0 has a history ($from)" "$before minutes" test "$before" -gt 0

if [[ $kind == dmg ]]; then
  # As a browser marks a download, so Gatekeeper asks Apple for the notarization.
  xattr -w com.apple.quarantine "0083;$(printf %x "$(date +%s)");Safari;$(uuidgen)" new/*.dmg
  hdiutil attach -nobrowse -mountpoint /tmp/volume new/*.dmg >/dev/null
  rm -rf "$bundle"; ditto /tmp/volume/HardwareVisualizer.app "$bundle"; hdiutil detach /tmp/volume >/dev/null
else
  unpack new/*.app.tar.gz
fi
check "it is v1.15.0" "" test "$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$bundle/Contents/Info.plist")" = 1.15.0
check "the signature is whole" "" codesign --verify --deep --strict "$bundle"
spctl -a -vv "$bundle" 2>&1 | tee result/spctl.txt
check "Gatekeeper accepts it as notarized" "" grep -q "Notarized Developer ID" result/spctl.txt
open "$bundle"
sleep 20
screen 2-start
check "v1.15.0 runs" "" running
if [[ $from == sqlite ]]; then
  cat >/tmp/press.applescript <<'A'
tell application "System Events"
  tell (first process whose name is "hardware-visualizer" or name is "HardwareVisualizer")
    set frontmost to true
    repeat with one in (entire contents of window 1)
      try
        if role of one is "AXButton" and (name of one is "Convert Now" or description of one is "Convert Now") then
          click one
          return "pressed"
        end if
      end try
    end repeat
  end tell
end tell
error "no such button"
A
  pressed() { for _ in 1 2 3 4; do osascript /tmp/press.applescript && return 0; sleep 8; done; return 1; }
  check "the button \"Convert Now\" was pressed" "" pressed
  for _ in $(seq 60); do [[ -e "$data/hv-database.authority.json" ]] && break; sleep 2; done
  sleep 10
  screen 3-converted
  check "the conversion finished" "" test -e "$data/hv-database.authority.json"
  check "the SQLite file is still there" "" test -e "$sqlite"
fi
sleep 80
screen 4-later
check "v1.15.0 still runs" "" running
stop
after=$(minutes "$native")
check "the history is kept and goes on" "$before minutes before, $after after" test "$after" -gt "$before"
ls -la "$data"
cp -R "$HOME/Library/Logs/HardwareVisualizer" result/logs
if ((failures)); then echo "$failures checks failed"; exit 1; fi
echo ALL PASSED
# Checked with the pins in actions.lock.
