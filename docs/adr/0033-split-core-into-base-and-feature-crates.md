# Split Core into a Base Crate and Feature Crates

Status: accepted

Tracking issue: [#2924](https://github.com/shm11C3/HardwareVisualizer/issues/2924).

Implementation status: no slice has landed yet. This record refines the
crate layout of [ADR 0002](0002-core-app-split.md) and the source-root layout
of [ADR 0032](0032-group-shipped-components-under-one-source-root.md); the
Core / App ownership split itself is unchanged.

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
- `platform::traits` imports the `ExternalSensorDeviceProvider` trait from
  `infrastructure::providers`.
- External Component Setup status, run and refresh are platform trait
  methods: the App calls them through `PlatformFactory`, and the Windows
  platform runs the download and extraction code itself.

The privileged Windows sensor service uses only
`hardviz_core::sensor_service::windows`, yet compiles all of Core. For
`x86_64-pc-windows-msvc` its normal dependency tree has 191 packages,
including `sqlx` with the bundled SQLite C library, `reqwest`, `zip` and
`btleplug`. Its manifest turns off `duckdb-archive` only to keep DuckDB out.

## Decision

1. **`hardviz-core` becomes the base crate.** It keeps what several feature
   crates share: plain models and enums, errors, the EventBus, Core-consumed
   settings, platform traits, domain functions over shared models (such as the
   Storage Health device identity), and domain-neutral utilities. It depends
   on no other workspace crate.
2. **Feature crates live under `hardviz/crates/<name>/`** as package
   `hardviz-<name>`:

   | Crate | Owns |
   | --- | --- |
   | `hardviz-persistence` | SQLite and DuckDB engines, the dispatch boundary, migration execution, Hardware Archive, Storage Health Record and cooling rollup workers and queries, and the `duckdb-archive` feature |
   | `hardviz-monitoring` | collector, realtime history, sampling and monitoring state |
   | `hardviz-sensors` | platform implementations, `PlatformFactory`, OS/vendor providers, and the sensor-service client with its pipe and file security checks |
   | `hardviz-sensor-ipc` | sensor-service wire protocol and framing, shared by the client and the service host |
   | `hardviz-component-setup` | External Component Setup status, download, extraction, installation and refresh |

   The crate that persists Storage Health Records is not named `archive`:
   [CONTEXT.md](../../CONTEXT.md) keeps the Storage Health Record distinct from
   the Hardware Archive.
3. **Dependencies point toward the base crate.** A feature crate depends on
   `hardviz-core` and only on the feature crates its ownership needs, without
   cycles; its README names those dependencies. The App is the composition
   root and wires the crates together. `hardviz-sensor-service` depends only
   on the crates it runs. The service host that reads hardware moves into that
   binary and the client stays with the platform code that calls it, so only
   the wire format sits between them and `hardviz-sensors` and
   `hardviz-sensor-ipc` do not depend on each other in both directions.
4. **"Core" still names the Tauri-independent layer.** It now consists of
   `hardviz-core` and the crates under `hardviz/crates/`. The
   [ADR 0002](0002-core-app-split.md) rules apply to every one of them: no
   `tauri`, `specta` or `tauri-specta` dependency, raw facts only, App
   adapters own presentation and delivery.

## Migration

Each slice is one PR that changes no behavior and leaves CI green. A slice
moves a part out only when nothing left in `hardviz-core` uses it; a shared
type or function it needs moves into the base crate first. Importers switch to
the new crate path; `hardviz-core` does not re-export moved modules.

1. `hardviz-persistence`: `persistence/`, `infrastructure/database/`, their
   integration tests and the `duckdb-archive` feature. The only inbound edge,
   the Storage Health device identity and SMART attribute helpers that Live
   Storage Health uses, moves into the base crate.
2. `hardviz-monitoring`: `collector/` and `monitoring/`. No other Core module
   imports `collector`; `hardviz-persistence` will depend on this crate for
   `ProcessGpuCollector`.
3. `hardviz-sensors`: platform implementations, `PlatformFactory`,
   `infrastructure/providers/`, and the sensor-service client with its pipe
   and file security checks. The service host moves into
   `hardviz-sensor-service` in the same slice. Prerequisite: the
   `ExternalSensorDeviceProvider` trait, which imports only models, moves into
   the base crate, because the platform traits that stay there return it.
   After that and slice 2, `sensor_service::windows` is the only other Core
   code that imports platform or providers, and its client and security
   checks are called only from them and from the host. The client and the
   host share the protocol and the frame reader and writer, none of which
   imports platform or providers: the protocol stays in the base crate, and
   the frame reader and writer move next to it from the host's server module.
4. `hardviz-sensor-ipc`: the wire protocol and framing. After slice 3 its
   importers are `hardviz-sensors` and the service binary.
5. `hardviz-component-setup`: External Component Setup status and execution.
   Status, run and refresh leave the platform traits and the App calls this
   crate directly. If they stayed platform methods, `hardviz-sensors` would
   depend on this crate and the service binary would still compile `reqwest`
   and `zip` through it. The setup plan, result types and module-file checks
   that the PawnIO provider uses stay in the base crate.

Each slice re-checks its inbound edges and re-measures its claim before it
starts. If a measurement changes what a later slice is for, revise this
record instead of building the slice as planned.

## Alternatives Considered

- **Keep one crate and enforce direction with modules and visibility.**
  Modules cannot forbid a cycle or give one part its own dependencies, so the
  sensor service would keep compiling persistence and setup code.
- **Keep `hardviz-core` as a facade that re-exports the feature crates.**
  Preserves import paths, but the facade depends on everything, so the shared
  types every feature crate needs would have to live in yet another crate.
- **A separate `hardviz-models` crate under a facade Core.** Adds a crate
  whose only job is what the base crate already does, and leaves the name Core
  on a crate that owns nothing.
- **Crates per hardware kind (CPU, GPU, memory, storage).** Splits along a
  line that does not separate the heavy or privileged dependencies, and every
  kind still needs persistence and collection.
- **Feature crates as siblings under `hardviz/` (`hardviz/persistence/`).**
  [ADR 0032](0032-group-shipped-components-under-one-source-root.md) makes
  `hardviz/` list the shipped components; library crates beside them would
  blur that list.
- **Feature crates nested under `hardviz/core/<name>/`.** Existing
  `hardviz/core/**` path filters would keep matching, but `hardviz/core/`
  would stop being one self-contained project root, which ADR 0032 requires
  of every component directory.

## Consequences

- Cargo rejects a dependency that is not declared, so a new edge between
  parts appears as a manifest change in review, and a cycle does not compile.
- The sensor service stops compiling code it does not run. Each slice
  records the dependency tree it removes.
- Items used across crates become `pub`, so `pub(crate)` no longer hides them
  from other parts of the Tauri-independent layer.
- Every new crate needs CI wiring (path filters, clippy, nextest and
  cargo-mutants package lists), scoped guidance and an owner README.
- Import paths in the App change with each slice.
- Build time and binary size are not claimed to improve. Measure with
  `cargo build --timings` before stating either.
