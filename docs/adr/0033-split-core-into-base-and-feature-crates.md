# Split Core into a Base Crate and Feature Crates

Status: accepted

Tracking issue: [#2924](https://github.com/shm11C3/HardwareVisualizer/issues/2924).

Implementation status: complete. Slice 1 landed in
[#2926](https://github.com/shm11C3/HardwareVisualizer/pull/2926) and slice 2
in [#2930](https://github.com/shm11C3/HardwareVisualizer/pull/2930). The
planned third slice, the sensor-service host, was measured before it started
and dropped (see [Migration](#migration)). This record refines the
crate layout of [ADR 0002](0002-core-app-split.md) and amends rule 3 of
[ADR 0032](0032-group-shipped-components-under-one-source-root.md) for Core;
the Core / App ownership split itself is unchanged.

In every diagram, an arrow points from the code that imports to the code it
imports.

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

```mermaid
flowchart LR
  subgraph core["hardviz-core on develop"]
    collector["collector"] <--> persistence["persistence<br/>infrastructure::database"]
    persistence --> providers["infrastructure::providers"]
    platform["platform"] <--> ipc["sensor_service::windows<br/>client, security, host"]
    platform <--> providers
    ipc --> providers
    platform --> setup["external_component_setup"]
  end
  app["App"] --> core
  service["hardviz-sensor-service"] -->|uses only| ipc
  service -.->|compiles| core
```

`collector` and `persistence` import each other through Live Storage Health
and `ProcessGpuCollector`. External Component Setup status, run and refresh
are platform trait methods: the App calls them through `PlatformFactory`, and
the Windows platform runs the download and extraction code itself.

The privileged Windows sensor service therefore compiles all of Core. For
`x86_64-pc-windows-msvc`, measured with `cargo tree --prune`:

| Normal dependency tree of `hardviz-sensor-service` | Packages |
| -------------------------------------------------- | -------: |
| `develop`                                          |      191 |
| without `sqlx`                                     |      157 |
| also without `reqwest`, `rustls` and `zip`         |       90 |

`btleplug`, used only by the SwitchBot BLE provider, is 11 of the 157. ADR
0029 already forbids the service from downloading or installing components,
yet its binary contains that code.

## Decision

1. **Split by dependency, privilege and process, not by function.** A part
   leaves `hardviz-core` only when its external dependencies, its privilege or
   the process it runs in differ from the rest of Core, and a measurement
   shows what leaving removes. Two parts qualify:

   | Part                                                                                                                                                                                     | Moves to                  | Why it is separate                                                                                                                                                        |
   | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | Persistence: SQLite and DuckDB engines, dispatch boundary, migration execution, Hardware Archive, Storage Health Record and cooling rollup workers and queries, `duckdb-archive` feature | `hardviz-persistence`     | `sqlx` and DuckDB; ADR 0025 later removes SQLite from this crate alone                                                                                                    |
   | External Component Setup status, download, extraction, installation and refresh                                                                                                          | `hardviz-component-setup` | `reqwest`, `rustls` and `zip`; runs only in the App binary (the Settings action, and the installer setup and upgrade refresh of ADRs 0024 and 0026), never in the service |

   The sensor-service host and server run in one process only, but moving
   them out removes nothing, so they stay (see [Migration](#migration)).

   The crate that persists Storage Health Records is not named `archive`:
   [CONTEXT.md](../../CONTEXT.md) keeps the Storage Health Record distinct from
   the Hardware Archive.
2. **`hardviz-core` stays the base crate.** It keeps everything else (models,
   the EventBus, settings, the Platform Layer and providers, the collector, the
   sensor-service client, protocol, host and server, and shared domain functions such as the
   Storage Health device identity) and depends on no other workspace crate. The App is the composition root and
   imports each crate directly; `hardviz-core` does not re-export them. A
   feature crate depends on `hardviz-core` and only on the feature crates its
   README lists, without cycles.

   ```mermaid
   flowchart TD
     app["hardware_visualizer<br/>App, composition root"] --> persistence["hardviz-persistence<br/>sqlx, DuckDB"]
     app --> setup["hardviz-component-setup<br/>reqwest, rustls, zip"]
     app --> core
     persistence --> core["hardviz-core<br/>base crate, no workspace dependencies"]
     setup --> core
     service["hardviz-sensor-service<br/>binary"] --> core
   ```

3. **Feature crates live inside Core's directory.** This amends ADR 0032
   rule 3 for Core: `hardviz/core/` holds the Core crates rather than a single
   project root, so its path filters, `hardviz/core/AGENTS.md`, formatter
   configuration and existing source paths cover every Core crate.

   ```text
   hardviz/core/
   ├── Cargo.toml, src/     hardviz-core (base crate)
   ├── persistence/         hardviz-persistence
   └── component-setup/     hardviz-component-setup
   ```

4. **"Core" still names the Tauri-independent layer**: every crate under
   `hardviz/core/`. The [ADR 0002](0002-core-app-split.md) rules apply to each
   of them: no `tauri`, `specta` or `tauri-specta` dependency, raw facts only,
   App adapters own presentation and delivery.

## Migration

Each slice is one PR that changes no behavior and leaves CI green. A part
moves out only when nothing left in `hardviz-core` uses it; a shared type or
function it needs moves into the base crate first.

```mermaid
flowchart LR
  subgraph before["hardviz-core before the split"]
    p["persistence/<br/>infrastructure/database/"]
    s["external_component_setup<br/>status, run, refresh"]
    rest["everything else"]
  end
  p -->|slice 1| P["hardviz-persistence"]
  s -->|slice 2| S["hardviz-component-setup"]
  rest -->|stays| C["hardviz-core"]
```

1. **Persistence.** The integration tests and the `duckdb-archive` feature
   move with it. The only inbound edge, the Storage Health device identity and
   SMART attribute helpers that Live Storage Health uses, moves into the base
   crate first.
2. **Component setup.** Status, run and refresh leave the platform traits, and
   the App calls the new crate directly from both entry points it has today:
   the Settings action and the command-line mode the installer runs for setup
   and for the automatic refresh on MSI upgrades (ADR 0026). As platform
   methods they would keep the download stack in every binary that uses the
   platform. The setup plan, result types and module-file checks that the
   PawnIO provider uses stay in the base crate.

Each slice re-measures its claim before it starts. If a measurement changes
what a slice is for, revise this record instead of building it as planned.

A third slice was planned to move the sensor-service host and server into the
`hardviz-sensor-service` binary, the only process that runs them. Measured
before it started, it removes no dependency: the named pipes, `getrandom` and
the `windows` Services feature they use are also used by the client, its
security checks and settings, which stay in the base crate, so the service
tree stays at 90 packages. The server also drives the service's samplers
(`Providers`, `CoreTemperatures`), which are visible only inside
`sensor_service::windows`, and Core-private pipe security helpers. Moving the
server out would make them `pub`, and App code could then start the privileged PawnIO samplers
that ADR 0029 confines to the service. Moving the samplers with it would make
clean-room PawnIO items `pub` instead. The slice was dropped.

Not planned, each with the condition that would reopen it:

| Part                                   | Why it stays in `hardviz-core`                                                                                                                                                                                                     | Reopen when                                                                                                    |
| -------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| Collector and monitoring state         | No dependency of its own, and the App always runs it. Inside the base crate nothing imports `collector`, so moving it would be mechanical, but `hardviz-persistence` would then depend on its new crate for `ProcessGpuCollector`. | A binary needs Core without the collector and the collector costs something there                              |
| Platform implementations and providers | The service runs them, so a separate crate removes nothing from it                                                                                                                                                                 | A binary needs the platform traits without the implementations                                                 |
| Sensor-service host and server         | Moving them into the service binary removes no dependency, and their calls into the service's samplers would become `pub` API that App code could call                                                                             | The server needs a dependency the App should not compile, or the samplers can move without widening Core's API |
| Sensor-service protocol and framing    | They need only `serde` and models                                                                                                                                                                                                  | A consumer outside Core needs them                                                                             |
| SwitchBot BLE provider                 | `btleplug` is 11 of 157 packages after slice 1 and, by the same pruning, 13 of 90 after slice 2                                                                                                                                    | The service tree measured after slice 2 shows that share matters                                               |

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
  dependency cost, such as the collector, and the BLE provider. The App
  likewise still compiles the service host and server, though it never calls
  them.
- Items used across crates become `pub`, so `pub(crate)` no longer hides them
  from other Core crates.
- A new crate needs its package in the CI clippy, nextest and cargo-mutants
  lists and an owner README; path filters and scoped guidance under
  `hardviz/core/` already cover it.
- Import paths in the App change with each slice.
- Build time and binary size are not claimed to improve. Measure with
  `cargo build --timings` before stating either.
