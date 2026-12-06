# HardwareVisualizer Project Guidelines

## Start With The Decision Sources

Before changing product behavior or architecture, read the smallest relevant
set of canonical sources:

- [`docs/design-principles.md`](docs/design-principles.md): product and design
  decision lens.
- [`CONTEXT.md`](CONTEXT.md): canonical product vocabulary and avoided aliases.
- [`docs/adr/`](docs/adr/): specific decisions, status, and consequences.
- [`docs/architecture/backend.md`](docs/architecture/backend.md): current Core /
  App ownership and data flow.
- The nearest scoped `AGENTS.md` and owner README for the files being changed.
- [`.agents/rules/README.md`](.agents/rules/README.md): shared path-scoped
  rules. Read the matching rule before editing files in its scope.
- Before adding code to a helpers folder, the `AGENTS.md` that asks whether
  the code is really a util:
  [`hardviz/core/src/utils/`](hardviz/core/src/utils/AGENTS.md),
  [`hardviz/app/src/utils/`](hardviz/app/src/utils/AGENTS.md), and
  [`hardviz/frontend/src/lib/`](hardviz/frontend/src/lib/AGENTS.md), which
  also covers a frontend feature's `utils/`.
- For design-changing work, use the
  [`hardwarevisualizer-design-review`](.agents/skills/hardwarevisualizer-design-review/SKILL.md)
  skill before or alongside implementation.
- For work that joins, selects, attributes, persists, or supplies fixture ids
  for entities keyed by backend-produced ids, use the
  [`verify-identity-contracts`](.agents/skills/verify-identity-contracts/SKILL.md)
  skill before implementation.

AI memory, chat, handoff documents, and
[`docs/agents/lessons/`](docs/agents/lessons/) are evidence leads. Verify them
against the current checkout, canonical docs, tests, runtime data, and GitHub
state before relying on them.

## Change Justification And Simplicity

Before changing code, be able to explain:

- **Why** the change is required now.
- **What** must change to satisfy the current requirement.
- **How** the smallest coherent solution works.
- **Why Not** plausible alternatives are unnecessary or worse for the current
  requirement.

Apply YAGNI to every change. Do not add functionality, conditional branches,
fallbacks, configuration, dependencies, or abstractions that the current
requirement does not need. Low implementation cost is not evidence of need.

At planning, implementation and review, apply
[DP-12](docs/design-principles.md#dp-12-simplify-the-specification-before-absorbing-its-complexity):
question the specification and workflow themselves before accepting their
complexity as an implementation requirement.

Preserve non-obvious decisions at the smallest durable owner where a future
maintainer will need them. Let code show how, focused tests state what must hold,
commit or PR context explain a change-local why, and code comments explain why
not when a rejected alternative would otherwise look preferable. Use an ADR for
an architecturally significant why, including its context, alternatives, and
consequences. Do not require one consolidated decision document for every
change. Follow the [documentation-depth policy](docs/documentation-guide.md#documentation-depth)
when deciding what belongs in a Design Doc or reference specification.

HardwareVisualizer is not a lightweight codebase, so complexity is not
prohibited when the current product requirement, correctness, platform
behavior, or established ownership boundaries require it. Prefer the least
complex design that remains clear, cohesive, testable, and maintainable; do not
use simplicity to justify brittle code, avoidable duplication, or misplaced
responsibility.

Before using a string or a bare number, check whether a type can state the
meaning more precisely: an enum, a newtype, a typed error (`thiserror` in Rust),
or a union or literal type in TypeScript. A string is the last resort. Use it
for text that is only displayed, logged, or passed through without
interpretation. Never decide behavior by matching a message (`starts_with`,
`contains`, `==`). Carry the decision in the type and render text at the
boundary.

When `if` or `match` branches accumulate, first ask whether each branch is
required. If the remaining branches select data, such as a chip, model,
profile, or parameter set, write them as table rows and iterate the table. Keep
ordered protocol steps, safety gates, and error handling as code. Turning a
procedure into data hides it from the type checker and from review against its
specification. See
[LRN-20261110](docs/agents/lessons/prefer-types-and-tables-over-strings-and-branches.md).

Place a new file with the owner of what it checks, generates, or operates on.
A script does not belong in `.github/scripts/` because it is a script or runs
in CI; that directory is only for GitHub Actions plumbing, as its
[README](.github/scripts/README.md) and index define.

Treat review feedback as evidence of a possible problem, not as a prescribed
patch. Verify the root cause, current-scope risk, and owning boundary before
editing. A valid adjacent improvement belongs in a separate change unless it is
required for the current product claim.

## Product Direction

HardwareVisualizer is a cross-platform Tauri application for inspecting local
hardware status and history. The frontend is React/TypeScript; the backend is a
Rust workspace split into a Tauri-independent Core and a Tauri App boundary.

Apply these defaults:

- Keep hardware data locally owned and do not introduce outbound telemetry.
  Opt-in Product Analytics is the one recorded exception
  ([ADR 0028](docs/adr/0028-opt-in-product-analytics.md)); it never carries
  hardware readings, model names, or persistent identifiers.
- Preserve useful partial results and represent unavailable or unsupported data
  honestly; do not turn missing readings into zero, healthy, or whole-response
  failure without evidence.
- Keep optional components optional. Offer guidance only after an attempted
  component and its fallbacks still leave important visible data unavailable.
- Make collection and rendering cost follow visible or explicit background
  value. The monitor must not become the workload.
- Keep live, short-window, archived, daily-record, and UI-local lifetimes
  distinct.
- Preserve explicit user intent over automatic heuristics.
- Verify a claim with the evidence surface that can actually prove it, including
  rendered output for visual claims.

If a change needs an exception to these principles, record the specific
trade-off in an ADR instead of weakening the rule implicitly.

## Current Hardware Data Flow

```text
Frontend (`hardviz/frontend/src/`)
  -> typed Tauri commands
Tauri App (`hardviz/app/`)
  -> commands, App services, adapters, lifecycle, wire DTOs
Core (`hardviz/core/`, base crate and feature crates)
  -> collector, EventBus, platform traits/factory, providers, persistence,
     External Component Setup
OS APIs / vendor APIs / SQLite or a native DuckDB database (one authoritative engine)
```

The App also talks directly to Tauri windows, plugins, lifecycle APIs, app-data
path resolution, and migration definitions. Every database consumer goes
through one dispatch boundary
(`hardviz/core/persistence/src/database/dispatch.rs`); a durable selection record
on disk, not a per-call flag, decides whether SQLite or the native database
answers. App resolves paths and drives the App-owned native lifecycle:
converting an existing SQLite archive is explicit and user-started (trigger
in PR #2220, merged), and a
fresh install creates and selects a native database directly rather than
starting on SQLite. Exactly one process-local owner may hold the native file
open at a time; see [`docs/architecture/backend.md`](docs/architecture/backend.md)
for the boundary, the lifecycle states, and the single-owner rule.

- `hardviz/core/` is Tauri-independent and owns hardware facts and Core
  behavior. `hardviz-core` at its root is the base crate; feature crates in its
  subdirectories depend on it and never the other way round
  ([ADR 0033](docs/adr/0033-split-core-into-base-and-feature-crates.md)).
- `hardviz/app/` owns Tauri runtime concerns, IPC, presentation conversion, and
  App lifecycle.
- `hardviz/frontend/src/` owns interaction, frontend state, and views.
- Core publishes snapshots; App adapters emit Tauri events.
- Commands stay thin and OS access stays behind Core platform/provider
  boundaries.

Do not copy changing file trees or architecture examples into AI instructions.
Update the architecture document or owner README, then keep instructions as
short constraints and links.

## Generated And Persisted Boundaries

- `hardviz/frontend/src/rspc/bindings.ts` is generated by tauri-specta. Never edit it manually.
  Change Rust commands/types, register commands in `collect_commands![...]`, and
  regenerate with `npm run tauri:dev`.
- User-facing Application Preferences belong in `settings.json` and are written
  through typed Rust IPC and the owning settings service.
- Tauri Store (`hardviz/frontend/src/lib/tauriStore.ts` and `hardviz/frontend/src/hooks/tauri/useTauriStore.ts`) is only
  for UI-local or transient state that can be reset without losing an explicit
  user configuration.
- Core-owned and App-owned settings share one top-level object. Writers must
  preserve unknown keys owned by the other side.

## Evidence And Scope

- Start from the issue or explicit request and the current worktree. Do not mix
  unrelated existing changes into the task.
- For CI failures, inspect the failing leaf job and exact error before editing.
  Aggregate gates and stale local branches do not identify root cause.
- Separate environment failures from product regressions. Record the exact
  command, exit status, and causal error before choosing a workaround.
- For runtime and persistence claims, inspect application logs and, depending
  on which engine the durable selection record names as authoritative, SQLite
  data or a native DuckDB database where practical. Open the native file
  through a read-only DuckDB connection, and never beside the application's
  own live owner: the file's own claim refuses a second same-process opener,
  and reading it beside a live owner on other platforms is unsound. A manual
  provider command is not a substitute for app evidence.
- For visual or interaction changes, inspect the rendered browser/native result
  and failure artifacts at relevant viewports.
- Keep adjacent issues and speculative cleanup in separate changes unless they
  are required for the same product claim.
- Add a regression test at the boundary of the claim when practical. Let test
  breadth scale with ownership crossings and blast radius.

## Clean-room Sensor Gate

Before reading or changing `docs/specs/sensors/**` or native PawnIO CPU / Super
I/O implementation, read
[`clean-room-sensors.md`](.agents/rules/clean-room-sensors.md)
and [`docs/specs/sensors/README.md`](docs/specs/sensors/README.md).

The implementer role must not use web search or consult prohibited monitoring
implementations. Every consulted spec must be implementation-ready at the
pinned revision and have no unresolved `TODO(provenance)` markers. A transport
spec being ready does not make a chip decode spec ready.

## Development Commands

```bash
npm run dev
npm run tauri:dev
npm run build
npm run lint
npm test

cargo tauri-fmt
cargo tauri-lint
cargo tauri-test
```

Use focused checks first. For Rust work in one crate, prefer
`cargo nextest run -p hardviz-core`, `cargo nextest run -p hardviz-persistence` or
`cargo nextest run -p hardware_visualizer` (or the relevant test target) before
the full workspace suite.

In a sandbox, Rust tests can fail before exercising code because the default
`HOME` is not writable. Retry with a writable temporary `HOME` while preserving
the configured `RUSTUP_HOME` and `CARGO_HOME`. Treat `No space left on device`
as a build-artifact/environment diagnosis before treating it as a code failure.

## Communication And Git

- Write code comments, non-localized documentation, commit messages, and PR
  titles in English. Preserve the target language in `.ja.md` and other
  localized documentation.
- In chat, match the language used by the user.
- Follow Conventional Commits. Use a commit body when the reason, compatibility,
  or validation is not self-evident.
- Follow `CONTRIBUTING.md` before creating or publishing a PR.
- Allowed project branch prefixes are `feat/`, `feature/`, `fix/`, `docs/`,
  `perf/`, `refactor/`, and `chore/`. Never use tool-specific prefixes such as
  `codex/` or `claude/`.
- `test:` and `ci:` remain valid Conventional Commit / PR title kinds, but this
  repository uses a `chore/` branch and the PR template's `Other` type for those
  changes. Branch-name CI only warns on other prefixes, but `test/` and `ci/`
  are not recommended branch prefixes.
- The PR title's Conventional Commit type sets the release-note `change:` kind
  label, except `perf:` and `chore:`, which set none; file rules in
  `.github/labeler.yml` can add more `change:` labels (see `CONTRIBUTING.md`).
  CI fails a PR whose title does not follow Conventional Commits.
- Before publishing, use the
  [`change-kind-naming`](.agents/skills/change-kind-naming/SKILL.md) skill and
  verify the branch, commit/PR title, and PR template describe the same kind.
- When asked to create or publish a PR, use the
  [`deliver-pull-request`](.agents/skills/deliver-pull-request/SKILL.md) skill
  and continue through its CI and review completion gate.
- Do not call work complete at "pushed" when the request is to merge. Confirm
  current checks, unresolved review threads, review decision, mergeability, and
  `mergedAt`/merged state.

## Learning Loop

When the maintainer corrects an assumption, a failure repeats, or an
investigation exposes a surprising invariant, use the
[`capture-project-learning`](.agents/skills/capture-project-learning/SKILL.md)
skill.

Do not dump raw chat memory into this file. Record an evidence-backed lesson,
then promote the durable part to the right owner: vocabulary, design principle,
ADR, architecture, scoped rule, skill, test, hook, or CI check. Hooks are only
for cheap deterministic checks; they must not guess product meaning.

Validate guidance changes with:

```bash
npm run check:agent-guidance
```
