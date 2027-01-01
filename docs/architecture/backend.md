# Backend Architecture

This document describes the current backend shape after the Core / App split.
The backend is split into the Tauri App crate and the Tauri-independent Core
crates:

- `hardviz/core/` (`hardviz-core`): Tauri-independent hardware collection, platform
  access, settings consumed by Core, and shared data models. It is the base
  crate and depends on no other workspace crate.
- `hardviz/core/persistence/` (`hardviz-persistence`): SQLite and native
  DuckDB persistence, the database dispatch boundary, and the persistence
  workers. It depends on `hardviz-core`.
- `hardviz/core/component-setup/` (`hardviz-component-setup`): External
  Component Setup status, download, installation and refresh. It depends on
  `hardviz-core`, and only the App depends on it.
- `hardviz/core/product-analytics/` (`hardviz-product-analytics`): Product
  Analytics consent, counters, State Flags, batches and upload. It depends on
  `hardviz-core`, and only the App depends on it.
- `hardviz/mcp/` (`hardviz-mcp`): the local MCP server and the HardvizAPI query
  types ([ADR 0039](../adr/0039-hardviz-api-and-local-mcp-server.md)). It depends
  on no other workspace crate. Nothing depends on it yet.
- `hardviz/app/` (`hardware_visualizer`): Tauri app boundary, commands, App-side
  services, event adapters, UI-only settings, lifecycle, plugins, and Tauri
  runtime wiring.
- `hardviz/gpui/` (`hardviz-gpui`): the interface rebuilt with GPUI. It calls
  the Core crates directly, does not depend on the App, and is not shipped yet.

[ADR 0033](../adr/0033-split-core-into-base-and-feature-crates.md) splits a part
of Core into a feature crate at `hardviz/core/<name>/` only when its
dependencies, privilege or process differ from the rest. "Core" names every
Tauri-independent crate under `hardviz/core/`.

Use this document together with:

- [`hardviz/core/README.md`](../../hardviz/core/README.md)
- [`hardviz/core/persistence/README.md`](../../hardviz/core/persistence/README.md)
- [`hardviz/core/component-setup/README.md`](../../hardviz/core/component-setup/README.md)
- [`hardviz/core/product-analytics/README.md`](../../hardviz/core/product-analytics/README.md)
- [`hardviz/mcp/README.md`](../../hardviz/mcp/README.md)
- [`hardviz/app/README.md`](https://github.com/shm11C3/HardwareVisualizer/blob/v1.x/hardviz/app/README.md)
- [`hardviz/gpui/README.md`](../../hardviz/gpui/README.md)

## High-Level Flow

The main dependency direction is:

```text
Frontend
  -> Tauri commands (`hardviz/app/src/commands`)
  -> App services / Core APIs (`hardviz/app/src/services`, `hardviz_core::*`,
     `hardviz_persistence::*`)
  -> Core collector / platform (`hardviz/core/src/*`) and persistence
     (`hardviz/core/persistence/src/*`)
  -> Core's database dispatch boundary (`database/dispatch.rs`)
  -> OS APIs, system providers, and SQLite or a native DuckDB database
```

Realtime sensor updates use a separate event flow:

```text
Core collector
  -> `hardviz_core::event_bus::EventBus`
  -> App adapters (`hardviz/app/src/adapters`)
  -> Tauri events
  -> Frontend listeners
```

## Workspace Layout

```text
hardviz/core/src/
├── collector/             # Sampling loop, history store, monitor controller
├── enums/                 # Core-level error, hardware, and settings enums
├── event_bus.rs           # In-process broadcast bus for MetricsSnapshot
├── models/                # Core data models, including MetricsSnapshot
├── monitoring/            # Monitoring state types
├── platform/              # Platform traits, factory, and OS implementations
├── providers/             # OS / vendor / system providers
├── settings/              # Core-consumed settings subset
├── storage_health.rs      # Storage Health device identity and SMART values
└── utils/                 # Core helpers and logging macros

hardviz/core/persistence/src/
├── database/              # Dispatch boundary, SQLite and native DuckDB access
└── *.rs                   # Archive, preflight, cleanup, storage health and
                           # cooling rollup workers and queries

hardviz/app/src/
├── adapters/              # Core EventBus subscribers -> Tauri event/tray output
├── app/                   # App startup helpers
├── commands/              # Tauri command handlers and tauri-specta bindings
├── database/              # Ordered schema migration definitions and DB paths
├── enums/                 # App-side enums exposed at the Tauri boundary
├── identity/              # App identifier, product name, version and data directory
├── lifecycle.rs           # Window close / second instance / run event handling
├── models/                # App-side DTOs with specta/tauri-specta types
├── services/              # App-side business logic and Core API wrappers
├── tray/                  # Tray widget UI/runtime code
├── utils/                 # Domain-neutral helpers (color, logger setup)
└── workers/               # Handles for background controllers/adapters
```

## Crate Responsibilities

### `hardviz-core` (`hardviz/core/`)

Core owns code that does not need a Tauri context:

- sampling CPU, memory, GPU, process, and related hardware metrics;
- keeping realtime history in `collector::HistoryStore`;
- publishing `MetricsSnapshot` values through `event_bus::EventBus`;
- defining platform traits and OS-specific platform implementations;
- using providers for OS, vendor, kernel, and system data;
- reading settings that affect Core behavior, and merging them into the
  document the App writes.

Core must not depend on Tauri. This boundary is enforced by
`hardviz/core/Cargo.toml`: adding `tauri` there is a design violation. It must
not depend on a feature crate under `hardviz/core/` either.

### `hardviz-persistence` (`hardviz/core/persistence/`)

Persistence owns the code that stores and reads history without a Tauri
context: the SQLite pool and migration execution, the native DuckDB runtime,
the dispatch boundary, and the Hardware Archive, Storage Health Record and
cooling rollup workers and queries. The same no-Tauri rule applies to its
manifest.

### `hardviz-component-setup` (`hardviz/core/component-setup/`)

External Component Setup ([ADR 0024](../adr/0024-external-component-setup.md))
reads the installed state of a component and, in an elevated process, downloads
the pinned release, runs the installer and places or refreshes module files.
The plan, the status and result types and the module-file classification stay
in `hardviz-core`, because the PawnIO provider checks module files against the
same catalog. Only the App depends on this crate, so the download stack
(`reqwest`, `rustls`, `zip`) stays out of the sensor service.

### `hardviz-product-analytics` (`hardviz/core/product-analytics/`)

Product Analytics ([ADR 0028](../adr/0028-opt-in-product-analytics.md)) records
nothing without consent. This crate holds the consent rules, the vocabulary of
events and flags, the daily counters and State Flags, the sealed batches and
the upload. Each interface of the product supplies its settings and
hardware facts through the ports of `AnalyticsService`. The upload stack
(`reqwest`, `rustls`) stays out of the sensor service.

### `hardware_visualizer` (`hardviz/app/`)

The App crate owns code that needs Tauri, frontend bindings, or UI-level state:

- registering Tauri commands and generating TypeScript bindings through
  `tauri-specta`;
- holding Tauri `State`, `AppHandle`, windows, plugins, and lifecycle hooks;
- converting Core events into frontend-visible Tauri events;
- applying presentation settings at the App boundary, such as temperature unit
  conversion;
- owning UI-only settings such as theme, language, graph display options,
  background image choices, tray widget settings, and close-to-tray behavior;
- defining the ordered SQL migration set supplied to Core at startup;
- holding worker/controller handles so shutdown can terminate background work.

When Close to Tray is enabled, closing the main window and exiting the process
are different lifecycle events. Code that starts, stops, flushes, or cleans up
workers must key off the process/App shutdown path when it needs finalization,
not merely the window-close path.

On Windows, the normal app obtains PawnIO readings through the MSI-bundled
LocalSystem sensor service. A Core Windows client authenticates a local named
pipe against the running SCM service; Core providers in that service own only
privileged sensor sampling. The app retains ordinary collection, ACPI fallback,
EventBus, settings and the sole archive database owner. Service loss preserves
partial monitoring and never automatically elevates the app. See
[ADR 0029](../adr/0029-windows-sensor-service.md) and the
[Design Doc](../design/windows-sensor-service.md).

Elevated Startup Mode remains an explicit App-owned preference for existing
users and other privileged capabilities. When enabled, it restarts the whole
Tauri process elevated. Installing the sensor service does not change it;
The existing Settings startup toggle controls normal startup, applied on the next
normal launch. Core is a library, so it cannot change a process token merely
by moving work onto a thread.

On Windows, process startup claims a same-user, session-local Open event before
reading settings or opening a database. Another launch signals that event and
exits. After Tauri setup, the resident App listens and routes the signal through
`restore_main_window`, which also serves the tray Open action. This early
check keeps a second process out of the database startup path and permits a
normal-integrity launcher to reopen an elevated resident without another UAC
prompt. The existing single-instance plugin remains for older binaries; see
[ADR 0007](../adr/0007-elevated-startup-mode.md) for the compatibility limit.

## Layer Responsibilities

### Commands (`hardviz/app/src/commands/`)

Commands are the frontend-facing IPC boundary.

Responsibilities:

- validate and normalize command inputs;
- call App services or Core APIs;
- return frontend-friendly DTOs and errors;
- participate in `tauri-specta` command collection for generated TypeScript
  bindings.

Commands should not contain sensor collection logic, OS access, long-running
worker logic, or database schema decisions.

### App Services (`hardviz/app/src/services/`)

App services coordinate command-level use cases.

Responsibilities:

- wrap Tauri plugins or App-only state;
- call Core APIs where hardware data or persisted Core behavior is needed;
- keep Tauri-specific DTO conversion out of Core;
- handle UI-owned settings and presentation behavior.
- contain a mix of thin Core wrappers and App-owned services. See
  [`hardviz/app/README.md`](https://github.com/shm11C3/HardwareVisualizer/blob/v1.x/hardviz/app/README.md) for App crate details.

### App Adapters (`hardviz/app/src/adapters/`)

Adapters subscribe to Core outputs and translate them into App outputs.

Known adapters:

- `window.rs`: receives `MetricsSnapshot` from `EventBus`, converts it into
  `HardwareMonitorUpdate`, applies the user's temperature unit, and emits the
  Tauri event.
- `tray.rs`: subscribes to the same Core event bus for tray-related output.

Core should publish data; adapters decide how that data is exposed to Tauri.

### Core Collector (`hardviz/core/src/collector/`)

The collector owns realtime sampling and history.

Responsibilities:

- periodically sample system and GPU metrics;
- update `HistoryStore`;
- publish snapshots through `EventBus`;
- run under a Tokio runtime handle supplied by the App crate.

The collector does not emit Tauri events directly.

### Core Platform (`hardviz/core/src/platform/`)

The platform layer abstracts OS-specific hardware access.

Responsibilities:

- define common hardware access traits in `traits.rs`;
- create the current OS implementation through `PlatformFactory`;
- keep OS-specific differences under `windows/`, `linux/`, and `macos/`;
- call providers or OS APIs as needed.

Current platform traits include memory, GPU, network, and motherboard access.

### Core Providers (`hardviz/core/src/providers/`)

Providers are the lower-level OS, vendor, and system data access used by Core.
See [`hardviz/core/README.md`](../../hardviz/core/README.md) for provider
details.

Database access lives in the persistence crate under
`hardviz/core/persistence/src/database/`.

Windows sensor providers that depend on external runtime components, such as
PawnIO and its CPU-specific module blobs, are documented in
[`windows-sensor-external-components.md`](windows-sensor-external-components.md).

### Persistence (`hardviz/core/persistence/`, `hardviz/app/src/database/`)

This section describes the current persistence implementation, which now runs
against one of two engines behind a single dispatch boundary.
[ADR 0019](../adr/0019-lossless-chunked-hardware-archive.md) records the
accepted lossless-history, retention, and recovery constraints that both
engines still have to satisfy. [ADR 0021](../adr/0021-hardware-archive-migration-lifecycle.md)
and the [storage design](../development/hardware-archive-storage-design.md)
record the earlier, superseded SQLite chunk migration proposal.
[ADR 0022](../adr/0022-prioritize-native-duckdb-archive-qualification.md)
selects one authoritative native DuckDB database after a verified conversion
as the accepted direction, the [DuckDB Design Doc](../design/hardware-archive-duckdb.md)
explains the structure and experiments behind it, and
[ADR 0025](../adr/0025-retire-sqlite-conversion-path-in-v2.md) records when the
SQLite backend and the conversion path are removed in a future major version.
[ADR 0030](../adr/0030-native-only-persistence-for-new-families.md) limits the
two-engine requirement to existing families: a persisted family added after it
is implemented on the native database only. While SQLite is authoritative, a
feature backed by such a family reports that it needs the native database,
instead of returning empty data: its dispatch function answers
`dispatch::NativeOnly::NeedsNativeDatabase`, as every build without
`duckdb-archive` does.
`duckdb-archive` is a default Cargo feature on `main`, so release builds
built from `main` compile with it today (PR #2224, merged); the latest
published release, v1.10.1, predates that change and does not include it.

Persistence is split:

- Core (`hardviz-persistence`) owns persistence workers and DB operations
  that are independent of Tauri, and the `dispatch` boundary every one of
  those consumers calls through instead of reaching either engine directly.
  Its `database/` module holds database initialization, `dispatch`, and,
  behind the `duckdb-archive` feature, `native_database` (the native DuckDB
  schema, conversion primitives, and the single-owner runtime).
- A durable selection record, not a per-call flag, decides which engine
  `dispatch` answers from. The record is written to the native database's own
  metadata first and a marker file beside it second, so the only crash window
  it leaves is repairable rather than ambiguous. `dispatch` re-reads that
  record only at App startup and whenever the App-owned lifecycle records a
  new selection; between those calls every consumer sees one consistent
  answer instead of racing a filesystem check.
- Exactly one process-local owner may hold the native database file open at a
  time. Opening it a second time in the same process is refused; this is
  enforced in-process because the OS file lock alone does not stop a second
  same-process opener on every platform.
- App owns the ordered migration definitions, resolves the source (SQLite)
  path, the native database path, and the marker path, and passes them to
  Core during startup.
- Core owns the database pool and executes the App-supplied migration set
  through `hardviz_persistence::database::migrate` when SQLite is
  still authoritative.
- Core owns the native schema definition
  (`hardviz/core/persistence/src/database/native_schema.rs`), so that every
  interface that opens the database uses one definition:
  `NATIVE_SCHEMA_VERSION`, the version 1 baseline DDL, the SQLite-sourced
  tables, the native-only tables (ADR 0030) and the ordered upgrade steps
  after the baseline. `native_database` executes it: fresh creation
  and conversion run the baseline and then every step, so all three paths
  produce one schema, and conversion creates native-only tables empty and
  leaves them out of the copy, the reconciliation and the row counts.
- The `v1.x` branch has its own copy of the native schema definition, which a
  change on `main` does not update. Both versions open the same database, so a
  schema version must mean the same step on both branches: cherry-pick the step
  with its number, in order, and never use a number for something else.

Startup flow:

1. App resolves the source, native database, and marker paths. If the
   selected native database records an older schema version than this
   build, App upgrades it first
   (`native_lifecycle::prepare_native_startup`). It takes the file's
   in-process open claim before reading anything, then plans from the
   version the database records, as long as that version is on this build's
   upgrade chain and the marker agrees with the database or is behind or
   missing in the ways the marker repair closes; a marker ahead of the
   database or disagreeing on the source facts is left to inspection. One
   DuckDB transaction runs the missing steps, adds the native-only identity
   rows and records the new version, then the file is checkpointed and the
   marker rewritten for the final version. The database is written before
   the marker, as in selection; an interruption between them leaves a marker
   behind the database, which inspection reports as repairable and the
   startup marker repair closes, or which a later build's upgrade continues
   from. The upgrade runs before the Hardware Archive Retention Period
   default is derived, because an unupgraded database reads as a version
   mismatch, which would take the SQLite default; once an upgrade was
   planned, the native default applies even if it failed. A failed upgrade
   rolls back and is reported as action required. The upgrade is one-way: a
   build that predates it stops on the upgraded database with the existing
   version-mismatch report, and the data is kept. If an earlier
   build finished a conversion file but never selected it, and this build has
   raised the schema version since, App moves that file to a
   `hardwarevisualizer-native-backup-*` folder, so SQLite is authoritative
   again and the conversion starts over. App then inspects the durable
   selection record.
2. On a genuinely fresh install (no source, native database, or marker file
   exists yet), App creates and durably selects a native database directly;
   a fresh install never starts on SQLite.
3. Otherwise, when SQLite is still authoritative, App initializes Core's DB
   location, checks schema compatibility through Core preflight, and supplies
   the ordered migration definitions to Core's migrator when the DB is
   compatible.
4. App tells Core's dispatch boundary which engine is authoritative
   (`dispatch::init` then `dispatch::reobserve_authority`), so every
   consumer answers consistently from that point on. The same decision is
   managed on the App's lifecycle owner before Tauri creates a window, so a
   command never reports an engine startup did not decide (#3316).
5. DB-dependent Core workers start only when startup preflight (SQLite path)
   or the dispatch boundary (native path) allows it. When SQLite preflight
   fails and the user continues anyway, those workers stay stopped and
   conversion is refused for the rest of that session, since it would copy
   from a schema this build could not verify (#2269).
6. On a later boot that finds the native database already authoritative and
   verified, App retires the SQLite source in place (renamed with a
   `.retired` suffix) rather than deleting it. Only the user removes that
   copy, from Settings, and App refuses unless the native database is selected
   and still answers.

### Converting an existing SQLite archive to native

Converting an existing SQLite-backed install to the native database is driven
by an App-owned lifecycle owner (`hardviz/app/src/app/native_conversion.rs`,
on `main`) and is never started automatically; it begins only when the user
starts it through its Tauri commands (#2136). While SQLite is authoritative, a
dialog after each app update, and a week after the last answer, announces that a
later 1.x release will require the conversion and states the free space it needs
([ADR 0025](../adr/0025-retire-sqlite-conversion-path-in-v2.md)).
Settings offers the same action at any time. The lifecycle owner tracks one
of five states while a conversion is in flight: SQLite still authoritative,
a previous attempt left recoverable state, a conversion actively running
(itself stepping through preflight, candidate build, finalize, pause writers,
reconcile, select, and resume writers), the native database authoritative, or
action required because the owner refused to guess at an inconsistency. SQLite
writers are paused only around the final reconciliation and selection, so rows
written to SQLite after that reconciliation captured its candidate are never
silently dropped. Selecting the native database is the one step that cannot be
undone by deleting a file: from that point the native database, not SQLite,
holds the rows the application writes.

After a daily expiry pass deletes rows past the Hardware Archive Retention
Period, Core issues one explicit checkpoint on the native database if it is
the currently selected backend (a no-op on SQLite); this keeps the write-ahead
log small without paying the cost of the engine's own threshold checkpoint
landing mid-write.

Hardware Archive rows summarize one-minute windows of CPU, memory, GPU, and
process metrics, including available CPU and GPU temperatures, per-GPU core and
memory clocks, and platform-reported CPU, GPU, ANE, and package power draw.
Missing temperature, clock and power readings remain unavailable rather than
becoming zero. The
Hardware Archive Retention Period is controlled by
`hardwareArchive.retentionDays`. The key is written only for a value the user
chose; when it is absent, the default for the current database authority is
resolved at each startup and never persisted. The `scheduledDataDeletion` flag
controls whether cleanup for records older than the Retention Period runs at
startup; it does not create a continuously scheduled deletion task. This was a
deliberate simplification from the period before close-to-tray/background
execution was a supported app behavior, when the app was not expected to stay
running continuously.

Ambient Temperature Readings are archived beside those rows in
`AMBIENT_ARCHIVE`, one row per ambient Sensor Source Label per minute, so more
than one environmental sensor can contribute to the same minute. Core owns the
`EnvironmentalSensorProvider` abstraction
(`hardviz/core/src/providers/environmental.rs`) and knows nothing about
any vendor or transport: a provider caches whatever its transport last
delivered, and the archive tick polls that cache without blocking. The Ambient
Reading Freshness Window is five minutes
(`environmental::AMBIENT_READING_MAX_AGE_SECONDS`) - long enough that ordinary
BLE advertisement loss does not punch holes in the archive, short enough that a
sensor which stops reporting stops producing rows instead of freezing its last
value across hours. A minute with no fresh reading has no ambient row, and one
quiet sensor never suppresses another. Ambient rows carry the archive tick's
timestamp so they join the Hardware Archive row for the same minute, and they
age out on the same `hardwareArchive.retentionDays` cycle as the rows they
explain.

Which device an ambient source reads is the user's choice, never the app's.
Three SwitchBot devices in one room were observed reading between 25.2 °C and
27.3 °C - a 2 °C spread, close to half the 5 °C rise Cooling Insight reports as
a mild sustained rise - so adopting whichever advertised first picked the number every
Thermal Delta is measured against by luck, and picked differently on each
launch. The settings screen lists every device the radio is hearing with its
current reading (`get_ambient_sensor_candidates`), nothing is archived until one
is selected, and the selection is stored as that device's Bluetooth address.

That choice also settles what happens when the machine and the sensor part
company - a laptop carried to another room, or a sensor moved. The advertisement
simply stops arriving, the cached reading passes the Ambient Reading Freshness
Window, and those minutes have no ambient row and therefore no Thermal Delta.
The source is reported stale rather than substituted: a reading from a sensor in
a different room would be a confident wrong answer, and no reading is the honest
one. No signal-strength rule is involved, and none is needed.

`getAmbientArchiveSeries`
(`archive_queries::select_ambient_archive_series`) reads that archive back for
Cooling Insight's short-window timeline, bucketed on the same grid as the CPU,
power and fan series. Each bucket carries the ambient average _and_ the paired
Thermal Delta, because the pairing rule below is normative and a caller handed
only the two averages could not obey it: two CTEs collapse each side to one
value per archived minute before the join, and the outer query averages the
per-minute differences. The response also names the Sensor Source Labels that
contributed to the window. There is no long-range equivalent -
`cooling_thermal_delta_daily_summary` stores each source's per-band Thermal
Delta and coverage but no ambient temperature - so the 90-day and 1-year routes
report the ambient capability as unknown rather than drawing a lane or claiming
that no sensor exists.

The provider contract is deliberately availability-based rather than
connection-based: the first concrete provider reads passive BLE advertisements
and never establishes a connection, so a link concept has no shared meaning.
A provider reports only its Sensor Source Label and its latest reading; the
registry derives Ambient Sensor Availability and the last-success timestamp for
the Cooling Insight data-state panel. Both the panel status and the rows to
write come from one evaluation per provider, so they share the same eligibility
rule: `Available` means the archive will attempt a row for that source this
minute, not that a row necessarily reached the database - the insert itself can
still fail and is logged when it does. A reading that cannot be archived at all
(no Sensor Source Label, a non-finite temperature, or a label another provider
already claimed this minute) reports as unavailable and does not advance the
last-success timestamp, so a "fresh success" the archive rejected is never
shown. The freshness window is bounded in both directions: readings stamped
more than `AMBIENT_READING_MAX_FUTURE_SKEW_SECONDS` (60 s) ahead of the tick are
refused, so a clock rewind cannot leave one reading permanently fresh.
Transport-specific causes such as an unavailable radio or a stopped scan stay
inside the concrete provider and surface only as readings that stop arriving.

The first concrete provider is the SwitchBot Meter
(`hardviz/core/src/providers/switchbot_meter/`). It is split so only the
radio is platform-gated: `advertisement` decodes service-data bytes into a
reading, `provider` caches the newest one and answers the polling contract, and
both are portable and unit-tested from fixed byte strings on every platform.
Only `scan`, which drives a Windows BLE advertisement watcher through
`btleplug`, is `#[cfg(target_os = "windows")]`. The decode covers Meter
(device type `0x54` / `0x74`) and Meter Plus (`0x69`), whose layout and formulas
come from SwitchBot's published BLE documentation
(`OpenWonderLabs/SwitchBotAPI-BLE`, `devicetypes/meter.md`). The Outdoor Meter
is not decoded: the same document marks its layout unofficial.

The provider never connects, pairs, bonds, or writes to a meter, and there is no
SwitchBot account, cloud API, or outbound request; it reads what the device
already broadcasts. The meter publishes its service data in the scan response,
so btleplug's Windows backend runs the WinRT watcher in active scanning mode —
the radio does transmit scan requests, even though no device state is changed.
A payload whose byte 0 encryption bit is set is refused rather than decoded: its
remaining bytes are ciphertext, and ciphertext yields a perfectly plausible room
temperature whenever its low nibble lands in 0-9, which nothing downstream could
later tell from a real reading.

One Sensor Source Label has to mean one physical sensor, or every Thermal Delta
derived from it blends two rooms. The provider therefore answers for exactly one
device, and which device that is is persisted as
`environmentalSensors.switchbotMeterDevice` — the device's Bluetooth address
as twelve lowercase hex digits, the one form both the Meter path (from the
radio's peripheral id) and the Hub path (from the payload) produce. The
command that stores a choice normalizes to that form and refuses anything
else; a stored value in any other form, including the transport `Debug` string
an earlier build wrote, reads as "nothing chosen". The provider is built at
startup from the stored choice and switched in place when the user picks
another device: the cached reading is dropped with the old device so the next
archive tick cannot write it under the new label, and frames from the previous
device are refused from then on. A chosen meter that is out of range reports
unavailable rather than falling back to another one. The label carries a short
handle of the device (`SwitchBot Meter (a1b2)`), so a change of device starts
a visibly separate archive series instead of continuing an existing one.
Turning the setting off clears the choice.

The ambient registry is built once, in `setup_environmental_sensors`
(`hardviz/app/src/lib.rs`), inside the `hardware_archive.enabled` branch: ambient
readings ride the archive's one-minute tick, so with the archive off there is
nowhere for a reading to go. Registration is gated on the Core-owned
`environmentalSensors.switchbotMeterEnabled` preference, which defaults to
**off** — every other source this app reads is inside the machine, and this one
turns on a radio and listens to the room. Because the registry is read-only
after startup, toggling the preference takes effect on the next launch, and the
settings screen raises the existing restart notice; choosing a device does not,
since the provider is rebound in place. While Hardware Archive is off the scan
never starts, and the settings screen says so instead of offering an empty
list. A machine with no Bluetooth
adapter, a disabled radio, or a refused scan logs once and produces no readings;
it is not surfaced as External Component Guidance, because Ambient Sensor
Availability already reports the same fact where the user is looking for it.

Process Insight data is a sampled and ranked summary derived from realtime
process observations. It is not a complete process audit log, and persistence
code should preserve that expectation unless a new feature explicitly changes
the product contract.

Each minute the archive ranks apps, not processes (#3312). It adds up the
processes of one exact name and takes the top five names each by CPU, memory and
GPU. Of a chosen name it stores the largest processes until they hold 95% of its
use, up to 1000 for CPU and GPU and up to five for memory. Only a parallel build
comes near 1000: Activity adds up these rows, so a low limit would hide a build
of many short compilers. CPU usage, and memory for the ranking, are averaged
over the whole minute, not only over the part in which the process ran, so the
short-lived processes of a build do not add up to more than the machine used.
The stored memory is the average while the process ran. The sum of a name's
stored memory is therefore not its use: it leaves out the processes after the
fifth, and it counts processes that ran one after another as if they had run
together. Linux threads are left out, because
their process already includes them. `PROCESS_STATS.execution_sec` is 0 when the
running time could not be read; a view shows that as unknown. Minutes archived
before this change were ranked per process, also by running time, and leave out
processes that ran for more than 30 days.

The `process_usage` module of `hardviz-persistence` answers which app used the PC
over a period (#3312): one record per name, and on request one per PID of a name.
It adds up each minute first and then the minutes. An app is ordered by its CPU
use added up over the period, given in minutes of the whole CPU, so three hours
at 40% come before one minute at 60%. Averages cover only the minutes in which the
app was recorded, and the record says how many those are. An app's memory in a
minute is the sum of the stored processes that had run for at least a minute,
because those were there together, or the largest single process if that is more.
GPU use counts as 0 only in a minute with a `PROCESS_GPU_COVERAGE` row and is
otherwise left out. It reads one day at a time, as an Archive Export does, because
the grouping of a year does not fit into the memory limit of the native
connection. The read is native-only.

Per-process GPU usage is the first native-only family (ADR 0030, #2720),
added by native schema version 2. `PROCESS_GPU_STATS` holds one row per
archived process that had GPU readings in an archive minute, written in the
same cycle as that minute's `PROCESS_STATS` rows and stamped with the same
timestamp text, so the Process identity ADR 0019 keeps - the stamp with
`(pid, process_name)` - pairs the two. `gpu_usage` is the minute's
time-weighted average in percent, summed across every GPU and engine, so it
may exceed 100 and 0 is a real reading; `covered_seconds` is how much of the
minute the readings covered. A range query weights each minute by that
coverage and also reports the earliest recorded row, so a view can tell a
range before GPU recording began from one in which nothing used the GPU. The
rows expire with `PROCESS_STATS` under the same Hardware Archive Retention
Period and the same byte-wise timestamp rule. While SQLite is authoritative,
the dispatch family's writes are no-ops, `available()` is false, and its read
answers `NativeOnly::NeedsNativeDatabase`.

A process with no `PROCESS_GPU_STATS` row had no reading, which alone does not
say whether it used no GPU or collection was not working. Native schema version
8 (#3169) adds `PROCESS_GPU_COVERAGE`: one row per archive minute in which
per-process GPU collection read at least one process, holding the seconds it
did, in the same transaction and under the same stamp as that minute's GPU
rows. Within a minute that has a coverage row, an archived process without a
GPU row used no GPU; a minute without one leaves GPU use unknown. The collector
reports those seconds with each snapshot
(`BackgroundGpuUsage::collected_seconds`), counting only refresh intervals that
read a process. The coverage rows expire with `PROCESS_GPU_STATS`.

Workload Periods (#3162) are derived on read and stored nowhere.
`hardviz-persistence`'s `workload_period` module owns the rule: per archive
minute it sums the `PROCESS_STATS` CPU usage and the coverage-weighted
`PROCESS_GPU_STATS` usage of each process name, counts the minutes above the
thresholds, and joins one name's counted minutes across short gaps. The GPU
threshold is a fixed share. The CPU threshold is about one logical processor's
worth of time, because a fixed share of the whole CPU hides a program bound to
one thread of a many-thread CPU. The App passes the processor count from
`HistoryStore`, the one that normalizes process usage; the archive does not
record it, so minutes from before a CPU change are read with the new count.
A run is kept at five counted minutes, or at one heavy minute, because a fast
machine finishes a benchmark or a build in less. A heavy minute uses half of a
GPU, or reaches the heavy CPU threshold: 90% of one logical processor times the
processor count clamped to 1-4, and never less than 25% of the whole CPU. That
is 90% with up to four logical processors, 45% with eight and 25% from fifteen.
Both tests average GPU usage over the whole minute, so a few seconds of use do
not make a busy minute, but a period shows its own GPU usage the way Process
Insight does: averaged over the seconds the readings covered, leaving out a
minute without a reading instead of counting it as zero. The
native read then takes each period's machine-wide readings from
`DATA_ARCHIVE` and `GPU_DATA_ARCHIVE` between the stored stamps of its first
and last minute, in the same read transaction. Because the GPU family is
native-only, so is this read. In a minute whose GPU use is unknown, CPU usage
alone can make it count, and each period says whether the GPU use of all its
minutes was known. A minute is unknown before per-process GPU usage was first
recorded and, from the first `PROCESS_GPU_COVERAGE` row on, when it has no
coverage row; minutes archived before coverage existed keep the earlier rule,
under which every minute from the first GPU row on is known. A period inherits Process
Insight's limits: it is an observation at minute resolution, not a process
lifetime, and the summed usage covers only the archived processes.

An Archive Export (#3314) is `hardviz-persistence`'s `archive_export` module: it
writes the recorded minutes of a period to a CSV file. It reads one day at a
time on the read lane, so a long period does not hold back the screens, and
replaces the chosen file only when the new one is complete. Process names are
only in the process kind, which is its own file. The read is native-only,
because the export arrives with v2.0.0. The user starts it on the History tab of the
Insights Screen, for the period on screen. Stopping it leaves no file.

A Backup (#3314, [ADR 0042](../adr/0042-backup-and-restore-of-the-history.md)) is
`hardviz-persistence`'s `backup` module: a copy of the native database with one more
table for the settings document, the layout of the Performance panels, the app version
and the time. DuckDB makes the copy inside the live instance, on the read lane, so it is
one moment of the history, recording continues, and the screens wait. The
instance may write to nothing but its spill directory, so the copy is made there
and then moved to the chosen place.

Before a schema upgrade at the start of `hardviz-gpui`, `upgrade_with_backup` keeps the database as a
Backup beside it (`*-before-upgrade-*.duckdb`), because an older version cannot open
the upgraded one. Nothing has the database open then, so this is a file copy. The
newest one replaces the one before. When it cannot be made, the upgrade goes on, and
after an upgrade that leaves the history as it was the new one is removed again and
the upgrade tried once more, because the copy may have taken the room it needs. An
upgrade that fails after its commit keeps both. The Tauri app upgrades without a
Backup.

A restore first copies the backup, brings the copy to the current schema and
reads every value in it, so a damaged, foreign or newer file changes nothing. Then
the dispatch boundary closes the live owner, the database gets a backup label and
a second name (`*-before-restore-*.duckdb`), and the restored file is renamed over
the live name. That rename is the only step that decides which history is live.
The restored file takes over the origin the live metadata records (source schema
hash and row count), so the authority marker stays valid without being rewritten.
A history that cannot be opened has no live owner and cannot be labelled. For it,
`set_history_aside` moves its files, the marker last, into a folder beside them
(`*-unopened-*`) so that the app can start empty, and `restore_unopenable` does the
same and puts a checked backup in their place. When a file cannot be moved, the
others are put back. Both first try what a start does,
the schema upgrade and the marker repair, and refuse a history that then opens or
that 1.x has not converted yet.

Nothing but their names records what these steps leave beside the live database, so
`kept_histories` finds them by name, and `remove_kept_history` deletes only what it
finds.

The settings are the caller's to write. `settings_after_restore` takes them from
the backup except for the keys that belong to one PC, such as the room sensor,
elevated start and Product Analytics. The Storage Health identity key does come
from the backup: the drives in the restored history are recorded under it. The
app has to restart afterwards, because running workers hold the old settings.

`process_executables` (native schema version 10, #3283) holds the executable path last
seen for each archived process name, native-only like the reads that use it, so
a Workload Period can show the icon of a program that no longer runs. The
archive cycle that records a process looks up its path
(`hardviz_core::platform::process_executable`, Windows only for now) and writes
it only when it changed. The path describes a name, not a process record: the
Process identity ADR 0019 keeps is unchanged, and programs that share a name
share a path. It can contain the user name, so it stays in the local database
and is never logged or sent to the frontend, which receives only the icon. The
startup expiry pass deletes a path once `PROCESS_STATS` holds no record of its
name. The App reads the icon from the file when the Activity tab asks, so a
program that was uninstalled falls back to the generic icon.

Hardware Change records (#2543) are native-only too, added by native schema
version 5. `hardware_changes` holds at most one row per local calendar date:
the changed parts as comma-joined keys, an optional note and, since version 11,
an optional local time as `HH:MM`. The date is the
key because one marker per day is what Cooling Insight can draw, so a second
record on a recorded date adds its parts to that row and replaces its note and
time (`hardware_change::record`), and an edit cannot move a row onto another
row's date (`HardwareChangeRejection::DateTaken`). Moving a row to a free date
deletes and re-inserts it in one transaction. A date is recordable from the
oldest day `cooling_daily_summary` keeps (`COOLING_DAILY_SUMMARY_RETENTION_DAYS`)
to now, so a record never points at a day no Cooling Insight period can
show. The rows are user-entered, so no retention cleanup removes them, and
writes take the write permit like every other write: during a conversion they
answer `WritesPaused`. While SQLite is authoritative, reads and writes answer
`NativeOnly::NeedsNativeDatabase`.

Baseline Periods (#2544, [ADR 0034](../adr/0034-baseline-periods-after-hardware-changes.md))
are native-only too, added by native schema version 7. Each Hardware Change
starts a period, and the cooling baseline and the Thermal Delta Baseline
establish again from what follows it by the same rule. Every loader that
reads a baseline first filters its rows to the current period
(`baseline_period::load_current_period`, `CurrentPeriod::rows`), so neither a
baseline nor a recent window reaches back across the latest change. The row of
the change day covers the whole day, so it is replaced by the part after the
change, or left out when the time is not recorded. The period
before the first change keeps the single-row `cooling_baseline` and
`cooling_delta_baseline`; each later period pins its own row in
`cooling_period_baseline` and `cooling_period_delta_baseline`, keyed by the
change's date and written once like the single rows. Moving a change, or editing
the time of the latest one, deletes its rows in the same transaction, so its
period re-derives from the new moment. Editing the time of an earlier change
keeps its rows, because only the current period derives baselines;
deleting a change deletes its rows, and the period before takes over the
present with the baselines it pinned. The retention cleanup exempts every
period's pinned windows and every period's per-source first qualifying days.
While SQLite is authoritative there are no Hardware Changes, so every day
belongs to the first period.

The two parts of a change day are not stored. `change_day.rs` folds them from
the one-minute archive on every read, with the fold that writes the daily rows
(`cooling_rollup::fold_day`), so correcting a time needs no repair. The
retention cleanup therefore keeps the `DATA_ARCHIVE`, `FAN_ARCHIVE` and
`AMBIENT_ARCHIVE` minutes of every change day, also of one without a time, which
the user can still add. A change recorded after its minutes expired has two
empty parts, so its day counts for neither configuration. The part after a
change of today is used from tomorrow on, like any other day.

`period_temperature::load_period_temperatures` (#3459) reads the same periods as
a whole: the mean CPU temperature of each load band, weighted by minutes, and the
Thermal Delta from one ambient source for all periods. It leaves out the day of
each change and every day before the retention period, including the days the
cleanup exempts, and it reads no baseline. It is for the GPUI app; 1.x has no such
table.

Detected Changes are native-only too. `detected_hardware` (native schema version
12) keeps the name each part last reported: the processor brand string and the
baseboard's manufacturer and product, on macOS the model name. At every start
`detected_hardware::observe` compares them. A different name is kept with the one
before it and the time of that start, which is when recording with the new part
began. It is then suggested in Cooling Insight until the user records or
dismisses it. The first start only stores the names, a part that could not be
read is skipped, and a part that returns to its former name withdraws the
suggestion. While one waits, a further part only replaces the new name, and one
that the user recorded by hand is settled at the next start. The GPU is not
compared: it is no part of a Hardware Change, and an adapter can be missing for
reasons other than a replacement. Serial numbers are not stored.

The per-band power and fan rollups (#2543 slice 3) are native-only too, added
by native schema version 6. `cooling_band_power_daily_summary` holds the mean
CPU package power per CPU-load band per day, and
`cooling_band_fan_daily_summary` each fan's mean speed per band per day, each
with its minute count so several days combine. A minute's band is its own CPU
usage reading, and a fan reading counts beside the archive minute it was
stamped in. They are folded in the same pass and written in the same native
transaction as the other cooling projections of a day, and expire with them
after `COOLING_DAILY_SUMMARY_RETENTION_DAYS`. While SQLite is authoritative the
rollup writes nothing for them. On the native database a separate backfill
pass, decided before the shared catch-up runs, folds and writes only these
tables for the days after the latest one they cover, whenever the archive
holds a later completed minute the fold can file: CPU usage plus package power
or a fan reading stamped in the same minute. It never rewinds the shared
cursor, because re-rolling those days in full would overwrite the other
projections with whatever part of the oldest day the archive still holds. A
database a conversion just selected backfills them from the one-minute
archive this way.

Storage Health Records are intentionally retained separately from the
Hardware Archive. Dashboard display can use the latest record and recent
changes, while future historical views can keep following long-term storage
health even if short-window utilization archive settings are reduced.

The cooling daily rollup (`hardviz/core/persistence/src/cooling_rollup.rs`) derives one
`cooling_daily_summary` row per completed local day from the one-minute
Hardware Archive rows: CPU temperature avg/min/max per CPU-load band
(idle/low/mid/high) plus per-band sample-minute counts, the day's CPU package
power avg/min/max with its own sample-minute count, and a day coverage count.
Power is folded over the whole day rather than per band, and outside the band
gate: CPU power and CPU temperature are separate hardware capabilities, so
neither one's absence suppresses the other. It keeps its own fixed retention
window
(`cooling_rollup::COOLING_DAILY_SUMMARY_RETENTION_DAYS`, about 400 days),
independent of `hardwareArchive.retentionDays`, so Cooling Insight can show
90-day and 1-year trends without extending how long raw one-minute rows are
kept. A day with zero archived minutes has no row at all; a CPU-load band with
zero contributing minutes leaves its temperature columns absent, and a day with
no powered minute leaves its power columns absent - never zero. Its cleanup runs from the same `scheduledDataDeletion`-gated startup
site as the Hardware Archive cleanup (see ADR 0018).

The same pass folds the ambient-normalized thermal delta
(`ΔT = CPU package temperature − ambient temperature`) per CPU-load band into
`cooling_thermal_delta_daily_summary`
(`hardviz/core/persistence/src/cooling_thermal_delta_rollup.rs`): one row per ambient
Sensor Source Label per completed day, keyed by `(date, source)` exactly like
the fan rollup, each carrying that source's per-band ΔT and how many archived
minutes it paired with. **The pairing rule is normative: samples are paired
first and aggregated second.** Independently aggregated CPU and ambient
summaries must never be subtracted, because the two archives do not share a
sample set - ambient readings go missing independently of hardware minutes, so
subtracting summaries built over different sample sets produces a number
corresponding to no minute that was ever observed. The rule is enforced
structurally rather than by discipline: the rollup's own read JOINs
`AMBIENT_ARCHIVE` to `DATA_ARCHIVE` on the shared one-minute timeline, one row
per `(minute, source)`, so each sample the fold sees is already one archived
minute beside one sensor's reading for that same minute. A minute with no
ambient row from a source yields no ΔT for that source, never an interpolated
one.

Row-per-source is not a convenience; it is what keeps the ΔT honest. The rollup
briefly averaged every source into one per-minute ambient value, and that
collapse is wrong for the same reason the pairing rule exists: which sensor a
ΔT was measured against _is_ the measurement. Three sensors in one room were
observed about 2 K apart, close to half the 5 K rise Cooling Insight reports as
a mild sustained rise, so a per-day number that blends two placements is a ΔT no sensor
observed - and once the user switches the chosen sensor, a source-blind row
silently and irreversibly mixes the old placement and the new one, because
nothing on the row can say which minutes came from which. Keeping the source on
the row means a sensor change can never mix two placements into one baseline,
and a day with no paired minute for a source simply has no row for that source.

The two gates nest. A minute contributes to a source's ΔT band only when it
carries a classifiable CPU reading _and_ that source's ambient pair, so per-band
ΔT sample minutes are always a subset of the absolute band's own. Coverage is
counted outside that nesting, the way power already is: whether the room's air
was readable is independent of whether the CPU's sensors were, so a machine
with an ambient sensor and no CPU temperature sensor still records an honest
coverage row - which is also what the backfill cursor needs, or it would re-roll
that machine's days forever.

`getCoolingBandComparison` and `getCoolingBaselineDelta` each carry an
`ambientAdjusted` variant of their result rather than a command of their own -
same question, same recent window. It carries its own lifecycle rather than a
null: a machine with no environmental sensor reports an establishing ΔT baseline
at zero qualifying days, which is honest and fabricates nothing, while
established-but-not-comparable means the reference exists and the recent window
is still too thin. The band comparison says how thin: every band carries a
`comparability` reason (`cooling_band_comparison::BandComparability`) rather
than a bare flag, plus Core's minimum sample minutes, so the UI can say how
many minutes each short window still needs instead of only that it is short.
Both responses also carry the ΔT baseline's own window dates, because they
differ from the absolute window the same response reports. Cooling Insight has
no source picker yet, so a window is read from whichever source covered the
most of it (`cooling_band_comparison::dominant_delta_source`), and from that
source only - never a blend.

That one recent window is defined in one place,
`cooling_baseline::recent_window_start`, and every comparison derives it from
there: the idle baseline card, the band comparison, the baseline delta and the
ambient-adjusted and co-variate readings beside them. It is the most recent
`COOLING_BASELINE_RECENT_WINDOW_DAYS` (7) _recorded_ days - days carrying a
`cooling_daily_summary` row - ending at the last completed local day
(yesterday), looked for no further back than
`COOLING_BASELINE_RECENT_WINDOW_MAX_CALENDAR_DAYS` (30, the default
`hardwareArchive.retentionDays`) calendar days. Recorded rather than calendar
days (#2332) because the baseline itself is built from qualifying days, not
consecutive ones: a machine switched on a few days a week accrues evidence at
the same pace on both sides, and counting the recent side in calendar days left
exactly those machines "not comparable" in the low/mid/high bands most of the
time. The calendar bound is what keeps "recent" honest (DP-05): with fewer than
seven recorded days inside it the window starts at the earliest of them, and
with none it is the trailing seven calendar days - empty, and reported as "not
comparable" - so an app that has not run for more than a month never presents
its last months-old days as the present. The ΔT and co-variate readings take
the window from the hardware rollup's recorded days too, never from their own
rows: a day the machine ran without its sensor pairing a minute is still a
recorded day, and every panel of one response must describe the same stretch
of days. Only the load-temperature explorer keeps a recent length of its own,
because there the user chooses it.

The idle band's baseline side is exactly the pinned window - that window _is_
the idle baseline's value. The low, mid and high bands start from the same
window but are not what qualified its days, so a machine that idled through
its first week can hold a dozen high-band minutes in a window that never
moves, and the band would stay "not comparable" for the lifetime of the
install. Each of those three bands therefore keeps the pinned start and
extends its baseline side forward from the pinned end, one completed day at a
time, until its own minutes reach the band minimum (#2333); the first day on
or after the pinned end at which they do ends that band's window. The
extension is forward only (the days before the window are the ones that did
not qualify), never into the recent window - it stops the day before the
recent window starts, so the two sides of a comparison never share a day, and
a pinned window that already reaches the recent window is not extended - and
capped at
`cooling_band_comparison::COOLING_BAND_BASELINE_EXTENSION_MAX_CALENDAR_DAYS`
(30 inclusive calendar days from the pinned start): a band that took months
to accrue 30 minutes was not a baseline-era observation, and an uncapped
window would eventually overlap the recent one. A band still thin at the cap
reports `TooFewSampleMinutes` with its real counts over
`[pinned start, cap]`. Every band entry carries the range its baseline side
was read over, and the ambient-adjusted side applies the same rule to the ΔT
baseline's own pinned window, over the ΔT baseline's source alone - another
sensor's minutes may no more carry a band over the threshold than enter its
average. The Explorer's baseline medians and the co-variate comparison keep
reading the pinned windows unchanged.

**One verdict answers "has cooling got worse"** in the v2 app:
`cooling_verdict::load_cooling_verdict`. It reads the same baselines and the
same thresholds as `cooling_baseline_delta` (5 °C, 10 °C and three days), which
stays for the 1.x app, and it changes how a rise is judged:

- With an established ΔT baseline and a comparable recent window, the idle ΔT
  is judged. Otherwise the idle temperature is, and then the verdict is never
  `LargeRise`: without a room sensor a hot summer looks the same as a clogged
  cooler.
- A rise is counted in recorded days. A day the PC was off neither adds to it
  nor ends it.
- Without a room sensor, a rise that is less than 5 °C above the same weeks a
  year ago (364 days back, 7 days to each side) is `Seasonal`, if the temperature
  came back down in between. The year-ago days must be in the current Baseline
  Period.
- The recent window ends at the last recorded day, so a PC that was off
  yesterday still gets an answer.

**The ΔT baseline establishes independently of the absolute one**, over its own
window, from one ambient source, and is pinned into its own single-row
`cooling_delta_baseline` table together with that source.
This is the one place the ambient reading deviates from the absolute baseline's
design, and it is not an optimization - anchoring ΔT to the absolute baseline's
window is simply wrong. Ambient collection commonly begins _after_ that window
has passed: a user adds a sensor, or the feature ships to an install with months
of history. The absolute window is then a stretch of past days with no ambient
readings, and the archive cannot grow them retroactively - so that machine would
report "not comparable" forever, no matter how much ambient data it went on to
collect. Deriving a ΔT window from days that actually carry paired minutes lets
it establish from the sensor's own first week instead.

The establishment rule runs per source, over that source's rows alone, and a
recent window is only ever compared against a reference of its own source. Four
qualifying days against one sensor followed by four against another establish
nothing, because "recent minus baseline" across two sensors would be the
difference between two placements rather than a drift in the cooling. Where
more than one source could establish, the one whose window completes first is
pinned - it is the reference that existed first.

The pinned row is that first source's reference, not every source's (#2331).
Every reader resolves the reference per recent window
(`cooling_delta_baseline::resolve_delta_baseline_for_window`): a recent window
read from the pinned source compares against the pinned row; one read from any
other source compares against that source's own baseline, derived on read from
its own first N qualifying days by the same rule, or reports that source's own
establishing progress while it has too few. Refusing the other source outright,
as the first version did, turned a sensor change into a permanent refusal: the
pin is write-once, so nothing the new sensor collected could ever make the
reading comparable again. A derived reference stays as stable as a pinned one
because the retention cleanup exempts each source's first-N span (below). A
per-source pinned table was the more direct shape and was rejected when this
was decided, because the native schema then had no upgrade path - the runtime
refuses a file recorded under any other `NATIVE_SCHEMA_VERSION` - so it could
not ship as a bugfix. ADR 0030 has since added the startup upgrade path (see
"Startup flow" above); revisiting this shape is a separate decision.

Both baselines run the _same_ establishment rule (`derive_baseline_window`,
shared so they cannot drift apart on what "established" means); they differ only
in which projection of a day they read - idle temperature versus idle ΔT - and
in the qualifying-minute bar, which for ΔT counts minutes that needed _both_
archives to produce a reading.

The two get separate tables rather than columns on one row. Pinning is
write-once (`INSERT OR IGNORE` against a `CHECK (id = 1)` row), which is exactly
what makes an established baseline undriftable; two baselines that establish at
different times cannot share one such row without the later one arriving as an
`UPDATE`, a weaker rule that must be got right rather than being impossible to
get wrong.

Each pinned window is exempt from the rollup's retention cleanup on the table it
was derived from - the absolute baseline's on `cooling_daily_summary` and
`cooling_hourly_summary`, the ΔT baseline's on
`cooling_thermal_delta_daily_summary` - and they are generally different date
ranges. The exemption is wider than the pinned window itself: it runs from the
pinned start to the band-extension cap
(`cooling_rollup::retention_exempt_window`), because which day an extended
baseline side ends on depends on the rows it finds, so letting retention take
rows inside the cap would move that end - the drift pinning exists to prevent.
Protecting the whole cap keeps the exemption a fixed fact of the pinned row
rather than one re-derived from the rows it decides the fate of. Both database
engines receive the same widened range from `cleanup_old_data`; neither carries
a date policy of its own.
On the ΔT table the cleanup additionally exempts, for every source present,
the span of that source's first N qualifying days
(`cooling_delta_baseline::retention_exempt_source_windows`), established or
not, widened to the same cap. That is what keeps a derived-on-read reference
from drifting: the rows before a source's first qualifying day are
non-qualifying by definition, so deleting them cannot change which days are
"first", and the rows its bands extend over stay inside the cap. The
co-variate tables receive the same list, because their baseline side is read
over the same window.

Backfill follows the lag-aware cursor precedent set by the power columns: the
catch-up claims the ΔT table is behind only when the ambient archive holds a
completed day's _pairable_ reading later than any row it holds. A machine with
no ambient sensor has neither side and so never rewinds, and an ambient row
whose minute has no hardware row is excluded because re-rolling its day could
never turn it into a row.

Fan speeds are archived beside the Hardware Archive rather than inside them.
The archive worker writes one `FAN_ARCHIVE` row per fan per interval, stamped
with the write cycle's single tick instant so a fan reading and the hardware
row folded from the same snapshots cannot land in adjacent buckets. The same
rollup pass folds a completed day into one `cooling_fan_daily_summary` row per
fan (`hardviz/core/persistence/src/cooling_fan_rollup.rs`). Both are row-per-fan
because how many fans a machine exposes is configuration-dependent. The
one-minute fan archive follows `hardwareArchive.retentionDays`; the daily fan
summary follows the separate cooling daily rollup retention window. The three
fan-reading meanings stay distinct end to end: an Inactive Fan Reading (0 RPM) is stored as the real
observation it is, an Invalid Fan Reading is excluded, and a missing reading
has no row - so a stopped fan is never confused with an unreadable one. There
is no hourly fan projection, because no view reads a fan axis at that
resolution.

`get_cooling_fan_trend` answers with the summarized series _and_ whether the
one-minute fan archive holds any reading. An empty series alone cannot tell
"this machine has no readable fan" from "the rollup has not summarized a
completed day yet" - the state every install is in for up to a day after the
fan tables are created beside an already-full `cooling_daily_summary`, and
again on the first day of collection. The archive answers that, because it
holds a reading from the first collected minute.

The same pass also folds the day's paired co-variates
(`hardviz/core/persistence/src/cooling_covariate_rollup.rs`, #2068), so Cooling
Insight can say which of package power, fan speed, ambient temperature and
load mix moved with a Thermal Delta change and which did not. Per ambient
source and CPU-load band, `cooling_covariate_daily_summary` keeps the
sufficient statistics of a least-squares fit of ΔT against CPU package power
(`n, Σx, Σy, Σxy, Σx², Σy²`) beside the day's medians of power, ΔT, ambient and
the band's share of the day; `cooling_fan_covariate_daily_summary` keeps the
same six sums for ΔT against each fan's speed, with the day's median rpm. The
sums, not the minutes, are what is stored: slope, intercept and Pearson _r_ are
all functions of those six numbers, and the numbers add across days, so a
window's fit is the fit over every paired minute in it without keeping a single
minute past the Hardware Archive's own retention. Each pair inside a minute is
independent - the ΔT-power sums see only minutes carrying both readings, a
median sees every minute carrying its own - and nothing is interpolated across
minutes.

The fit is per ambient source for the reason the ΔT rollup is: the samples it
folds are the ΔT rollup's own paired read, so the ΔT it fits is the ΔT
`cooling_thermal_delta_daily_summary` holds, measured against the same sensor.
The query boundary (`cooling_covariate_comparison::load_cooling_covariate_comparison`)
reads the recent side from whichever source covered most of the shared recent
window (`cooling_baseline::recent_window_start`, derived from the hardware
rollup's recorded days, which this loader reads for that purpose alone), the
baseline side from that source's own Thermal Delta Baseline window (the pinned
one for the pinned source, a derived one for any other - the same resolution
the ambient-adjusted readings use), and judges nothing unless both windows
clear `COOLING_COVARIATE_COMPARISON_MINIMUM_PAIRED_MINUTES` - the same gate the
ambient-adjusted comparison applies, on the same windows. Each factor's recent
median is reported against the baseline window's own interquartile range of
daily medians as within range or moved; a factor never archived reports
absent, never zero. The catch-up cursor claims the co-variate tables are behind
only when the ambient archive holds a completed day's pairable reading whose
hardware minute also carries a CPU usage reading - the ΔT rule narrowed by the
one predicate this rollup's row gate adds - and the ΔT baseline windows exempt
from retention on the ΔT table (the pinned one and each source's first-N span)
are exempt on both tables too, because the comparison's baseline side is read
from exactly those rows.

## Settings Ownership

Settings are split by consumer:

- Core settings affect sampling, persistence, retention, or other Core behavior.
- App settings affect UI presentation, language/theme, graph options, tray
  behavior, window behavior, process launch behavior, and Tauri-only features.
- Both sides share a single top-level `settings.json` object. Core deserializes
  only Core-owned keys and ignores App-owned keys; App deserializes App-owned
  keys and preserves existing unknown keys when writing.
- Settings writes must merge into the existing JSON object so the writer does
  not drop keys owned by the other crate.
- The App owns the only read-merge-replace of `settings.json`
  (`settings_service::update_settings_file`). Core exposes its merge rules as
  pure functions on the JSON object and never writes the file, so one lock
  covers both owners' writes (#2538).

When adding a setting:

1. Decide whether Core or App consumes the value.
2. Persist user-facing preferences through the Rust settings service and typed
   Tauri commands.
3. Do not write user-facing application preferences directly from the frontend
   through Tauri Store.
4. Regenerate `hardviz/frontend/src/rspc/bindings.ts` by running `npm run tauri:dev` when command
   types change.

## Design Rules

1. **Core has no Tauri dependency.** No `tauri` crate and no `use tauri::*`
   under `hardviz/core/`.
2. **Commands stay thin.** Put business logic in App services or Core.
3. **Core publishes snapshots, App emits events.** `window.emit(...)` belongs in
   App adapters, not in Core.
4. **Use `PlatformFactory` for platform access.** Do not instantiate OS platform
   implementations directly from App command code.
5. **Presentation stays in App.** Core stores raw values; UI-specific conversion
   happens at the App boundary.
6. **Generated bindings are not edited by hand.** Update Rust commands and
   regenerate `hardviz/frontend/src/rspc/bindings.ts`.
7. **Respect settings ownership.** Core-owned and App-owned settings may share
   the same file, but each side should preserve the other side's keys.
8. **One sampling owner per stateful fact.** A reading computed as a delta
   between two refreshes of the same source, such as sysinfo CPU usage or
   per-process GPU usage, has one owner in `hardviz/core/src/collector/`. An on-demand
   view may read that owner directly. A background consumer, such as the
   Hardware Archive needing a fact a live view already samples, receives it
   through `EventBus` snapshots, extending the owner and the snapshot when the
   fact is not published yet; it does not open a second refresh state. A
   stateless read, such as the device health read behind both the Storage
   Health Record worker and Live Storage Health, may run in each consumer's
   own lifecycle. Different facts keep separate samplers even when they share
   a device handle.

## Common Change Paths

### Add a New Frontend-Callable Backend Command

1. Add or update the App service in `hardviz/app/src/services/`.
2. Add the command handler in `hardviz/app/src/commands/`.
3. Register the command in `collect_commands![...]` in `hardviz/app/src/lib.rs`.
4. Run `npm run tauri:dev` to regenerate TypeScript bindings.
5. Use the generated binding from frontend code.

### Add a New Hardware Data Source

1. Add or update the relevant Core platform trait if the capability is shared.
2. Implement OS-specific behavior under `hardviz/core/src/platform/{windows,linux,macos}`.
3. Add provider code under `hardviz/core/src/providers/` if low-level OS
   or vendor access is needed.
4. Surface the data through Core models and collector snapshots if it is
   realtime, or if a background consumer needs a fact the collector samples
   statefully (Design Rule 8).
5. Translate Core data to App DTOs in `hardviz/app/src/adapters/` or App services.

Missing or unsupported sensor data should be treated as best-effort where the
existing command/service contract allows it: prefer partial results, `None`, or
empty lists over failing an aggregate response. Check the target service before
choosing the fallback shape, because some commands still return an error for
platform initialization or required provider failures.

For vendor- or OS-dependent metrics, absence is usually a data-availability
condition rather than a fault. Preserve the distinction in new models and DTOs:
use nullable fields for unavailable per-metric values, keep source information
when it helps explain partial support, and avoid converting a partially
available device into an all-or-nothing failure unless the caller cannot
produce a useful result without that data.

External Component Guidance follows the same best-effort rule. Core may produce
structured guidance candidates when an optional runtime component such as
PawnIO or `smartctl` was actually attempted, could not be used, and fallback
collection still leaves user-visible hardware data unavailable. Those
candidates are diagnostic side data only: they must not change collection
results, fallback order, or aggregate success/failure behavior.

Core candidates should describe stable facts such as component, usage,
reason-kind, missing important signals, and optional diagnostic detail. App owns
the user-facing policy: it checks `externalComponentGuidance.acknowledgedKeys`
in `settings.json`, applies session deferrals, maps guidance keys to detail
URLs, and persists acknowledgements through typed settings commands. The
frontend owns relevance to the current view; commands do not receive screen
names.

The initial candidate shape should stay minimal: a stable guidance key,
component, usage, reason kind, missing signal names, optional affected device
count, and optional diagnostic detail. Raw provider errors can be carried as
diagnostic detail for logs or expandable UI, but translated user-facing copy
should be driven by component, usage, and reason kind.

The current scope covers PawnIO for Windows CPU package temperature and
motherboard sensors, and `smartctl` for Storage Health. Other vendor libraries, drivers,
or OS APIs should not be folded into this guidance path until their component,
usage, fallback behavior, and user action are explicit.

The minimum validation should cover both included components. PawnIO guidance
appears only when PawnIO cannot provide CPU package temperature and no ACPI CPU
temperature fallback is available. `smartctl` guidance appears only when
`smartctl` cannot be used and fallback Storage Health collection still lacks an
important health signal for at least one device. In both cases, tests should
also cover the inverse path where the optional component is unavailable but
fallback collection provides the user-visible data, so no guidance candidate is
produced.

Sensor candidates travel with the current `HardwareMonitorUpdate` event.
The window adapter applies App-owned acknowledged/session-deferred suppression
without changing Core-produced keys. The frontend retains only the stable key,
component and usage used by a single nonmodal sensor notice. Recovery sends an
empty candidate list, clearing the collection-gap notice. Core withholds the
candidate for the first 90 seconds of a failure on a path that has already answered,
because a lost bus wait or a dropped service connection recovers by itself; a
path that never answered produces it at once. There is no separate
sensor-guidance query, service-status poll or startup display state machine.
Settings owns explicit service status and repair. Release notes and the existing
elevated-startup setting explain the privilege change; an enabled preference
alone does not produce a sensor migration notice. See ADR 0029.

Storage Health candidates remain session-held by stable key because collection
is infrequent. Repeated detections replace the candidate rather than growing a
queue. Dashboard requests them through a typed command and presents them one at
a time in its existing dialog. Both paths share the same suppression policy.
Acknowledgement records the unchanged guidance key in App-owned settings.

The frontend's "later" action should suppress the same guidance key only for
the current app session. It must not write an acknowledgement to settings, so a
future app session can show the guidance again if the same collection gap still
exists.

### Add or Change Persisted Data

1. Keep the App-owned ordered SQLite migration definitions in
   `hardviz/app/src/database/`.
2. Keep Tauri-independent persistence code in `hardviz/core/persistence/src/`,
   with database access under its `database/` module.
3. Update startup compatibility checks if schema compatibility changes.
4. Add tests for migration or preflight behavior where practical.
5. A new family is native-only (ADR 0030): append one step to `UPGRADES` in
   `native_schema.rs` that creates its table, raise
   `NATIVE_SCHEMA_VERSION` to the step's `to`, list the table in
   `NATIVE_ONLY_TABLES` (and a `NativeIdentityMode::NativeOnly` identity if it
   allocates ids), and answer its dispatch functions with
   `dispatch::NativeOnly`. Never edit the baseline DDL or a released step.

## Testing

Use the root Cargo aliases for CI parity:

```bash
cargo tauri-fmt
cargo tauri-lint
cargo tauri-test
```

For Core-only checks:

```bash
cargo build -p hardviz-core -p hardviz-persistence
cargo nextest run -p hardviz-core -p hardviz-persistence
```

`duckdb-archive` is a default feature of `hardviz-persistence`, so no
`--features` flag is needed; pass `--no-default-features` to build the
SQLite-only fallback kept until ADR 0025 removes it in v2.0.0.

`test-core`, `test-persistence` and `test-tauri` in CI use cargo-nextest with
the `ci` profile from `.config/nextest.toml`, which runs every test in its own
process so the DuckDB integration binaries run in parallel. `test-persistence`
runs the `hardviz-persistence` tests in a job of their own; see that crate's
README for when a pull request runs it. The `cargo tauri-test` alias uses nextest
too. Plain `cargo test -p <crate>` runs the tests of each binary inside one
shared process, so it is slower for the DuckDB binaries and does not give the
per-test process isolation CI relies on; use nextest for results that match CI.
See [`hardviz/core/persistence/README.md`](../../hardviz/core/persistence/README.md#build--test).

Frontend and TypeScript checks are run from the repository root:

```bash
npm run lint
npm test
```

Test placement follows the ownership boundary:

- Core pure/helper tests should live near the Core module they exercise.
- App command/service tests should live either next to the module or under
  `hardviz/app/src/_tests/` when they need shared App test setup.
- Frontend tests should stay co-located under `hardviz/frontend/src/**` with the component,
  hook, or feature they cover.
