# hardviz-persistence

Tauri-independent persistence crate for HardwareVisualizer.

`hardviz-persistence` (library name `hardviz_persistence`) owns the SQLite and
native DuckDB engines, the dispatch boundary every database consumer goes
through, migration execution, and the workers and queries for the Hardware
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

The [`hardviz/core/AGENTS.md`](../AGENTS.md) rules apply here too: no
`tauri`, `specta` or `tauri-specta` dependency, raw facts only.

## Design rules

1. **Persistence does not share state with the collector.** Archive
   persistence subscribes to `EventBus` rather than reaching into the
   collector's history bag, so the two run as independent tasks. A fact the
   collector samples statefully reaches the archive through those snapshots,
   never through a second sampler inside the archive (Design Rule 8 in
   [`docs/architecture/backend.md`](../../../docs/architecture/backend.md)).
2. **One dispatch boundary.** Every worker and query calls through
   `database::dispatch` rather than reaching SQLite or the native DuckDB
   database directly. Which engine answers is decided by a durable selection
   record the App-owned lifecycle maintains, not by a per-call flag.
3. **One native owner.** Only one process-local owner may hold the native
   database file open at a time.

The App crate still owns Tauri-specific startup decisions: resolving the
SQLite, native database, and marker paths, supplying the ordered migration
definitions, driving the conversion from SQLite to native (started only by
explicit user intent), and deciding whether DB-dependent workers can start
after preflight. This crate owns the pool, migration execution, and the native
database's single-owner runtime. See
[`docs/architecture/backend.md`](../../../docs/architecture/backend.md) for the
dispatch boundary and lifecycle detail.

## Module layout

```text
hardviz/core/persistence/src/
├── lib.rs
├── archive.rs             ← Hardware Archive writer and cleanup
├── archive_data.rs        ← archive row mapping helpers
├── archive_export.rs      ← Archive Export: a period of the archive as CSV
├── backup.rs              ← Backup and restore of the history and settings
├── cooling_*.rs           ← cooling rollup workers and Cooling Insight queries
├── preflight.rs           ← SQLite schema-version compatibility check
├── process_usage.rs       ← use of each app and its processes over a period
├── storage_health.rs      ← daily Storage Health Record worker
└── database/              ← dispatch boundary, SQLite and native DuckDB access
    ├── dispatch.rs          selection-record routing for every consumer
    ├── migrate.rs           runs the App-supplied migration set
    ├── candidate_database/  SQLite-to-native conversion candidate builder
    ├── native_database/     native DuckDB runtime and families
    └── native_schema.rs     the native schema: version, tables, upgrade steps
```

## Build & test

From the repository root:

```bash
cargo build -p hardviz-persistence
cargo clippy -p hardviz-persistence --all-targets -- -D warnings
cargo nextest run -p hardviz-persistence
```

`duckdb-archive` is a default feature, so no `--features` flag is needed to
build and run the DuckDB integration tests; pass `--no-default-features` to
build the SQLite-only fallback kept until ADR 0025 removes it in v2.0.0. The
App forwards its own `duckdb-archive` feature to this crate.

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
`.github/scripts/ci/test-e2e-ci-policy.mjs` fails until it is listed.
`lint-core` still compiles this crate on every Core change.
