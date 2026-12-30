import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const scriptPath = join(
  dirname(fileURLToPath(import.meta.url)),
  "generate-licenses.ts",
);

const crates = {
  usual: { "LICENSE-APACHE": "apache text", "LICENSE-MIT": "mit text" },
  icons: { "LICENSE-ICONS": "icons text", "lib.rs": "" },
  bare: { "lib.rs": "" },
  "not-compiled": { LICENSE: "unused text" },
};

/** Runs the script on a workspace whose `cargo` prints the given tree. */
function generate({ tree, cargoExitCode = 0 }) {
  const root = mkdtempSync(join(tmpdir(), "generate-licenses-"));
  try {
    const packages = Object.entries(crates).map(([name, files]) => {
      const folder = join(root, name);
      mkdirSync(folder);
      for (const [file, text] of Object.entries(files)) {
        writeFileSync(join(folder, file), text);
      }
      return {
        name,
        version: "1.0.0",
        license: "MIT",
        repository: null,
        manifest_path: join(folder, "Cargo.toml"),
        source: "registry",
      };
    });
    packages.push({ ...packages[0], name: "hardviz-gpui", source: null });
    // In files, because a shell command would have to escape them.
    writeFileSync(join(root, "metadata"), JSON.stringify({ packages }));
    writeFileSync(join(root, "tree"), tree);
    const cargo = join(root, "cargo");
    writeFileSync(
      cargo,
      `#!/bin/sh\n[ ${cargoExitCode} = 0 ] || exit ${cargoExitCode}\ncat "${root}/$1"\n`,
    );
    chmodSync(cargo, 0o755);

    const result = spawnSync(
      process.execPath,
      ["--experimental-strip-types", scriptPath, "tmp"],
      {
        cwd: root,
        encoding: "utf8",
        env: { ...process.env, PATH: `${root}${delimiter}${process.env.PATH}` },
      },
    );
    const output = join(root, "tmp", "THIRD_PARTY_NOTICES.md");
    return {
      ...result,
      output: existsSync(output) ? readFileSync(output, "utf8") : null,
    };
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

const app = "hardviz-gpui v1.0.0 (/workspace)";

const success = generate({
  tree: `${app}\nusual v1.0.0\nicons v1.0.0\nbare v1.0.0\nusual v1.0.0 (*)`,
});
assert.equal(success.status, 0, success.stderr);
assert.equal(success.output.match(/^## usual$/gm).length, 1);
assert.match(success.output, /mit text/);
assert.doesNotMatch(success.output, /apache text/);
assert.match(success.output, /icons text/);
assert.match(success.output, /^## bare$/m);
// Cargo knows these too, but the first is not in the app and the second is it.
assert.doesNotMatch(success.output, /not-compiled|unused text|hardviz-gpui/);

const empty = generate({ tree: app });
assert.notEqual(empty.status, 0);
assert.match(empty.stderr, /without any crate/);
assert.equal(empty.output, null);

const failure = generate({ tree: app, cargoExitCode: 1 });
assert.notEqual(failure.status, 0);
assert.equal(failure.output, null);

console.log("License notice generation tests passed.");
