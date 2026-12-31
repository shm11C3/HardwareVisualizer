#!/usr/bin/env bash
# Installs the package for this distribution over 1.x and over an earlier prerelease,
# starts the app and removes it again. An AppImage in the folder is started as well. It
# changes the system, so run it only in a container that is thrown away afterwards, as
# root:
#
#   docker run --rm -v "$PWD":/work:ro -w /work fedora:latest \
#     packager/linux/check-package.sh <folder of the new packages> \
#     [<folder of 1.x> [<folder of the prerelease>]]

set -euo pipefail

if [[ ! -e /.dockerenv && "${THROWAWAY_SYSTEM:-}" != yes ]]; then
  echo "This installs and removes HardwareVisualizer. Run it in a container." >&2
  exit 1
fi

new=$(realpath "$1")
old=${2:+$(realpath "$2")}
earlier=${3:+$(realpath "$3")}
resources=/usr/lib/HardwareVisualizer
# shellcheck source=/dev/null
. /etc/os-release
family="$ID ${ID_LIKE:-}"

# The tools that draw without a screen are installed after the check of the
# libraries, because they bring some of the same ones.
case "$family" in
  *debian*)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -q
    install_package() { apt-get install -qy --no-install-recommends "$1"/*.deb; }
    install_screen() { apt-get install -qy --no-install-recommends xvfb xauth dbus mesa-vulkan-drivers; }
    installed() { dpkg-query --show --showformat '${Version}\n' hardware-visualizer; }
    remove_package() { apt-get purge -qy hardware-visualizer; }
    ;;
  *fedora*)
    install_package() { dnf install -qy --setopt=install_weak_deps=False "$1"/*.rpm; }
    install_screen() { dnf install -qy xorg-x11-server-Xvfb xorg-x11-xauth dbus-daemon mesa-vulkan-drivers; }
    installed() { rpm -q --queryformat '%{VERSION}\n' hardware-visualizer; }
    remove_package() { dnf remove -qy hardware-visualizer; }
    ;;
  *arch*)
    pacman -Syu --noconfirm --needed base-devel
    install_package() {
      local folder
      folder=$(mktemp -d)
      # makepkg takes a source that is already there instead of downloading it.
      cp "$1"/PKGBUILD "$1"/*.tar.gz "$folder"
      useradd --system packager 2>/dev/null || true
      chown -R packager "$folder"
      (cd "$folder" && runuser -u packager -- makepkg --nodeps)
      pacman -U --noconfirm "$folder"/*.pkg.tar.zst
    }
    install_screen() { pacman -S --noconfirm --needed xorg-server-xvfb xorg-xauth vulkan-swrast; }
    installed() { pacman -Q hardware-visualizer-bin | cut -d ' ' -f 2 | cut -d - -f 1; }
    remove_package() { pacman -Rns --noconfirm hardware-visualizer-bin; }
    ;;
  *)
    echo "no package for $family" >&2
    exit 1
    ;;
esac

if [[ -n "$old" ]]; then
  install_package "$old"
  before=$(installed)
fi
# pacman installs an older version as well.
if [[ -n "$earlier" && "$family" != *arch* ]]; then
  install_package "$earlier"
  echo "installed: ${before:-nothing} -> $(installed)"
  before=$(installed)
fi
install_package "$new"
after=$(installed)
echo "installed: ${before:-nothing} -> $after"
# More than one version would be one per line.
[[ "$(wc -l <<<"$after")" == 1 && "$after" != "${before:-}" ]]

app=$(command -v hardware-visualizer)
if ldd "$app" | grep "not found"; then
  echo "the package does not name every library" >&2
  exit 1
fi
libraries=$(ldconfig -p)
for library in libvulkan.so.1 libEGL.so.1; do
  if ! grep -qF "$library" <<<"$libraries"; then
    echo "$library is missing, which GPUI opens while it runs" >&2
    exit 1
  fi
done
test -s "$resources/THIRD_PARTY_NOTICES.md"
test -s /usr/share/applications/HardwareVisualizer.desktop
test -s /usr/share/polkit-1/actions/com.HardwareVisualizer.app.policy

install_screen
keeps_running() {
  local status=0
  timeout --kill-after 5 20 dbus-run-session -- xvfb-run -a -s "-screen 0 1400x950x24" \
    "$@" --demo || status=$?
  if [[ $status != 124 && $status != 137 ]]; then
    echo "$1 ended by itself with $status" >&2
    exit 1
  fi
}
keeps_running "$app"

remove_package
if [[ -e "$app" || -e "$resources" ]]; then
  echo "the package left files behind" >&2
  exit 1
fi

# It has most libraries inside and needs only what every desktop has.
for appimage in "$new"/*.AppImage; do
  [[ -e "$appimage" ]] || continue
  cp "$appimage" /tmp/app.AppImage
  chmod +x /tmp/app.AppImage
  keeps_running /tmp/app.AppImage --appimage-extract-and-run
done
echo "OK"
