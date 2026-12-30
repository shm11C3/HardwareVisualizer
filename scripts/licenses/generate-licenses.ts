import { execSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";

type CargoMetadata = {
  packages: CargoPackage[];
};

type CargoPackage = {
  name: string;
  version: string;
  license: string | null;
  repository: string | null;
  manifest_path: string;
  /** `null` for a crate of this workspace. */
  source: string | null;
};

// Everything a 2.x release compiles: the app and the Windows sensor service.
const RELEASED = ["hardviz-gpui", "hardviz-sensor-service"];

const usage =
  "Usage: node --experimental-strip-types script.ts <linux|windows|macos|tmp>";

// ==========================
// Argument processing
// ==========================
const target = process.argv[2];
if (!target || !["linux", "windows", "macos", "tmp"].includes(target)) {
  console.error(usage);
  process.exit(1);
}

// Switch output directory based on OS
const outputDir =
  target === "tmp"
    ? path.resolve("./tmp")
    : path.resolve(`./docs/licenses/${target}`);
const outputPath = path.join(outputDir, "THIRD_PARTY_NOTICES.md");

let output = "# THIRD_PARTY_NOTICES\n\n";

output +=
  "This application includes third-party libraries licensed under their respective licenses.\n\n";

/**
 * The license text of a crate: a file with a usual name, or else any other
 * license file, such as the one of the icons in `gpui-kit-assets`.
 */
const findLicenseFile = (cratePath: string): string | undefined => {
  const files = readdirSync(cratePath, { withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => entry.name)
    .sort();
  return (
    ["LICENSE", "LICENSE-MIT", "LICENSE-APACHE", "COPYING"].find((name) =>
      files.includes(name),
    ) ?? files.find((name) => /^(licen[sc]e|copying|unlicense)/i.test(name))
  );
};

const run = (command: string) =>
  execSync(command, { encoding: "utf8", maxBuffer: 100 * 1024 * 1024 });

const metadata: CargoMetadata = JSON.parse(
  run("cargo metadata --locked --format-version 1"),
);

// Keep only the crates that a release compiles through "normal" dependency
// edges, i.e. code that actually ships in the built binary. A crate's own
// target kinds do not tell: almost every crate declares "test"/"example"/
// "custom-build" targets for itself regardless of how *we* depend on it.
//
// `cargo tree` answers this, and `cargo metadata` does not: metadata resolves
// the features of the whole workspace together, so the crates that other
// members turn on in shared dependencies would be listed too.
const packages = RELEASED.map((name) => `--package ${name}`).join(" ");
const treeText = run(
  `cargo tree --locked ${packages} --edges normal --target all --prefix none`,
);
const releasedCrates = new Set(
  [...treeText.matchAll(/^(\S+) v(\S+)/gm)].map(
    ([, name, version]) => `${name}@${version}`,
  ),
);

// The workspace members themselves are the app, not a third-party notice.
const thirdParty = metadata.packages
  .filter((crate) => crate.source !== null)
  .filter((crate) => releasedCrates.has(`${crate.name}@${crate.version}`))
  .sort(
    (a, b) =>
      a.name.localeCompare(b.name, "en") ||
      a.version.localeCompare(b.version, "en", { numeric: true }),
  );

// A command can succeed with an empty result, and the manual notices below do
// not make up for a missing list.
if (thirdParty.length === 0) {
  throw new Error("Cannot write THIRD_PARTY_NOTICES.md without any crate");
}

for (const {
  name,
  version,
  license,
  repository,
  manifest_path,
} of thirdParty) {
  output += `## ${name}\n\n`;
  output += `- Version: ${version}\n`;
  output += `- License: ${license ?? "see the license file"}\n`;
  if (repository) output += `- Repository: [${repository}](${repository})\n`;
  output += "\n";

  const cratePath = path.dirname(manifest_path);
  const licenseFile = findLicenseFile(cratePath);
  if (licenseFile) {
    const text = readFileSync(path.join(cratePath, licenseFile), "utf8");
    output += "```LICENSE\n";
    output += `${text.trim().replace(/```/g, "`` ``` ``")}\n`;
    output += "```\n\n";
  }
}

const manualDir = path.resolve("./docs/licenses/manual");

if (existsSync(manualDir)) {
  const files = readdirSync(manualDir)
    .filter((file) => file.endsWith(".md"))
    .sort();
  for (const file of files) {
    output += `${readFileSync(path.join(manualDir, file), "utf8").trim()}\n\n`;
  }
}

// ==========================
// Output
// ==========================
mkdirSync(outputDir, { recursive: true });
writeFileSync(outputPath, output, "utf8");
console.log(`✅ ${thirdParty.length} crates written to ${outputPath}`);
