# Split Core into a Base Crate and Feature Crates

Status: accepted

Tracking issue: [#2924](https://github.com/shm11C3/HardwareVisualizer/issues/2924).

Implementation status: no slice has landed yet. This record refines the
crate layout of [ADR 0002](0002-core-app-split.md) and amends rule 3 of
[ADR 0032](0032-group-shipped-components-under-one-source-root.md) for Core;
the Core / App ownership split itself is unchanged.

## Context

[ADR 0002](0002-core-app-split.md) split the backend into the Tauri App and
one Tauri-independent crate, `hardviz-core`. That crate has since grown to own
OS and vendor providers, the Platform Layer, collection and realtime history,
SQLite and DuckDB persistence, the Windows sensor-service IPC
([ADR 0029](0029-windows-sensor-service.md)) and External Component Setup
([ADR 0024](0024-external-component-setup.md)). On `develop` at `32c902d0`,
`hardviz/core/src` holds 226 Rust files and about 121k lines.

Inside one crate, which part may use which is a convention that nothing
checks, and the code already crosses it in both directions:

- `collector::live_storage_health` imports `persistence::storage_health`, and
  `persistence::archive` imports `collector::ProcessGpuCollector`.
- `platform` and the PawnIO provider call the sensor-service client and its
  pipe and file security checks in `sensor_service::windows`. That client, the
  security checks and the service host in the same module call back into
  `infrastructure::providers` and `platform::windows::process_elevation`.
- `persistence::storage_health` calls the OS providers to collect SMART data.
- External Component Setup status, run and refresh are platform trait
  methods: the App calls them through `PlatformFactory`, and the Windows
  platform runs the download and extraction code itself.

The privileged Windows sensor service uses only
`hardviz_core::sensor_service::windows`, yet compiles all of Core. For
`x86_64-pc-windows-msvc` its normal dependency tree has 191 packages. Pruning
`sqlx` leaves 157, and also pruning the setup download stack (`reqwest`,
`rustls`, `zip`) leaves 90; `btleplug`, used only by the SwitchBot BLE
provider, accounts for 11 of the 157. ADR 0029 already forbids the service
from downloading or installing components, yet its binary contains that code.

## Decision

1. **Split by dependency, privilege and process, not by function.** A part
   leaves `hardviz-core` only when its external dependencies, its privilege or
   the process it runs in differ from the rest of Core, and a measurement
   shows what leaving removes. Two parts qualify:

   | Crate | Owns | Why it is separate |
   | --- | --- | --- |
   | `hardviz-persistence` | SQLite and DuckDB engines, the dispatch boundary, migration execution, Hardware Archive, Storage Health Record and cooling rollup workers and queries, and the `duckdb-archive` feature | `sqlx` and DuckDB; ADR 0025 later removes SQLite from this crate alone |
   | `hardviz-component-setup` | External Component Setup status, download, extraction, installation and refresh | `reqwest`, `rustls` and `zip`; runs only on an explicit App request and never in the service |

   The sensor-service host meets the process criterion but needs no crate of
   its own: it moves into the `hardviz-sensor-service` binary, the only
   process that runs it.

   The crate that persists Storage Health Records is not named `archive`:
   [CONTEXT.md](../../CONTEXT.md) keeps the Storage Health Record distinct from
   the Hardware Archive.
2. **`hardviz-core` stays the base crate.** It keeps everything else: models,
   enums, errors, the EventBus, Core-consumed settings, the Platform Layer and
   providers, the collector, the sensor-service client, protocol and
   framing, domain functions over shared models (such as the Storage Health
   device identity), and domain-neutral utilities. It depends on no other
   workspace crate.
3. **Feature crates live inside Core's directory** at
   `hardviz/core/<name>/`, as package `hardviz-<name>`. The base crate keeps
   `hardviz/core/Cargo.toml` and `hardviz/core/src/`. This amends ADR 0032
   rule 3 for Core: `hardviz/core/` holds the Core crates rather than a single
   project root, so its path filters, `hardviz/core/AGENTS.md`, formatter
   configuration and existing source paths cover every Core crate.
4. **Dependencies point toward the base crate.** A feature crate depends on
   `hardviz-core` and only on the feature crates its README lists, without
   cycles. The App is the composition root and imports each crate directly;
   `hardviz-core` does not re-export them. `hardviz-sensor-service` depends
   only on the crates it runs.
5. **"Core" still names the Tauri-independent layer**: every crate under
   `hardviz/core/`. The [ADR 0002](0002-core-app-split.md) rules apply to each
   of them: no `tauri`, `specta` or `tauri-specta` dependency, raw facts only,
   App adapters own presentation and delivery.

## Migration

Each slice is one PR that changes no behavior and leaves CI green. A part
moves out only when nothing left in `hardviz-core` uses it; a shared type or
function it needs moves into the base crate first.

1. `hardviz-persistence`: `persistence/`, `infrastructure/database/`, their
   integration tests and the `duckdb-archive` feature. The only inbound edge,
   the Storage Health device identity and SMART attribute helpers that Live
   Storage Health uses, moves into the base crate.
2. `hardviz-component-setup`: status, run and refresh leave the platform
   traits, and the App calls this crate directly; as platform methods they
   would keep the download stack in every binary that uses the platform. The
   setup plan, result types and module-file checks that the PawnIO provider
   uses stay in the base crate.
3. Sensor-service host: the host, its server and its host-side providers move
   into the `hardviz-sensor-service` binary. The client, its security checks
   and the protocol stay in the base crate. The frame reader and writer, which
   the client also uses, move out of the server module to stay with them.

Each slice re-measures its claim before it starts. If a measurement changes
what a slice is for, revise this record instead of building it as planned.

Not planned, each with the condition that would reopen it:

- **Collector and monitoring state.** No other Core module imports
  `collector`, so moving it would be mechanical, but it has no dependency of
  its own and the App always runs it. Reopen when a binary needs Core without
  the collector and the collector carries a cost there.
- **Platform implementations and providers.** The service runs them, so a
  separate crate removes nothing from it. Reopen when a binary needs the
  platform traits without the implementations.
- **Sensor-service protocol and framing.** They need only `serde` and models.
  Reopen when a second consumer outside Core needs them.
- **SwitchBot BLE provider.** `btleplug` is 11 of the service's 157 packages
  after slice 1 and, by the same pruning, 13 of the 90 after slice 2. Reopen
  when the service tree measured after slice 2 shows that share matters.

## Alternatives Considered

- **Keep one crate and enforce direction with modules and visibility.**
  Modules cannot forbid a cycle or give one part its own dependencies, so the
  sensor service would keep compiling persistence and setup code.
- **One crate per Core function** (persistence, monitoring, sensors, sensor
  IPC, component setup), the first draft of this record. The collector and
  the platform share their dependencies, the service runs the providers, and
  the protocol needs only `serde`, so three of those crates would add
  manifests, public API and CI entries without removing a dependency from any
  binary.
- **Keep `hardviz-core` as a facade that re-exports the feature crates.**
  Preserves import paths, but the facade depends on everything, so the shared
  types every feature crate needs would have to live in yet another crate.
- **A separate `hardviz-models` crate.** Adds a crate whose only job is what
  the base crate already does.
- **Crates per hardware kind (CPU, GPU, memory, storage).** Splits along a
  line that does not separate the heavy or privileged dependencies, and every
  kind still needs persistence and collection.
- **Feature crates under `hardviz/crates/`.** Spreads Core over two
  directories under a Rust term instead of an architecture term, and every
  crate would need its own path filters, scoped guidance and formatter
  configuration.
- **Feature crates as siblings under `hardviz/` (`hardviz/persistence/`).**
  [ADR 0032](0032-group-shipped-components-under-one-source-root.md) makes
  `hardviz/` list the shipped components; library crates beside them would
  blur that list.

## Consequences

- Cargo rejects a dependency that is not declared, so a new edge between the
  split parts appears as a manifest change in review, and a cycle does not
  compile.
- The sensor service stops compiling persistence and the setup download
  stack, so the binary no longer contains the download code ADR 0029 forbids
  it to run. It still compiles parts it does not run that have no separate
  dependency cost, such as the collector, and the BLE provider.
- Items used across crates become `pub`, so `pub(crate)` no longer hides them
  from other Core crates.
- A new crate needs its package in the CI clippy, nextest and cargo-mutants
  lists and an owner README; path filters and scoped guidance under
  `hardviz/core/` already cover it.
- Import paths in the App change with each slice.
- Build time and binary size are not claimed to improve. Measure with
  `cargo build --timings` before stating either.
