import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

function run(script, ...args) {
  const path = fileURLToPath(new URL(script, import.meta.url));
  return spawnSync(
    process.execPath,
    ["--experimental-strip-types", path, ...args],
    { encoding: "utf8" },
  );
}

test("a tag becomes a version that an MSI can have", () => {
  for (const [tag, version] of [
    ["v2.0.0", "2.0.0"],
    ["v2.0.0-alpha.1", "2.0.0-10001"],
    ["v2.1.3-beta.12", "2.1.3-20012"],
    ["v2.0.0-rc.0", "2.0.0-30000"],
  ]) {
    assert.equal(run("version.ts", tag).stdout.trim(), version);
  }
  for (const tag of ["", "2.0.0", "v1.15.0", "v2.0", "v2.0.0-dev.1"]) {
    assert.notEqual(run("version.ts", tag).status, 0, tag);
  }
});

const PACKAGES = {
  "packages-Windows/msi/HardwareVisualizer_2.0.0_x64_en-US.msi": true,
  "packages-Windows/nsis/HardwareVisualizer_2.0.0_x64-setup.exe": true,
  "packages-macOS/dmg/HardwareVisualizer_2.0.0_aarch64.dmg": false,
  "packages-macOS/macos/HardwareVisualizer.app.tar.gz": true,
  "packages-Linux/appimage/HardwareVisualizer_2.0.0_amd64.AppImage": true,
  "packages-Linux/deb/HardwareVisualizer_2.0.0_amd64.deb": true,
  "packages-Linux/rpm/HardwareVisualizer-2.0.0-1.x86_64.rpm": true,
  "packages-Linux/pacman/HardwareVisualizer_2.0.0_x86_64.tar.gz": false,
  "packages-Linux/pacman/PKGBUILD": false,
  "licenses/THIRD_PARTY_NOTICES.md": false,
};

/**
 * Runs the script on a release of small files that `change` can break. The .deb and the
 * RPM of a prerelease are built with a tilde.
 */
function collect(change = () => {}, version = "2.0.0") {
  const folder = mkdtempSync(join(tmpdir(), "release-files-"));
  try {
    const packages = join(folder, "packages");
    for (const [stable, signed] of Object.entries(PACKAGES)) {
      const inside = /deb$|rpm$/.test(stable)
        ? version.replace("-", "~")
        : version;
      const path = stable.replace("2.0.0", inside);
      mkdirSync(join(packages, path, ".."), { recursive: true });
      writeFileSync(join(packages, path), path);
      if (signed) writeFileSync(join(packages, `${path}.sig`), `of ${path}`);
    }
    change(packages);
    const release = join(folder, "release");
    const result = run("files.ts", packages, release, "v2.0.0", version);
    if (result.status !== 0) return { error: result.stderr };
    return {
      files: readdirSync(release).sort(),
      latest: JSON.parse(readFileSync(join(release, "latest-v2.json"), "utf8")),
    };
  } finally {
    rmSync(folder, { recursive: true });
  }
}

test("a release has every package and no signature file", () => {
  assert.deepEqual(collect().files, [
    "HardwareVisualizer-2.0.0-1.x86_64.rpm",
    "HardwareVisualizer_2.0.0_aarch64.app.tar.gz",
    "HardwareVisualizer_2.0.0_aarch64.dmg",
    "HardwareVisualizer_2.0.0_amd64.AppImage",
    "HardwareVisualizer_2.0.0_amd64.deb",
    "HardwareVisualizer_2.0.0_x64-setup.exe",
    "HardwareVisualizer_2.0.0_x64_en-US.msi",
    "HardwareVisualizer_2.0.0_x86_64.tar.gz",
    "PKGBUILD",
    "THIRD_PARTY_NOTICES.md",
    "install.sh",
    "latest-v2.json",
  ]);
});

test("the files of a prerelease have names that GitHub keeps", () => {
  const { files, latest } = collect(undefined, "2.0.0-10001");
  assert.ok(files.includes("HardwareVisualizer_2.0.0-10001_amd64.deb"));
  assert.ok(files.includes("HardwareVisualizer-2.0.0-10001-1.x86_64.rpm"));
  assert.ok(files.every((name) => !name.includes("~")));
  assert.match(
    latest.platforms["linux-x86_64-deb"].url,
    /_2\.0\.0-10001_amd64/,
  );
});

test("latest.json has what the updater of 1.x reads", () => {
  const { latest } = collect();
  assert.equal(latest.version, "2.0.0");
  // The places of v1.14.0 without the Mac with an Intel processor.
  assert.deepEqual(Object.keys(latest.platforms).sort(), [
    "darwin-aarch64",
    "darwin-aarch64-app",
    "linux-x86_64",
    "linux-x86_64-appimage",
    "linux-x86_64-deb",
    "linux-x86_64-rpm",
    "windows-x86_64",
    "windows-x86_64-msi",
    "windows-x86_64-nsis",
  ]);
  assert.deepEqual(latest.platforms["windows-x86_64"], {
    signature: "of packages-Windows/msi/HardwareVisualizer_2.0.0_x64_en-US.msi",
    url: "https://github.com/shm11C3/HardwareVisualizer/releases/download/v2.0.0/HardwareVisualizer_2.0.0_x64_en-US.msi",
  });
  assert.deepEqual(latest.platforms["darwin-aarch64"], {
    signature: "of packages-macOS/macos/HardwareVisualizer.app.tar.gz",
    url: "https://github.com/shm11C3/HardwareVisualizer/releases/download/v2.0.0/HardwareVisualizer_2.0.0_aarch64.app.tar.gz",
  });
});

test("a missing, unsigned or unknown file stops the release", () => {
  const msi = "packages-Windows/msi/HardwareVisualizer_2.0.0_x64_en-US.msi";
  const without = (path) => collect((packages) => rmSync(join(packages, path)));
  assert.match(without(msi).error, /en-US\.msi was not built/);
  assert.match(without(`${msi}.sig`).error, /en-US\.msi\.sig was not built/);
  const more = collect((packages) =>
    writeFileSync(join(packages, "HardwareVisualizer_1.9.0_x64.msi"), ""),
  );
  assert.match(more.error, /Not part of a release: HardwareVisualizer_1\.9\.0/);
});
