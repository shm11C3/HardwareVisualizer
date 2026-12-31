// Collects the files of a release from what package.yml built, and writes the
// `latest-v2.json` in which 2.x and the last 1.x look for an update. Older versions
// look in `latest.json`, which publish.yml takes from the last 1.x release.
//
// usage: node --experimental-strip-types packager/release/files.ts
//          <folder of the packages> <new folder> <tag> <version>

import {
  copyFileSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";

const [packages, release, tag, version] = process.argv.slice(2);
if (!version)
  throw new Error("usage: files.ts <packages> <release> <tag> <version>");

const repository = fileURLToPath(new URL("../..", import.meta.url));
const downloads = `https://github.com/shm11C3/HardwareVisualizer/releases/download/${tag}`;

// The packager explains the tilde. GitHub would put a dot in its place.
const linuxVersion = version.replace("-", "~");

interface Package {
  name: string;
  // The name it is built with, where the release has another one.
  built?: string;
  // Where the updater looks for it. The first package of a system is also what a
  // version without a package type of its own gets.
  update?: string[];
}

// Installed versions, `install.sh`, winget and the website know these names.
const PACKAGES: Package[] = [
  {
    name: `HardwareVisualizer_${version}_x64_en-US.msi`,
    update: ["windows-x86_64", "windows-x86_64-msi"],
  },
  {
    name: `HardwareVisualizer_${version}_x64-setup.exe`,
    update: ["windows-x86_64-nsis"],
  },
  { name: `HardwareVisualizer_${version}_aarch64.dmg` },
  {
    name: `HardwareVisualizer_${version}_aarch64.app.tar.gz`,
    built: "HardwareVisualizer.app.tar.gz",
    update: ["darwin-aarch64", "darwin-aarch64-app"],
  },
  {
    name: `HardwareVisualizer_${version}_amd64.AppImage`,
    update: ["linux-x86_64", "linux-x86_64-appimage"],
  },
  {
    name: `HardwareVisualizer_${version}_amd64.deb`,
    built: `HardwareVisualizer_${linuxVersion}_amd64.deb`,
    update: ["linux-x86_64-deb"],
  },
  {
    name: `HardwareVisualizer-${version}-1.x86_64.rpm`,
    built: `HardwareVisualizer-${linuxVersion}-1.x86_64.rpm`,
    update: ["linux-x86_64-rpm"],
  },
  { name: `HardwareVisualizer_${version}_x86_64.tar.gz` },
  { name: "PKGBUILD" },
  { name: "THIRD_PARTY_NOTICES.md" },
];

const built = new Map<string, string>();
for (const entry of readdirSync(packages, {
  recursive: true,
  withFileTypes: true,
})) {
  if (entry.isFile()) built.set(entry.name, join(entry.parentPath, entry.name));
}

function take(name: string): string {
  const path = built.get(name);
  if (!path) throw new Error(`${name} was not built`);
  built.delete(name);
  return path;
}

mkdirSync(release);
const platforms: Record<string, { signature: string; url: string }> = {};
for (const { name, built: builtName = name, update = [] } of PACKAGES) {
  copyFileSync(take(builtName), join(release, name));
  if (update.length === 0) continue;
  const signature = readFileSync(take(`${builtName}.sig`), "utf8").trim();
  for (const platform of update) {
    platforms[platform] = { signature, url: `${downloads}/${name}` };
  }
}
if (built.size > 0) {
  throw new Error(`Not part of a release: ${[...built.keys()].join(", ")}`);
}

const installer = join(repository, "scripts/install/install.sh");
copyFileSync(installer, join(release, basename(installer)));
const manifest = {
  version,
  notes: "",
  pub_date: new Date().toISOString(),
  platforms,
};
writeFileSync(
  join(release, "latest-v2.json"),
  `${JSON.stringify(manifest, null, 2)}\n`,
);
console.log(readdirSync(release).sort().join("\n"));
