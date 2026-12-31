#!/bin/sh
# Install the latest HardwareVisualizer release on Linux.
#
#   curl -fsSL https://hardviz.com/install.sh | sh
#
# The script downloads the release package for this distribution from
# GitHub Releases, checks it against the release's SHA256SUMS.txt, and hands
# it to the distribution's package manager. On Arch Linux, makepkg builds the
# package from the release's PKGBUILD. Other distributions get the AppImage in
# ~/.local/bin.
#
# This file is attached to every release with a build provenance attestation:
#   gh attestation verify install.sh -R shm11C3/HardwareVisualizer
#
# Everything runs from main() on the last line, so a truncated download
# executes nothing.

set -eu

REPO="shm11C3/HardwareVisualizer"
RELEASES="https://github.com/${REPO}/releases"
REMOVE_APPIMAGE="rm ~/.local/bin/hardware-visualizer ${XDG_DATA_HOME:-~/.local/share}/applications/hardware-visualizer.desktop"

say() {
  printf '%s\n' "$*"
}

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

fetch() {
  if command -v curl >/dev/null 2>&1; then
    curl --proto '=https' --tlsv1.2 -fsSL -o "$2" "$1"
  elif command -v wget >/dev/null 2>&1; then
    wget --https-only -q -O "$2" "$1"
  else
    die "curl or wget is required"
  fi
}

# Prints deb, rpm-dnf, rpm-zypper, pacman or appimage.
detect_package_kind() {
  [ -r /etc/os-release ] || {
    echo appimage
    return
  }
  # shellcheck disable=SC1091
  ids=$(. /etc/os-release && printf '%s %s' "${ID:-}" "${ID_LIKE:-}")
  for id in $ids; do
    case "$id" in
      debian | ubuntu)
        echo deb
        return
        ;;
      fedora | rhel | centos)
        echo rpm-dnf
        return
        ;;
      opensuse* | suse | sles)
        echo rpm-zypper
        return
        ;;
      steamos)
        # Arch-based, but its root file system is read-only.
        echo appimage
        return
        ;;
      arch)
        echo pacman
        return
        ;;
    esac
  done
  echo appimage
}

as_root() {
  if [ "$(id -u)" -eq 0 ]; then
    "$@"
  elif command -v sudo >/dev/null 2>&1; then
    sudo "$@"
  elif command -v doas >/dev/null 2>&1; then
    doas "$@"
  else
    die "installing a system package needs root; install sudo or run this as root"
  fi
}

verify_checksum() {
  dir=$1
  asset=$2
  line=$(grep "  ${asset}\$" "${dir}/SHA256SUMS.txt") ||
    die "SHA256SUMS.txt does not list ${asset}"
  (cd "$dir" && printf '%s\n' "$line" | sha256sum -c - >/dev/null) ||
    die "checksum mismatch for ${asset}; nothing was installed"
  say "Verified ${asset} against SHA256SUMS.txt"
}

install_appimage() {
  appimage=$1
  bin_dir="${HOME}/.local/bin"
  apps_dir="${XDG_DATA_HOME:-${HOME}/.local/share}/applications"
  target="${bin_dir}/hardware-visualizer"

  mkdir -p "$bin_dir" "$apps_dir"
  install -m 755 "$appimage" "$target"
  # Desktop Entry Exec value: quote the path, backslash-escape \ " ` $ inside
  # the quotes, double every backslash for the string escape, and write % as %%.
  exec_path=$(printf '%s' "$target" | sed -e 's/[\\"`$]/\\&/g' -e 's/\\/\\\\/g' -e 's/%/%%/g')
  cat >"${apps_dir}/hardware-visualizer.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=HardwareVisualizer
Comment=Hardware monitor with local history
Exec="${exec_path}"
Icon=utilities-system-monitor
Categories=Utility;
Terminal=false
EOF
  say "Installed ${target}"

  if ! { ldconfig -p 2>/dev/null || /sbin/ldconfig -p 2>/dev/null; } | grep -q 'libfuse\.so\.2'; then
    say ""
    say "The AppImage needs FUSE 2 (libfuse.so.2), which was not found."
    say "Install it with your package manager, for example on Arch Linux:"
    say "  sudo pacman -S fuse2"
  fi

  case ":${PATH}:" in
    *":${bin_dir}:"*) ;;
    *)
      say ""
      say "${bin_dir} is not on your PATH. Add it to start the app with 'hardware-visualizer'."
      ;;
  esac
}

# makepkg checks the archive again, against the PKGBUILD's sha512sums, then
# installs the dependencies and the package with sudo.
install_pacman() {
  dir=$1
  command -v fakeroot >/dev/null 2>&1 ||
    as_root pacman -S --needed --noconfirm fakeroot ||
    die "could not install fakeroot, which makepkg needs; update the system with 'sudo pacman -Syu' and try again"
  (cd "$dir" && makepkg --syncdeps --install --force --noconfirm) ||
    die "makepkg failed; if a download was not found, update the system with 'sudo pacman -Syu' and try again"

  # Releases up to v1.13.2 installed the AppImage on Arch Linux.
  if [ -e "${HOME}/.local/bin/hardware-visualizer" ]; then
    say ""
    say "An AppImage from an earlier install is still in ~/.local/bin and may start instead. Remove it with:"
    say "  ${REMOVE_APPIMAGE}"
  fi
}

main() {
  [ "$(uname -s)" = Linux ] || die "this installer supports Linux only; see ${RELEASES}/latest"
  [ "$(uname -m)" = x86_64 ] || die "Linux packages are published for x86_64 only"
  command -v sha256sum >/dev/null 2>&1 || die "sha256sum is required"

  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  trap 'exit 1' INT TERM
  # apt reads local packages as its unprivileged _apt user.
  chmod 755 "$tmp"

  # Not from latest.json: releases of 2.x carry that of the last 1.x (ADR 0025).
  fetch "${RELEASES}/latest/download/SHA256SUMS.txt" "${tmp}/SHA256SUMS.txt"
  version=$(sed -n 's/^.*  HardwareVisualizer_\(.*\)_amd64\.deb$/\1/p' "${tmp}/SHA256SUMS.txt")
  [ -n "$version" ] || die "could not read the latest version from SHA256SUMS.txt"

  kind=$(detect_package_kind)
  if [ "$kind" = pacman ] && [ "$(id -u)" -eq 0 ]; then
    die "makepkg does not run as root; run this script as a normal user"
  fi
  case "$kind" in
    deb) asset="HardwareVisualizer_${version}_amd64.deb" ;;
    rpm-*) asset="HardwareVisualizer-${version}-1.x86_64.rpm" ;;
    pacman) asset="HardwareVisualizer_${version}_x86_64.tar.gz" ;;
    appimage) asset="HardwareVisualizer_${version}_amd64.AppImage" ;;
  esac

  say "Installing HardwareVisualizer ${version} (${asset})"
  base="${RELEASES}/download/v${version}"
  fetch "${base}/${asset}" "${tmp}/${asset}"
  verify_checksum "$tmp" "$asset"
  if [ "$kind" = pacman ]; then
    fetch "${base}/PKGBUILD" "${tmp}/PKGBUILD"
    verify_checksum "$tmp" PKGBUILD
  fi

  # apt and dnf resolve the package's dependencies and recommendations.
  # The rpm is not GPG-signed; it was checked against SHA256SUMS.txt above,
  # so zypper is told to accept it.
  update="The app updates itself."
  case "$kind" in
    deb)
      say "Running: apt-get update && apt-get install ${asset} (as root)"
      as_root apt-get update -qq
      as_root env DEBIAN_FRONTEND=noninteractive apt-get install -y "${tmp}/${asset}"
      remove="sudo apt-get remove hardware-visualizer"
      ;;
    rpm-dnf)
      say "Running: dnf install ${asset} (as root)"
      as_root dnf install -y "${tmp}/${asset}"
      remove="sudo dnf remove hardware-visualizer"
      ;;
    rpm-zypper)
      say "Running: zypper install ${asset} (as root)"
      # zypper installs and then has a remark: a restart is due (102, 103), a
      # repository could not be reached (106), or a script of a package failed (107).
      as_root zypper --non-interactive install --allow-unsigned-rpm "${tmp}/${asset}" ||
        case $? in
          102 | 103 | 106 | 107) ;;
          *) die "zypper could not install ${asset}" ;;
        esac
      remove="sudo zypper remove hardware-visualizer"
      ;;
    pacman)
      say "Running: makepkg --syncdeps --install (uses sudo to install)"
      install_pacman "$tmp"
      update="To update, run this script again."
      remove="sudo pacman -Rs hardware-visualizer-bin"
      ;;
    appimage)
      install_appimage "${tmp}/${asset}"
      remove=$REMOVE_APPIMAGE
      ;;
  esac

  say ""
  say "HardwareVisualizer ${version} is installed. Start it from the application menu or run 'hardware-visualizer'."
  say "${update} To uninstall: ${remove}"
}

main "$@"
