#!/usr/bin/env bash
# Starts the old version, which updates itself, and waits for the new one to start.
# linux.sh appimage|rpm
set -euo pipefail
cd "$(dirname "$0")/.."
logs=$HOME/.local/share/HardwareVisualizer/logs
if [[ $1 == rpm ]]; then
  if command -v dnf; then
    dnf install -qy old/*.rpm xorg-x11-server-Xvfb xorg-x11-xauth dbus-daemon polkit mesa-vulkan-drivers procps-ng
  else
    zypper --non-interactive --quiet refresh
    zypper --non-interactive install --allow-unsigned-rpm old/*.rpm || [[ $? =~ ^10[2367]$ ]]
    zypper --non-interactive install xvfb-run dbus-1 dbus-1-daemon polkit pkexec libvulkan_lvp procps dejavu-fonts || [[ $? =~ ^10[2367]$ ]]
  fi
  mkdir -p /run/dbus
  dbus-daemon --system --fork
  "$(ls /usr/lib/polkit-1/polkitd /usr/libexec/polkit-1/polkitd 2>/dev/null | head -1)" --no-debug &
  app=hardware-visualizer
  state() { rpm -q hardware-visualizer; }
else
  cp old/*.AppImage /tmp/app.AppImage
  chmod +x /tmp/app.AppImage
  app=/tmp/app.AppImage
  state() { sha256sum "$app"; }
fi
sleep 2
before=$(state)
dbus-run-session -- xvfb-run -a -s "-screen 0 1400x950x24" bash -c "$app & sleep 300" >app.log 2>&1 &
for _ in $(seq 140); do
  sleep 2
  grep -rqs "starting.*$NEW" "$logs" && break
done
sleep 10
ps aux | grep -i [h]ardware || true
grep -rhs "starting\|update" "$logs" || true
tail -5 app.log
echo "$before -> $(state)"
[[ "$before" != "$(state)" ]]
grep -rqs "starting.*$NEW" "$logs"
pgrep -fi 'hardware-visualizer|app.AppImage'
echo UPDATED
