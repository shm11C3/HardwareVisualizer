# Core Instructions

These instructions add to the repository root `AGENTS.md` for work under
`hardviz/core/`, including the feature crates in its subdirectories.

## Ownership

- `hardviz-core` owns Tauri-independent collection, realtime history, the
  EventBus, platform traits and factory, OS/vendor providers, raw models, and
  Core-consumed settings. Core persistence lives in the
  [`hardviz-persistence`](persistence/README.md) feature crate, and External
  Component Setup execution in
  [`hardviz-component-setup`](component-setup/README.md).
- `hardviz-core` is the base crate of
  [ADR 0033](../../docs/adr/0033-split-core-into-base-and-feature-crates.md):
  never add a dependency on a feature crate. When a feature crate and Core
  both need a type or function, it belongs here.
- A feature crate depends on `hardviz-core` and only on the feature crates its
  README lists. A new crate, or a new edge between crates, needs the ADR 0033
  criterion (different dependencies, privilege or process) and an update to
  the README. The App imports each crate directly; do not re-export one crate
  through another.
- Do not add a `tauri`, `specta`, or `tauri-specta` dependency to Core. Do not
  emit Tauri window events from Core.
- Core publishes raw facts; `hardviz/app` adapters own presentation conversion and
  Tauri delivery.
- Shared hardware access belongs behind `hardviz/core/src/platform/**`. Low-level OS or
  vendor access belongs under `hardviz/core/src/infrastructure/providers/**`.
- `hardviz/core/src/utils/**` holds domain-neutral helpers only (logging, formatting,
  rounding, IP). Hardware, vendor, chip, and protocol knowledge, including pure
  decoders, register tables, and chip profiles, lives with its provider under
  `hardviz/core/src/infrastructure/providers/**`, grouped as a module folder when one
  provider spans several specification documents.
- Use `PlatformFactory`; do not instantiate an OS platform from App code.

Read [`hardviz/core/README.md`](README.md),
[`docs/architecture/backend.md`](../../docs/architecture/backend.md), and
[`docs/design-principles.md`](../../docs/design-principles.md), and the relevant
shared rule: [`rust.md`](../../.agents/rules/rust.md) or
[`clean-room-sensors.md`](../../.agents/rules/clean-room-sensors.md).

## Data Behavior

- Preserve partial results and explicit availability. A missing vendor metric is
  usually `None`/empty plus availability context, not an aggregate error.
- Keep raw units and hardware facts in Core. Presentation units and wire policy
  belong at the App boundary.
- Treat temporary enumeration failure as uncertainty. Do not deactivate or
  delete persisted subjects without positive evidence.
- Keep continuous collection independent from slow persistence consumers; use
  the EventBus rather than reaching through App state.
- Core settings writes must preserve App-owned keys in the shared settings
  object.

## Validation

Use focused checks before workspace-wide aliases:

```bash
cargo fmt --all -- --check
cargo clippy -p hardviz-core --all-targets -- -D warnings
cargo nextest run -p hardviz-core
```

For a feature crate, use its package name, for example
`cargo nextest run -p hardviz-persistence`. A change to a type or function a
feature crate uses needs that crate's checks too. A new crate needs its package
in the CI clippy, nextest and cargo-mutants lists and an owner README. A new
`hardviz_core::` module imported by `hardviz-persistence` also goes into the
`persistence` filter in `.github/workflows/ci.yml`; the CI policy test fails
until it does.

Keep pure/helper tests close to the Core module. Add integration tests when the
claim crosses collector, EventBus, persistence, or provider boundaries.

For PawnIO CPU or Super I/O files, the root clean-room gate is mandatory. Stop
when the required implementation-ready spec does not answer the implementation
question.
