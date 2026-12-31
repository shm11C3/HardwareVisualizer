#!/usr/bin/env bash
# Installs the .dmg over v1.15.0 and looks at the signature and the history.
set -euo pipefail
mkdir -p old result unpacked
bundle=/Applications/HardwareVisualizer.app
curl -fsSL -o old/app.dmg https://github.com/shm11C3/HardwareVisualizer/releases/download/v1.15.0/HardwareVisualizer_1.15.0_aarch64.dmg
python3 -m venv venv
venv/bin/pip install --quiet duckdb==2.0.1

install_dmg() {
  local mount
  mount=$(mktemp -d)
  hdiutil attach -quiet -nobrowse -mountpoint "$mount" "$1"
  rm -rf "$bundle"
  ditto "$mount/HardwareVisualizer.app" "$bundle"
  hdiutil detach -quiet "$mount"
}
database() { find "$HOME/Library" -name hv-database.duckdb 2>/dev/null | head -1; }
minutes() { venv/bin/python -c "import duckdb, sys; print(duckdb.connect(sys.argv[1], read_only=True).execute('SELECT count(*) FROM DATA_ARCHIVE').fetchone()[0])" "$(database)"; }
run() {
  open "$bundle"
  sleep 150
  screencapture -x "result/$1.png" || true
  pgrep -f "$bundle/Contents/MacOS"
  osascript -e 'quit app "HardwareVisualizer"' || true
  sleep 5
  pkill -f "$bundle/Contents/MacOS" || true
  sleep 5
}

install_dmg old/app.dmg
run old
before=$(minutes)
[[ "$before" -gt 0 ]]

if compgen -G "new/*.dmg" >/dev/null; then
  install_dmg new/*.dmg
else
  tar -xzf new/*.app.tar.gz -C unpacked
  rm -rf "$bundle"
  ditto unpacked/*.app "$bundle"
fi
/usr/libexec/PlistBuddy -c "Print CFBundleShortVersionString" "$bundle/Contents/Info.plist"
if [[ -e new/SHA256SUMS.txt ]]; then
  # The same question that Gatekeeper asks for a downloaded app.
  xattr -w com.apple.quarantine "0081;00000000;Safari;" "$bundle"
  codesign --verify --deep --strict --verbose=2 "$bundle"
  codesign -dv --verbose=2 "$bundle" 2>&1 | grep -E "Authority|TeamIdentifier|flags"
  spctl --assess --type execute --verbose=4 "$bundle" 2>&1 | tee result/spctl.txt
  grep -q "Notarized Developer ID" result/spctl.txt
  # publish.yml does not wait for the notarization, so nothing is stapled.
  xcrun stapler validate "$bundle" || true
  xattr -dr com.apple.quarantine "$bundle"
  tar -xzf new/*.app.tar.gz -C unpacked
  codesign --verify --deep --strict unpacked/*.app
fi
run new
after=$(minutes)
echo "minutes of history: $before before, $after after"
[[ "$after" -gt "$before" ]]
ls -la "$(dirname "$(database)")"
ls "$(dirname "$(database)")" | grep before-upgrade
cp -R "$HOME/Library/Logs/HardwareVisualizer" result/logs || true
echo OK
