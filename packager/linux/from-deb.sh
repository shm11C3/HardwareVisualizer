#!/usr/bin/env bash
# Makes the AppImage and the package for pacman from the .deb, which holds the
# same files. tauri-bundler can make neither for this app: its AppImage puts GTK
# and WebKit inside, and the version the Windows installers need has no pacman.
#
# usage: from-deb.sh <deb> <URL that the release's files are downloaded from>

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
deb=$(realpath "$1")
download_url=$2
bundle=$(dirname "$(dirname "$deb")")
# The .deb has a tilde before the number of a prerelease, the names of the files a
# hyphen.
version=$(dpkg-deb --field "$deb" Version | tr '~' '-')

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

make_appimage() {
  # The build that tauri-bundler 2.10.6 uses, so the AppImage of 1.x too.
  local tool="$work/linuxdeploy"
  curl --proto '=https' -fsSL -o "$tool" \
    https://github.com/tauri-apps/binary-releases/releases/download/linuxdeploy-07333c6/linuxdeploy-x86_64.AppImage
  echo "36a2d7e274d12e1050d0e9ecfe11d339ed54720b2bec464c286d53f8b07f5c62  $tool" | sha256sum --check --quiet
  chmod +x "$tool"

  rm -rf "$bundle/appimage"
  mkdir -p "$bundle/appimage"
  dpkg-deb --extract "$deb" "$work/AppDir"
  # Only a system package can add a rule for polkit.
  rm -r "$work/AppDir/usr/share/polkit-1"
  LDAI_OUTPUT="$bundle/appimage/HardwareVisualizer_${version}_amd64.AppImage" \
    "$tool" --appimage-extract-and-run --appdir "$work/AppDir" --output appimage
}

make_pacman_package() {
  local archive="HardwareVisualizer_${version}_x86_64.tar.gz"
  rm -rf "$bundle/pacman"
  mkdir -p "$bundle/pacman"
  dpkg-deb --extract "$deb" "$work/data"
  tar --create --gzip --file "$bundle/pacman/$archive" \
    --owner 0 --group 0 --numeric-owner --directory "$work" data
  # pacman does not allow a hyphen in a version, and takes letters right after a
  # number for older than the number alone.
  sed \
    -e "s|@PKGVER@|${version/-/pre}|" \
    -e "s|@SOURCE@|$download_url/$archive|" \
    -e "s|@SHA512@|$(sha512sum "$bundle/pacman/$archive" | cut -d ' ' -f 1)|" \
    "$here/PKGBUILD.in" >"$bundle/pacman/PKGBUILD"
}

make_appimage
make_pacman_package
find "$bundle/appimage" "$bundle/pacman" -type f
