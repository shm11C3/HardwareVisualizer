import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { listedGithubScripts } from "./guidance-paths.mjs";

const root = process.cwd();
const checker = ".agents/tooling/check-agent-guidance.mjs";

function read(relativePath) {
  return readFileSync(relativePath, "utf8");
}

function gitStatus() {
  const result = spawnSync("git", ["status", "--porcelain=v1", "-uall"], {
    cwd: root,
    encoding: "utf8",
  });
  if (result.status !== 0) {
    throw new Error(result.stderr || "git status failed");
  }
  return result.stdout;
}

function expectFailure(name, overrides, expectedText) {
  const result = spawnSync(process.execPath, [checker], {
    cwd: root,
    env: {
      ...process.env,
      AGENT_GUIDANCE_OVERRIDES: JSON.stringify(overrides),
    },
    encoding: "utf8",
  });
  const output = `${result.stdout}${result.stderr}`;
  if (result.status !== 1 || !output.includes(expectedText)) {
    throw new Error(
      `${name}: expected validation failure containing ${JSON.stringify(expectedText)}\n${output}`,
    );
  }
}

const before = gitStatus();

expectFailure(
  "unlisted .github/scripts file",
  {
    ".github/scripts/README.md": read(".github/scripts/README.md").replace(
      /^\| `ci\/merge-gate\.ts` \|.*\n/m,
      "",
    ),
  },
  ".github/scripts/ci/merge-gate.ts is not listed",
);

expectFailure(
  "index lists a missing script",
  {
    ".github/scripts/README.md": read(".github/scripts/README.md").replace(
      "| `ci/merge-gate.ts` |",
      "| `removed-script.mjs` | ci.yml |\n| `ci/merge-gate.ts` |",
    ),
  },
  "lists a missing script: removed-script.mjs",
);

expectFailure(
  "index row without a consumer",
  {
    ".github/scripts/README.md": read(".github/scripts/README.md").replace(
      /^\| `ci\/merge-gate\.ts` \|.*$/m,
      "| `ci/merge-gate.ts` |  |",
    ),
  },
  "row for ci/merge-gate.ts must name its GitHub Actions consumer",
);

const sampleIndex = [
  "## Index",
  "",
  "| Script | Consumers |",
  "| --- | --- |",
  "| `listed.ts` | `ci.yml` |",
  "| `no-consumer.ts` |  |",
  "",
  "## Known exceptions",
  "",
  "| `outside-index.ts` | `ci.yml` |",
].join("\n");
const sampleListed = [...listedGithubScripts(sampleIndex)];
if (sampleListed.length !== 1 || sampleListed[0] !== "listed.ts") {
  throw new Error(
    `listedGithubScripts: expected only listed.ts, got ${JSON.stringify(sampleListed)}`,
  );
}

expectFailure(
  "missing rule scope",
  {
    ".agents/rules/design.md": read(".agents/rules/design.md").replace(
      'scope: "**"',
      'scope: ""',
    ),
  },
  "missing a non-empty scope field",
);

const duplicateId = read(
  "docs/agents/lessons/evidence-before-conclusions.md",
).match(/^id: (.+)$/m)?.[1];
expectFailure(
  "duplicate lesson id",
  {
    "docs/agents/lessons/verify-user-visible-results.md": read(
      "docs/agents/lessons/verify-user-visible-results.md",
    ).replace(/^id: .+$/m, `id: ${duplicateId}`),
  },
  "duplicates lesson id",
);

expectFailure(
  "missing canonical reference",
  {
    "docs/agents/lessons/evidence-before-conclusions.md": read(
      "docs/agents/lessons/evidence-before-conclusions.md",
    ).replace(
      /^canonical_refs: .+$/m,
      "canonical_refs: docs/missing-principles.md",
    ),
  },
  "canonical_refs path does not exist: docs/missing-principles.md",
);

expectFailure(
  "noncanonical canonical reference list",
  {
    "docs/agents/lessons/evidence-before-conclusions.md": read(
      "docs/agents/lessons/evidence-before-conclusions.md",
    ).replace(
      /^canonical_refs: .+$/m,
      "canonical_refs: docs/design-principles.md, and AGENTS.md",
    ),
  },
  "canonical_refs must be a comma-separated list of repository-relative paths",
);

expectFailure(
  "missing superseding lesson",
  {
    "docs/agents/lessons/evidence-before-conclusions.md": read(
      "docs/agents/lessons/evidence-before-conclusions.md",
    )
      .replace("status: promoted", "status: superseded")
      .replace(
        /^(revalidate_when: .+)$/m,
        "$1\nsuperseded_by: LRN-20990101-missing-replacement",
      ),
  },
  "superseded_by does not identify an existing lesson: LRN-20990101-missing-replacement",
);

expectFailure(
  "branch policy drift",
  {
    "CONTRIBUTING.md": read("CONTRIBUTING.md").replace(
      "- Other: `chore/<short-description-or-issue-number>`",
      "- CI: `ci/<short-description-or-issue-number>`\n- Other: `chore/<short-description-or-issue-number>`",
    ),
  },
  "CONTRIBUTING prefixes missing from branch CI: ci",
);

expectFailure(
  "undocumented branch CI prefix",
  {
    ".github/workflows/pr-branch-name.yml": read(
      ".github/workflows/pr-branch-name.yml",
    ).replace("chore/*|dependabot/*", "chore/*|ci/*|dependabot/*"),
  },
  "Branch CI has undocumented project prefixes: ci",
);

expectFailure(
  "change-kind skill branch policy drift",
  {
    ".agents/skills/change-kind-naming/SKILL.md": read(
      ".agents/skills/change-kind-naming/SKILL.md",
    ).replace("- `perf/...`\n", ""),
  },
  "change-kind skill differs from CONTRIBUTING (missing: perf",
);

expectFailure(
  "change-kind skill drops the test and CI mapping",
  {
    ".agents/skills/change-kind-naming/SKILL.md": read(
      ".agents/skills/change-kind-naming/SKILL.md",
    ).replaceAll("`chore/...` branch", "`fix/...` branch"),
  },
  "change-kind skill must map test and CI changes to a chore/ branch",
);

expectFailure(
  "clean-room provider scope drift",
  {
    ".agents/rules/clean-room-sensors.md": read(
      ".agents/rules/clean-room-sensors.md",
    ).replace(
      ",hardviz/core/src/infrastructure/providers/windows/pawn_io/**",
      "",
    ),
  },
  "clean-room scope is missing: hardviz/core/src/infrastructure/providers/windows/pawn_io/**",
);

expectFailure(
  "retired clean-room reference",
  {
    ".claude/agents/sensor-clean-room-implementer.md": read(
      ".claude/agents/sensor-clean-room-implementer.md",
    ).replace(
      ".agents/rules/clean-room-sensors.md",
      ".github/instructions/clean-room-sensors.instructions.md",
    ),
  },
  "still refers to the retired .github/instructions directory",
);

expectFailure(
  "retired Copilot instructions file",
  {
    ".github/copilot-instructions.md": "# Retired Copilot Instructions\n",
  },
  "Retired Copilot instructions file still exists",
);

expectFailure(
  "broken local link",
  {
    "AGENTS.md": `${read("AGENTS.md")}\n[Broken fixture](missing-agent-guidance-file.md)\n`,
  },
  "has broken local link: missing-agent-guidance-file.md",
);

expectFailure(
  "Windows personal path",
  {
    "docs/README.md": `${read("docs/README.md")}\nC:\\Users\\operator\\Desktop\\private-note.md\n`,
  },
  "contains a personal absolute path (Windows)",
);

expectFailure(
  "stale persistence guidance",
  {
    ".agents/rules/rust.md": `${read(
      ".agents/rules/rust.md",
    )}\nApp persistence moves to Core in a future phase.\n`,
  },
  "Guidance contains stale persistence statement",
);

expectFailure(
  "stale migration terminology",
  {
    "hardviz/core/README.md": `${read("hardviz/core/README.md")}\nThe App brings up the Tauri SQL plugin.\n`,
  },
  "hardviz/core/README.md contains stale Tauri SQL migration terminology",
);

expectFailure(
  "stale scoped migration terminology",
  {
    "hardviz/app/AGENTS.md": `${read("hardviz/app/AGENTS.md")}\nApp owns the Tauri SQL plugin migrations.\n`,
  },
  "hardviz/app/AGENTS.md contains stale Tauri SQL migration terminology",
);

expectFailure(
  "stale binding regeneration command",
  {
    "CONTRIBUTING.md": read("CONTRIBUTING.md").replace(
      "npm run tauri:dev",
      "npm run tauri dev",
    ),
  },
  "CONTRIBUTING.md uses npm run tauri dev instead of npm run tauri:dev",
);

expectFailure(
  "stale Core settings path",
  {
    "hardviz/core/README.md": read("hardviz/core/README.md").replace(
      "storage_health.rs    Storage Health settings",
      "storage_smart.rs     Storage SMART settings",
    ),
  },
  "hardviz/core/README.md does not point to the current storage settings module",
);

function expectTouchedFailure(name, touchedPaths, overrides, expectedText) {
  const result = spawnSync(
    process.execPath,
    [checker, "--touched", ...touchedPaths],
    {
      cwd: root,
      env: {
        ...process.env,
        AGENT_GUIDANCE_OVERRIDES: JSON.stringify(overrides),
      },
      encoding: "utf8",
    },
  );
  const output = `${result.stdout}${result.stderr}`;
  if (result.status !== 1 || !output.includes(expectedText)) {
    throw new Error(
      `${name}: expected touched validation failure containing ${JSON.stringify(expectedText)}\n${output}`,
    );
  }
}

// Native separators only reach the checker on Windows; elsewhere a backslash
// is an ordinary filename character.
if (process.platform === "win32") {
  expectTouchedFailure(
    "touched path with native separators is still checked",
    [".agents\\rules\\design.md"],
    {
      ".agents/rules/design.md": read(".agents/rules/design.md").replace(
        'scope: "**"',
        'scope: ""',
      ),
    },
    ".agents/rules/design.md is missing a non-empty scope field",
  );
  expectTouchedFailure(
    "touched path with native separators cannot escape the repository",
    ["..\\outside.md"],
    {},
    "Touched guidance path is outside the repository",
  );
}

const after = gitStatus();
if (after !== before) {
  throw new Error("Agent guidance tests changed the worktree");
}

console.log(
  "Agent guidance negative tests passed without modifying the worktree.",
);
