# hardviz-component-setup

Tauri-independent External Component Setup crate for HardwareVisualizer.

`hardviz-component-setup` (library name `hardviz_component_setup`) reads the
installed state of an optional external component and runs its setup plan:
it downloads the pinned upstream release, verifies it, runs the runtime
installer and places or refreshes module files
([ADR 0024](../../../docs/adr/0024-external-component-setup.md),
[ADR 0026](../../../docs/adr/0026-refresh-outdated-external-component-files.md)).
It is a feature crate split out of [`hardviz-core`](../README.md) under
[ADR 0033](../../../docs/adr/0033-split-core-into-base-and-feature-crates.md),
because only a setup run needs `reqwest`, `rustls` and `zip`.

## Dependencies

- `hardviz-core`: the setup plan and catalog, the status and result types and
  the module-file classification
  (`hardviz_core::external_component_setup`). The PawnIO provider checks
  module files against the same catalog, so ADR 0033 keeps them in the base
  crate.
- No other workspace crate. The App is the only workspace crate that depends
  on this one; `hardviz-sensor-service` does not, so the service binary does
  not contain the download code ADR 0029 forbids it to run.

The [`hardviz/core/AGENTS.md`](../AGENTS.md) rules apply here too: no
`tauri`, `specta` or `tauri-specta` dependency.

## Design rules

1. **Setup runs only in an elevated App process.** `run` and `refresh` are
   called from the App's setup command-line mode, which the App launches
   elevated from the Settings action and the installer runs for setup and for
   the upgrade refresh. They never run in the app process or in the sensor
   service.
2. **The exit code is the only result channel.** The setup process reports
   back through its exit code; no result file or pipe exists for a same-user
   process to redirect or forge.
3. **Uncertain state is never absence.** A registry or file-system failure
   is reported as unknown state and blocks setup instead of starting an
   install.

The elevation-boundary rules (administrator-only staging, no-clobber
publishing, in-place replacement of outdated files) are documented at the top
of `src/windows.rs` and in
[`docs/design/external-component-setup.md`](../../../docs/design/external-component-setup.md).

## Module layout

```text
hardviz/core/component-setup/src/
├── lib.rs       ← status / run / refresh; Windows only, unsupported elsewhere
├── steps.rs     ← artifact verification, installer exit codes, archive entries
└── windows.rs   ← registry and file detection, download, install, refresh
```

## Build & test

From the repository root:

```bash
cargo build -p hardviz-component-setup
cargo clippy -p hardviz-component-setup --all-targets -- -D warnings
cargo nextest run -p hardviz-component-setup
```

CI runs these tests in the Core test job, together with `hardviz-core` and
`hardviz-persistence`.
