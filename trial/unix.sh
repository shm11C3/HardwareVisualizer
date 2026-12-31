#!/usr/bin/env bash
# The same as windows.ps1: unix.sh deb|rpm|appimage|app
set -uo pipefail
cd "$(dirname "$0")/.."
kind=$1
mkdir -p result
failures=0
check() { # <name> <detail> <command>...
  local name=$1 detail=$2
  shift 2
  if "$@"; then echo "PASS  $name  $detail"; else echo "FAIL  $name  $detail"; failures=$((failures + 1)); fi
}
wait_for() { # <seconds> <command>...
  local end=$((SECONDS + $1))
  shift
  while ((SECONDS < end)); do "$@" && return 0; sleep 2; done
  return 1
}
root() { if [[ $(id -u) == 0 ]]; then "$@"; else sudo "$@"; fi; }
python=${PYTHON:-python3}
bundle=/Applications/HardwareVisualizer.app
case $kind in
app)
  data="$HOME/Library/Application Support/HardwareVisualizer"
  logs="$HOME/Library/Logs/HardwareVisualizer"
  app=$bundle/Contents/MacOS/hardware-visualizer
  install() { rm -rf "$bundle" unpacked; mkdir unpacked; tar -xzf "$1"/*aarch64.app.tar.gz -C unpacked 2>/dev/null || tar -xzf "$1"/*.app.tar.gz -C unpacked; ditto unpacked/*.app "$bundle"; }
  state() { /usr/libexec/PlistBuddy -c "Print CFBundleShortVersionString" "$bundle/Contents/Info.plist"; shasum "$app"; }
  screen() { screencapture -x "result/$1.png"; }
  ;;
*)
  data="$HOME/.config/HardwareVisualizer"
  logs="$HOME/.local/share/HardwareVisualizer/logs"
  app=hardware-visualizer
  screen() { import -window root "result/$1.png"; }
  export WEBKIT_DISABLE_DMABUF_RENDERER=1 LANG=C.UTF-8 DISPLAY=:77
  ;;
esac
case $kind in
deb)
  # The updater of 1.x runs dpkg.
  install() { if [[ $1 == old ]]; then root apt-get install -qy ./old/*.deb >/dev/null; else root dpkg -i "$1"/*.deb; fi; }
  state() { dpkg-query -W hardware-visualizer; }
  ;;
rpm)
  install() { if [[ $1 == old ]]; then rpm -i --nodeps --nosignature old/*.rpm; else rpm -U --nodeps --nosignature "$1"/*.rpm; fi; }
  state() { rpm -q hardware-visualizer; }
  ;;
appimage)
  app=/tmp/app.AppImage
  install() { rm -f $app; cp "$1"/*.AppImage $app; chmod +x $app; }
  state() { sha256sum $app; }
  ;;
esac
running() { pgrep -f '(bin|MacOS)/hardware-visualizer' >/dev/null || pgrep -x hardware-visual >/dev/null; }
start() { nohup "$app" >>result/app.log 2>&1 & }
stop() { pkill -TERM -f 'hardware-visualizer|app\.AppImage'; sleep 8; pkill -KILL -f 'hardware-visualizer|app\.AppImage'; sleep 2; }
minutes() { $python trial/minutes.py "$1" || echo 0; }

node trial/serve.mjs release result/requests.txt &
server=$!
if [[ $kind != app ]]; then
  Xvfb :77 -screen 0 1400x950x24 >/dev/null 2>&1 &
  DBUS_SESSION_BUS_ADDRESS=$(dbus-daemon --session --fork --print-address)
  export DBUS_SESSION_BUS_ADDRESS
fi
sleep 2

install old
state
start
sleep 150
screen 1-old
stop
sqlite="$data/hv-database.db"
native="$data/hv-database.duckdb"
find "$HOME" -name 'hv-database*' 2>/dev/null
[[ $kind == app && $(minutes "$sqlite") == 0 ]] && $python trial/seed.py "$sqlite"
recorded=$(minutes "$sqlite")
check "1.10.1 recorded a SQLite history" "$recorded minutes" test "$recorded" -gt 0
check "there is no native database yet" "" test ! -e "$native"

install bridge
state
start
sleep 8
screen 2-asks
wait_for 150 test -e "$data/hv-database.authority.json"
sleep 30
screen 2-converted
check "2.x is not offered before the conversion" "$(cat result/requests.txt)" test ! -s result/requests.txt
check "the SQLite file is still there" "" test -e "$sqlite"
stop
ls -la "$data"
converted=$(minutes "$native")
check "the conversion kept the history" "$recorded minutes before, $converted after" test "$converted" -ge "$recorded" -a "$converted" -gt 0

before=$(state)
start
for i in 1 2 3 4 5 6; do sleep 6; screen "3-update-$i"; done
updated() { grep -rqs "starting.*$NEW" "$logs"; }
wait_for 240 updated
check "2.x starts by itself after the update" "" updated
if [[ $kind == app ]] && ! running; then
  echo "--- 2.x does not run"
  ls -la ~/Library/Logs/DiagnosticReports /tmp/*_si.sock "$logs"
  for report in ~/Library/Logs/DiagnosticReports/hardware-visualizer*; do cp "$report" result/; done
  codesign --verify --verbose=2 "$bundle"; codesign -dv "$bundle"; xattr -lr "$bundle" | head; file "$app"
  log show --last 6m --style compact --predicate 'eventMessage CONTAINS[c] "hardware-visualizer" OR eventMessage CONTAINS[c] "HardwareVisualizer"' >result/system.log 2>&1
  echo "--- open"; open -n -g "$bundle"; echo "code $?"; sleep 15; running && echo "runs after open"; screen 5-open
  pkill -f MacOS/hardware-visualizer; sleep 5
  echo "--- directly"; "$app" >result/direct.log 2>&1 & sleep 15; running && echo "runs directly"; screen 6-direct; cat result/direct.log | tail -20
  ls -la ~/Library/Logs/DiagnosticReports "$logs"
  for report in ~/Library/Logs/DiagnosticReports/hardware-visualizer*; do cp "$report" result/; done
fi
check "the package was replaced" "$before -> $(state)" test "$before" != "$(state)"
sleep 140
screen 4-new
check "the app runs" "" running
ps ax -o pid,ppid,command | grep -iE 'hardware-visualizer|app\.AppImage' | grep -v grep
stop
now=$(minutes "$native")
check "2.x keeps the history and adds to it" "$converted minutes before, $now after" test "$now" -gt "$converted"
ls -la "$data"
cat result/requests.txt
grep -rhsE 'starting|update|install|convert' "$logs" | tail -60
cp -R "$logs" result/logs
tail -20 result/app.log
kill $server
if ((failures)); then echo "$failures checks failed"; exit 1; fi
echo ALL PASSED
