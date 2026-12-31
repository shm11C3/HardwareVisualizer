#!/usr/bin/env bash
# Downloads the packages of the last 1.x that the new ones are installed over.
#
# usage: download-1x.sh <folder>

set -euo pipefail

version=1.14.0
url=https://github.com/shm11C3/HardwareVisualizer/releases/download/v$version

mkdir -p "$1"
cd "$1"
for file in \
  "HardwareVisualizer_${version}_x64_en-US.msi" \
  "HardwareVisualizer_${version}_x64-setup.exe" \
  "HardwareVisualizer_${version}_amd64.deb" \
  "HardwareVisualizer-${version}-1.x86_64.rpm" \
  "HardwareVisualizer_${version}_x86_64.tar.gz" \
  PKGBUILD SHA256SUMS.txt; do
  curl --proto '=https' -fsSL --retry 3 -O "$url/$file"
done
sha256sum --check --ignore-missing --strict SHA256SUMS.txt
