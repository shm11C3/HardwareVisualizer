# hardviz-persistence

The persistence crate of HardwareVisualizer.

`hardviz-persistence` (library name `hardviz_persistence`) owns the DuckDB history
database, the dispatch boundary every consumer of it goes through, its schema
and upgrades, and the workers and queries for the Hardware
Archive, the Storage Health Record and the cooling rollups. It is the first
feature crate split out of [`hardviz-core`](../README.md) under
[ADR 0033](../../../docs/adr/0033-split-core-into-base-and-feature-crates.md).

## Dependencies

- `hardviz-core`: shared models, the EventBus, Core-consumed settings, the
  Storage Health device identity, and the OS providers and
  `ProcessGpuCollector` the archive and Storage Health workers call. ADR 0033
  keeps those in the base crate.
- No other workspace crate. The App is the only workspace crate that depends
  on this one; `hardviz-sensor-service` does not.

The [`app/core/AGENTS.md`](../AGENTS.md) rules apply here too: no
dependency on GPUI or another interface toolkit, raw facts only.

## Design rules

1. **Persistence does not share state with the collector.** Archive
   persistence subscribes to `EventBus` rather than reaching into the
   collector's history bag, so the two run as independent tasks. A fact the
   collector samples statefully reaches the archive through those snapshots,
   never through a second sampler inside the archive (Design Rule 8 in
   [`docs/architecture/backend.md`](../../../docs/architecture/backend.md)).
2. **One dispatch boundary.** Every worker and query calls through
   `database::dispatch` rather than opening the database itself.
3. **One native owner.** Only one process-local owner may hold the native
   database file open at a time.

The App decides at the start: where the database is, whether to create, upgrade or
only report it, and whether the workers can start. This crate never resolves the
path itself. See
[`docs/architecture/backend.md`](../../../docs/architecture/backend.md) for the
dispatch boundary and lifecycle detail.

## Module layout

```text
app/core/persistence/src/
├── lib.rs
├── analysis_run.rs        ← saved Analysis Runs of Performance Analysis
├── archive.rs             ← Hardware Archive writer and cleanup
├── archive_data.rs        ← archive row mapping helpers
├── archive_export.rs      ← Archive Export: a period of the archive as CSV
├── backup.rs              ← Backup and restore of the history and settings
├── cooling_*.rs           ← cooling rollup workers and Cooling Insight queries
├── process_usage.rs       ← use of each app and its processes over a period
├── run_comparison.rs      ← whether the results of Analysis Runs can be compared
├── run_environment.rs     ← what the PC consists of when an Analysis Run starts
├── run_series.rs          ← planned series of Analysis Runs, which can confirm a difference
├── run_verdict.rs         ← whether two sides of a comparison differ
├── series_verdict.rs      ← what a complete series says, and what keeps it from being confirmed
├── storage_health.rs      ← daily Storage Health Record worker
└── database/              ← dispatch boundary and DuckDB access
    ├── dispatch.rs          opens the database once for every consumer
    ├── native_database/     the runtime, the upgrade and the tables
    └── native_schema.rs     the native schema: version, tables, upgrade steps
```

## Build & test

From the repository root:

```bash
cargo build -p hardviz-persistence
cargo clippy -p hardviz-persistence --all-targets -- -D warnings
cargo nextest run -p hardviz-persistence
```

CI runs these tests through [cargo-nextest](https://nexte.st) with the `ci`
profile from `.config/nextest.toml`. nextest runs every test in its own
process, so the DuckDB integration binaries under `tests/` execute in parallel
while the process-wide database path each of them initializes stays private to
the test. Plain `cargo test -p hardviz-persistence` still works, but it shares
one process per test binary, so it runs the integration tests serially and
takes several minutes longer.

These tests take most of the Core test time, so they run in their own CI job,
`test-persistence`. A pull request runs it only when this crate, a
`hardviz-core` module it imports, or a shared Rust input such as `Cargo.lock`
changes; the `persistence` filter in `.github/workflows/ci.yml` lists them.
Modules those imports use in turn are not listed, so a change there is tested
only on the push to `main`. When this crate starts importing another
`hardviz-core` module, add it to the filter:
`.github/scripts/ci/test-ci-policy.mjs` fails until it is listed.
`lint-core` still compiles this crate on every Core change.
