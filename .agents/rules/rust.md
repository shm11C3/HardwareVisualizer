---
scope: "hardviz/core/**/*.rs,hardviz/app/**/*.rs,Cargo.toml,hardviz/core/Cargo.toml,hardviz/core/*/Cargo.toml,hardviz/app/Cargo.toml"
---

# Rust coding instructions (HardwareVisualizer)

These instructions apply to Rust code in the App and Core crates of the
workspace: the Tauri-aware `hardviz/app/`, the Tauri-independent base crate
`hardviz-core` at `hardviz/core/`, and the Tauri-independent feature crates
in its subdirectories (`hardviz/core/<name>/`).

## Logging macros

The logging macros (`log_debug!`, `log_info!`, `log_warn!`, `log_error!`,
`log_internal!`) live in `hardviz/core/src/utils/logger.rs` and are re-exported
from `hardviz/app/src/lib.rs` so existing `use crate::{log_warn, ...};`
sites in `hardviz/app` keep working unchanged. A feature crate imports them
from `hardviz_core` (`use hardviz_core::{log_info, log_warn};`). The macros
expand to `tracing::` paths, so the calling crate also needs a `tracing`
dependency.

The convenience macros expand to `$crate::log_internal!(...)`, so callers
that only use `log_debug!` / `log_info!` / `log_warn!` / `log_error!` no
longer need a parallel `log_internal` import.

```rust
// In either crate:
use crate::log_warn;

log_warn!("something happened", "my_function", None::<&str>);
```

If you call `log_internal!(...)` directly (rare — prefer the level-named
macros), import it alongside.

## Backend architecture (workspace split)

The backend is split into the App crate and the Core crates
([ADR 0033](../../docs/adr/0033-split-core-into-base-and-feature-crates.md)):

- **`hardviz-core`** at `hardviz/core/` — Tauri-independent. No `tauri` dep is
  allowed (enforced at compile time by the Cargo dependency graph). Owns:
  the sensor collector and per-sensor history (`core::collector`), the
  in-process `EventBus` for `MetricsSnapshot` fan-out
  (`core::event_bus`), the platform abstraction (`core::platform`),
  OS-specific providers (`core::infrastructure::providers`), and POJO
  data types (`core::models`, `core::enums`).
  It depends on no other workspace crate.
- **Feature crates** at `hardviz/core/<name>/` — Tauri-independent like
  `hardviz-core`, which they depend on. `hardviz-persistence` owns the pool,
  migration execution, Tauri-independent persistence workers, and database
  operations. `hardviz-component-setup` reads the installed state of an
  External Component and runs its setup (download, installation, refresh).
- **`hardware_visualizer`** at `hardviz/app/` — Tauri-aware. Depends on
  `hardviz-core` via path. Owns: Tauri command handlers
  (`hardviz/app/src/commands/`), thin services (`hardviz/app/src/services/`)
  that call into Core, adapters that translate Core events into Tauri
  events (`hardviz/app/src/adapters/`), wire-format models with
  `specta::Type` derives (`hardviz/app/src/models/`), database-path resolution,
  startup compatibility wiring, and ordered SQL migration definitions.

For hardware access, dependency direction is **Commands → Services →
`hardviz_core::platform` → `hardviz_core::infrastructure` / OS APIs**, with the
EventBus carrying real-time snapshots from Core to App-side adapters. App-owned
settings, lifecycle, and plugin services do not need to pass through the Core
platform abstraction.

Do not add a `tauri` dependency to any manifest under `hardviz/core/`, and do not
write `use tauri::*;` in its sources. `specta` and `tauri_specta` derives stay
in the `hardviz/app` crate. Core owns the platform-facing plain models; App
wire DTOs and their `From<core::...>` conversions are generated from the
allowlist or implemented at the boundary. Follow ADR 0009.

See `docs/architecture/backend.md` for the longer-form
architecture doc and `docs/design-principles.md` for the product/engineering
decision lens.

## Platform-conditional code

- Use `#[cfg(target_os = "windows")]`, `#[cfg(target_os = "linux")]`, `#[cfg(target_os = "macos")]` for OS-specific code.
- Pure helper functions used only by platform-gated callers should use `#[cfg(any(target_os = "...", test))]` to keep them available for unit tests across all platforms.

## Testing

- Run Rust tests with cargo-nextest, as CI does: `cargo tauri-test` for the
  workspace, or `cargo nextest run -p hardviz-core` /
  `cargo nextest run -p hardviz-persistence` /
  `cargo nextest run -p hardviz-component-setup` /
  `cargo nextest run -p hardware_visualizer` for one crate. Install it once with
  `cargo install cargo-nextest --locked`. Plain `cargo test` runs the tests of
  each binary inside one shared process, so it does not give the per-test
  process isolation CI relies on; use nextest for results that match CI.
- Prefer inline `#[cfg(test)] mod tests { ... }` for pure module-local helpers.
  Shared App test setup may remain under `hardviz/app/src/_tests/`; integration
  tests should cover cross-module contracts rather than duplicating unit tests.
- Prefer testing pure functions. Extract platform-dependent logic into pure helpers where practical.
- A Linux provider that reads `/sys`, `/proc` or `/dev`, or runs a command
  (`ip`, `lspci`, `dmidecode`, ...), takes the root path or a command runner
  as an argument, as `nct6687_hwmon::sample_at(sysfs: &Path)` does, and its
  tests call that production function on a fixture directory or a fake
  runner. A wrapper that passes the real `/sys` or the real command holds no
  logic of its own.
- Never re-implement the code under test inside a test module. A test that
  calls its own copy of a parser passes whatever the production parser does.
- A fixture that stands for kernel, firmware or tool output is copied from a
  real capture, not written from memory, and names its source (machine,
  kernel or tool version) beside it. Where no capture exists, such as an
  Experimental sensor scope on hardware the project cannot access
  ([ADR 0011](../../docs/adr/0011-experimental-sensor-enablement.md)), a
  synthetic fixture is allowed; it says it is synthetic and names the
  specification or published source it follows. Lesson:
  [LRN-20261211](../../docs/agents/lessons/test-linux-providers-through-their-real-entry.md).
- To find Core logic a change leaves untested, run cargo-mutants on the diff as
  described in `docs/development/mutation-testing.md`.
