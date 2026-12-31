#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
bundle=/Applications/HardwareVisualizer.app
mkdir -p unpacked
tar -xzf old/*.app.tar.gz -C unpacked
cp -R unpacked/*.app "$bundle"
version() { /usr/libexec/PlistBuddy -c "Print CFBundleShortVersionString" -c "Print CFBundleVersion" "$bundle/Contents/Info.plist" | tr '\n' ' '; }
before=$(version)$(shasum "$bundle/Contents/MacOS/hardware-visualizer")
"$bundle/Contents/MacOS/hardware-visualizer" >app.log 2>&1 &
logs="$HOME/Library/Logs/HardwareVisualizer"
for _ in $(seq 60); do
  sleep 2
  grep -rqs "starting.*$NEW" "$logs" && break
done
sleep 5
screencapture -x screen.png || true
ps aux | grep -i [h]ardware-vis || true
grep -rhs "starting\|update" "$logs" || true
after=$(version)$(shasum "$bundle/Contents/MacOS/hardware-visualizer")
echo "$before -> $after"
ls -la /Applications | grep -i hard
[[ "$before" != "$after" ]]
grep -rqs "starting.*$NEW" "$logs"
pgrep -f "$bundle/Contents/MacOS"
echo UPDATED
