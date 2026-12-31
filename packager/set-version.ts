// Gives the GPUI app the version its packages are made with.
//
// usage: node --experimental-strip-types packager/set-version.ts <version>

import { readFileSync, writeFileSync } from "node:fs";

const CRATE = "hardviz-gpui";

function replace(path: string, pattern: RegExp) {
  const url = new URL(`../${path}`, import.meta.url);
  const text = readFileSync(url, "utf8");
  if (!pattern.test(text)) throw new Error(`No version of ${CRATE} in ${path}`);
  writeFileSync(url, text.replace(pattern, `$<start>"${version}"`));
}

const version = process.argv[2] ?? "";
// The MSI has room for one number after the version, up to 65535.
const [, prerelease = "0"] =
  /^\d+\.\d+\.\d+(?:-(\d+))?$/.exec(version) ??
  (() => {
    throw new Error(`Not a version for the installers: '${version}'`);
  })();
if (Number(prerelease) > 65535) throw new Error(`Too high: ${version}`);

replace("hardviz/gpui/Cargo.toml", /^(?<start>version = )".*"$/m);
// Without this the builds with `--locked` fail.
replace(
  "Cargo.lock",
  new RegExp(`(?<start>name = "${CRATE}"\\r?\\nversion = )".*"`),
);
console.log(`${CRATE} ${version}`);
