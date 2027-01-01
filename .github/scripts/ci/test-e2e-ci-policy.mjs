import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

const repoRoot = new URL("../../../", import.meta.url);
const workflow = readFileSync(
  new URL("../../workflows/ci.yml", import.meta.url),
  "utf8",
);
const block = (name) => {
  const value = workflow.split(`\n  ${name}:\n`)[1]?.split(/\n {2}[\w-]+:/)[0];
  assert.ok(value, `Missing job: ${name}`);
  return value;
};

function runs(name, changed) {
  const condition = block(name).match(/^ {4}if: (.+)$/m)?.[1];
  assert.ok(condition, `Missing condition: ${name}`);
  // Test the changed job condition; existing paths-filter classification is
  // outside this change. Reject a new expression shape rather than misread it.
  return condition
    .split(" || ")
    .map((term) => {
      const match = term.match(
        /^needs\.change-detection\.outputs\.([\w-]+) == 'true'$/,
      );
      assert.ok(match, `Unsupported condition: ${term}`);
      return changed.includes(match[1]);
    })
    .some(Boolean);
}

test("frontend-only changes retain native coverage without regenerating bindings", () => {
  assert.equal(runs("check-tauri-bindings", ["frontend-changed"]), false);
  assert.equal(runs("test-e2e-native", ["frontend-changed"]), true);
  assert.equal(
    runs("check-tauri-bindings", ["frontend-changed", "core-changed"]),
    true,
  );
});

test("generated-file edits, producers and fail-closed checks still regenerate bindings", () => {
  assert.match(
    workflow,
    /bindings-changed: \$\{\{ steps\.changes\.outputs\.bindings \}\}/,
  );
  assert.match(
    workflow,
    /^ {12}bindings:\n {14}- 'hardviz\/frontend\/src\/rspc\/bindings\.ts'\n/m,
  );
  for (const output of [
    "bindings-changed",
    "core-changed",
    "tauri-changed",
    "backend-deps-changed",
    "actions-changed",
    "unclassified-changed",
    "is-push",
  ]) {
    assert.equal(runs("check-tauri-bindings", [output]), true, output);
  }
  for (const name of ["check-tauri-bindings", "test-e2e-native"]) {
    assert.equal(runs(name, ["is-push"]), true);
    assert.match(block("merge-gate"), new RegExp(`^ {6}- ${name}$`, "m"));
  }
});

// Patterns of one paths-filter filter in the change-detection job.
function filterPatterns(name) {
  const lines = workflow.split(`\n            ${name}:\n`)[1]?.split("\n");
  assert.ok(lines, `Missing filter: ${name}`);
  const patterns = [];
  for (const line of lines) {
    if (/^ {14}#/.test(line)) continue;
    const match = line.match(/^ {14}- '(.+)'$/);
    if (!match) break;
    patterns.push(match[1]);
  }
  assert.ok(patterns.length, `Empty filter: ${name}`);
  return patterns;
}

// The glob subset this workflow's filters use: `**`, `*` and literals.
function globToRegExp(glob) {
  const source = glob
    .split(/(\*\*\/?|\*)/)
    .map((part) => {
      if (part === "**/") return "(?:.*/)?";
      if (part === "**") return ".*";
      if (part === "*") return "[^/]*";
      return part.replace(/[.+?^${}()|[\]\\]/g, "\\$&");
    })
    .join("");
  return new RegExp(`^${source}$`);
}

// 'some-with-excludes': a positive pattern matches and no negated one does.
function filterMatches(name, path) {
  const patterns = filterPatterns(name);
  const positive = patterns.filter((p) => !p.startsWith("!"));
  const negative = patterns.filter((p) => p.startsWith("!"));
  return (
    positive.some((p) => globToRegExp(p).test(path)) &&
    !negative.some((p) => globToRegExp(p.slice(1)).test(path))
  );
}

const rustFiles = (dir) =>
  readdirSync(new URL(dir, repoRoot), { recursive: true })
    .map((file) => `${dir}${String(file).replaceAll("\\", "/")}`)
    .filter((file) => file.endsWith(".rs"));

// Every `hardviz_core::...` path in a source file, with `{...}` groups
// expanded, as arrays of segments.
function corePaths(source) {
  const paths = [];
  let at = 0;
  // Consumes the text the pattern matches at the cursor, or returns null.
  const take = (pattern) => {
    const match = source.slice(at).match(pattern);
    if (!match) return null;
    at += match[0].length;
    return match[0];
  };
  const parseTree = (prefix) => {
    take(/^\s*/);
    if (take(/^\{/)) {
      while (!take(/^\s*\}/) && at < source.length) {
        parseTree(prefix);
        take(/^\s*,/);
      }
      return;
    }
    if (take(/^\*/)) {
      paths.push(prefix);
      return;
    }
    const name = take(/^[A-Za-z_]\w*/);
    assert.ok(
      name,
      `Unparsed hardviz_core path near: ${source.slice(at, at + 40)}`,
    );
    const segments = name === "self" ? prefix : [...prefix, name];
    if (take(/^::/)) {
      parseTree(segments);
      return;
    }
    paths.push(segments);
    take(/^\s+as\s+\w+/);
  };
  for (const match of source.matchAll(/\bhardviz_core::/g)) {
    at = match.index + match[0].length;
    parseTree([]);
  }
  return paths;
}

// The source file of the deepest hardviz-core module a path names, or of the
// `#[macro_export]` macro it names at the crate root.
function coreModuleFile(segments) {
  const base = "hardviz/core/src";
  let dir = base;
  let file = null;
  for (const segment of segments) {
    if (existsSync(new URL(`${dir}/${segment}/mod.rs`, repoRoot))) {
      dir = `${dir}/${segment}`;
      file = `${dir}/mod.rs`;
    } else if (existsSync(new URL(`${dir}/${segment}.rs`, repoRoot))) {
      file = `${dir}/${segment}.rs`;
      dir = `${dir}/${segment}`;
    } else {
      break;
    }
  }
  if (file) return file;
  const macro = new RegExp(
    `#\\[macro_export\\]\\s*macro_rules!\\s*${segments[0]}\\b`,
  );
  const defining = rustFiles(`${base}/`).find((path) =>
    macro.test(readFileSync(new URL(path, repoRoot), "utf8")),
  );
  assert.ok(
    defining,
    `hardviz_core::${segments.join("::")} is neither a module nor an exported macro; extend this test`,
  );
  return defining;
}

test("the persistence filter covers every hardviz-core module hardviz-persistence imports", () => {
  const modules = new Set();
  for (const path of rustFiles("hardviz/core/persistence/")) {
    const source = readFileSync(new URL(path, repoRoot), "utf8");
    // An alias (`use hardviz_core as core;`) would hide the paths below.
    assert.doesNotMatch(source, /\bhardviz_core\b(?!::)/, path);
    for (const segments of corePaths(source)) {
      modules.add(coreModuleFile(segments));
    }
  }
  assert.ok(modules.size > 0, "Found no hardviz_core imports");
  const crateRoot = ["hardviz/core/Cargo.toml", "hardviz/core/src/lib.rs"];
  for (const module of [...modules, ...crateRoot]) {
    assert.ok(
      filterMatches("persistence", module),
      `${module} is used by hardviz-persistence but missing from the persistence filter`,
    );
  }
  assert.ok(
    filterMatches("persistence", "hardviz/core/persistence/tests/x.rs"),
  );
  assert.equal(
    filterMatches("persistence", "hardviz/core/persistence/README.md"),
    false,
  );
  assert.equal(
    filterMatches("persistence", "hardviz/core/src/platform/mod.rs"),
    false,
  );
});

test("pull requests run the persistence tests only through their own filter", () => {
  assert.equal(runs("test-persistence", ["core-changed"]), false);
  for (const output of [
    "persistence-changed",
    "unclassified-changed",
    "is-push",
  ]) {
    assert.equal(runs("test-persistence", [output]), true, output);
  }
  assert.equal(runs("test-core", ["core-changed"]), true);
  assert.match(block("merge-gate"), /^ {6}- test-persistence$/m);
  // Every pattern also triggers lint-core, whose clippy compiles the crate.
  for (const pattern of filterPatterns("persistence")) {
    if (pattern.startsWith("!")) continue;
    const sample = pattern.replaceAll("**", "x/y").replaceAll("*", "x");
    assert.ok(
      filterMatches("core", sample),
      `${pattern} is outside the core filter`,
    );
  }
});

test("each Core crate lint-core checks is tested by exactly one job", () => {
  const packages = (job, command) => {
    const line = block(job).match(
      new RegExp(`run: cargo ${command} (.+)`),
    )?.[1];
    assert.ok(line, `Missing cargo ${command} in ${job}`);
    return [...line.matchAll(/-p ([\w-]+)/g)].map((match) => match[1]);
  };
  const tested = [
    ...packages("test-core", "nextest run"),
    ...packages("test-persistence", "nextest run"),
  ];
  assert.equal(new Set(tested).size, tested.length, "A crate is tested twice");
  assert.deepEqual(tested.sort(), packages("lint-core", "clippy").sort());
});

test("test-persistence runs every shard of each platform's partition", () => {
  const job = block("test-persistence");
  assert.match(
    job,
    /run: cargo nextest run -p hardviz-persistence --profile ci --partition count:\$\{\{ matrix\.partition \}\}\n/,
  );
  const shards = new Map();
  for (const [, platform, shard, total] of job.matchAll(
    /- platform: ([\w.-]+)\n {12}partition: "(\d+)\/(\d+)"/g,
  )) {
    const entry = shards.get(platform) ?? { total, seen: [] };
    assert.equal(entry.total, total, `${platform} mixes partition totals`);
    entry.seen.push(Number(shard));
    shards.set(platform, entry);
  }
  assert.deepEqual([...shards.keys()].sort(), [
    "macos-latest",
    "ubuntu-26.04",
    "windows-latest",
  ]);
  for (const [platform, { total, seen }] of shards) {
    assert.deepEqual(
      seen.sort((a, b) => a - b),
      Array.from({ length: Number(total) }, (_, i) => i + 1),
      `${platform} does not run every shard`,
    );
  }
});

test("native acceleration keeps the existing driver cache and credential trust guard", () => {
  const native = block("test-e2e-native");
  assert.match(native, /cache-key: tauri-driver\n {10}cache-targets: "false"/);
  assert.match(
    native,
    /if: env\.R2_CACHE_ALLOWED == 'true'\n {8}uses: \$\/\.github\/actions\/cache-sccache/,
  );
  assert.match(native, /expect-cpp: "true"/);
  assert.match(native, /xvfb-run npm run test:e2e:native/);
  assert.match(
    workflow,
    /R2_CACHE_ALLOWED:.*dependabot\[bot\].*head\.repo\.full_name == github\.repository/,
  );
});

test("sensor-service is covered by CodeQL, CI lint/test, and excluded from unclassified", () => {
  assert.ok(filterMatches("core", "hardviz/sensor-service/src/main.rs"));
  assert.ok(filterMatches("tauri", "hardviz/sensor-service/src/main.rs"));
  assert.ok(filterMatches("packages", "hardviz/sensor-service/src/main.rs"));
  assert.equal(
    filterMatches("unclassified", "hardviz/sensor-service/src/main.rs"),
    false,
  );

  const lintCore = block("lint-core");
  assert.match(lintCore, /-p hardviz-sensor-service\b/);
  assert.match(
    lintCore,
    /if: matrix\.platform == 'windows-latest'\s*\n\s*run: cargo clippy -p hardviz-core --no-default-features --all-targets -- -D warnings/,
  );

  const codeql = readFileSync(
    new URL("../../workflows/codeql.yml", import.meta.url),
    "utf8",
  );
  assert.match(
    codeql,
    /git diff --quiet "\$sha" HEAD --[^\n]*hardviz\/sensor-service\b/,
  );
});

test("the GPUI interface is linted, tested and started, and excluded from unclassified", () => {
  const source = "hardviz/gpui/src/main.rs";
  for (const name of ["backend", "gpui"]) {
    assert.ok(filterMatches(name, source), name);
  }
  assert.equal(filterMatches("unclassified", source), false);
  assert.equal(filterMatches("tauri", source), false);
  // Core has no compatibility promise, so its changes must compile here.
  assert.equal(runs("lint-gpui", ["core-changed"]), true);
  for (const name of ["lint-gpui", "test-gpui"]) {
    for (const output of ["gpui-changed", "backend-deps-changed", "is-push"]) {
      assert.equal(runs(name, [output]), true, `${name}: ${output}`);
    }
    assert.match(block("merge-gate"), new RegExp(`^ {6}- ${name}$`, "m"));
  }
  assert.match(block("test-gpui"), /--test start --run-ignored only/);
});

test("changes to the packages build them, and the gate waits for it", () => {
  for (const file of [
    "packager/src/main.rs",
    "packager/linux/from-deb.sh",
    "hardviz/app/windows/wix/main.wxs",
    "scripts/licenses/generate-licenses.ts",
    "docs/licenses/manual/phosphor-icons.md",
    ".github/workflows/package.yml",
  ]) {
    assert.ok(filterMatches("packages", file), file);
    assert.equal(filterMatches("unclassified", file), false, file);
  }
  assert.ok(runs("package", ["packages-changed"]));
  assert.match(block("merge-gate"), /^ {6}- package$/m);
});

test("hardviz-mcp is covered by CodeQL, CI lint/test, and excluded from unclassified", () => {
  assert.ok(filterMatches("core", "hardviz/mcp/src/server.rs"));
  // The GPUI app answers through it, so its own tests run as well.
  assert.ok(filterMatches("gpui", "hardviz/mcp/src/server.rs"));
  assert.equal(
    filterMatches("unclassified", "hardviz/mcp/src/server.rs"),
    false,
  );
  assert.match(block("lint-core"), /-p hardviz-mcp\b/);
  assert.match(block("test-core"), /-p hardviz-mcp\b/);

  const codeql = readFileSync(
    new URL("../../workflows/codeql.yml", import.meta.url),
    "utf8",
  );
  assert.match(codeql, /git diff --quiet "\$sha" HEAD --[^\n]*hardviz\/mcp\b/);
});

test("check-core-tauri-integration checks Windows, Linux, and macOS", () => {
  const integration = block("check-core-tauri-integration");
  assert.match(
    integration,
    /platform:\s*\["windows-latest",\s*"ubuntu-26\.04",\s*"macos-latest"\]/,
  );
});
