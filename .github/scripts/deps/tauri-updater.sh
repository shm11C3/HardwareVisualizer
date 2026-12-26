#!/usr/bin/env bash
set -euo pipefail

echo "[1/4] sanity check"
command -v npm >/dev/null
command -v cargo >/dev/null
command -v cargo-upgrade >/dev/null || { echo "cargo-edit (cargo upgrade) not found. Run: cargo install cargo-edit"; exit 1; }
command -v node >/dev/null || { echo "node not found"; exit 1; }

test -f package.json || { echo "package.json not found. Run from repo root."; exit 1; }
test -d hardviz/app || { echo "hardviz/app not found."; exit 1; }

echo "[2/4] update npm packages (@tauri-apps/*)"

# =========================================================
# npm update for @tauri-apps/* packages
# =========================================================
OUTDATED_JSON="$(npm outdated --json 2>/dev/null | sed -n '/^{/,/^}/p' || true)"
if [ -n "${OUTDATED_JSON}" ] && [ "${OUTDATED_JSON}" != "null" ]; then
  # @tauri-apps/cli stays pinned in package.json. The Windows installers are
  # built with an older CLI, because the release's code signing refuses the
  # NSIS plugin that CLI 2.13 bundles (.github/actions/setup-windows-tauri-cli).
  # Both versions must accept the shared config, so update the CLI by hand.
  mapfile -t PKGS < <(echo "$OUTDATED_JSON" | node -e 'let s="";process.stdin.on("data",c=>s+=c);process.stdin.on("end",()=>{for(const k of Object.keys(JSON.parse(s)))console.log(k)})' | grep '^@tauri-apps/' | grep -vx '@tauri-apps/cli' || true)

  if [ ${#PKGS[@]} -gt 0 ]; then
    npm install "${PKGS[@]/%/@latest}"
  else
    echo "no @tauri-apps/* updates"
  fi
else
  echo "no npm outdated info"
fi

# =========================================================
# cargo update for tauri packages
# =========================================================
echo "[3/4] update cargo deps (Cargo.toml + Cargo.lock)"
pushd hardviz/app >/dev/null

cargo upgrade -p tauri -p tauri-build || true

# Update tauri-plugin-*
mapfile -t PLUGINS < <(grep -oE 'tauri-plugin-[a-zA-Z0-9_-]+' Cargo.toml | sort -u || true)
if [ ${#PLUGINS[@]} -gt 0 ]; then
  for p in "${PLUGINS[@]}"; do
    cargo upgrade -p "$p" || true
  done
fi

# Update lockfile entries to latest compatible versions
TAURI_UPDATE_ARGS=(-p tauri -p tauri-build)
for p in "${PLUGINS[@]}"; do
  TAURI_UPDATE_ARGS+=(-p "$p")
done
cargo update "${TAURI_UPDATE_ARGS[@]}" || true

# Update lock file
popd >/dev/null

echo "[4/4] Done updating dependencies"
