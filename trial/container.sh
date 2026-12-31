#!/usr/bin/env bash
# Prepares a Fedora or openSUSE container and runs unix.sh rpm in it.
set -euo pipefail
cd "$(dirname "$0")/.."
if command -v dnf; then
  dnf install -qy xorg-x11-server-Xvfb dbus-x11 dbus-daemon polkit mesa-vulkan-drivers procps-ng ImageMagick nodejs python3-pip findutils \
    webkit2gtk4.1 gtk3 libayatana-appindicator-gtk3 dmidecode dejavu-sans-fonts
else
  ok() { "$@" || [[ $? =~ ^10[2367]$ ]]; }
  ok zypper --non-interactive --quiet refresh
  ok zypper --non-interactive install xorg-x11-server-Xvfb dbus-1 dbus-1-daemon dbus-1-x11 polkit pkexec libvulkan_lvp procps ImageMagick nodejs-default python3-pip findutils \
    libwebkit2gtk-4_1-0 libgtk-3-0 libayatana-appindicator3-1 dmidecode dejavu-fonts
fi
python3 -m pip install --quiet --break-system-packages duckdb==2.0.1
mkdir -p /run/dbus
dbus-daemon --system --fork
"$(ls /usr/lib/polkit-1/polkitd /usr/libexec/polkit-1/polkitd 2>/dev/null | head -1)" --no-debug >/dev/null 2>&1 &
sleep 2
trial/unix.sh rpm
