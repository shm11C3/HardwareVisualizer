---
scope: "hardviz/core/**/*.rs,hardviz/app/**/*.rs,hardviz/gpui/**/*.rs,hardviz/mcp/**/*.rs,Cargo.toml,hardviz/core/Cargo.toml,hardviz/core/*/Cargo.toml,hardviz/app/Cargo.toml,hardviz/gpui/Cargo.toml,hardviz/mcp/Cargo.toml"
---

# Rust coding instructions (HardwareVisualizer)

These instructions apply to Rust code in the App and Core crates of the
workspace: the Tauri-aware `hardviz/app/`, the Tauri-independent base crate
`hardviz-core` at `hardviz/core/`, and the Tauri-independent feature crates
in its subdirectories (`hardviz/core/<name>/`). They also apply to the GPUI
interface at `hardviz/gpui/`.

## Logging macros

The logging macros (`log_debug!`, `log_info!`, `log_warn!`, `log_error!`,
`log_internal!`) live in `hardviz/core/src/utils/logger.rs`. `hardviz-core`
and `hardviz/app` (through a re-export in `hardviz/app/src/lib.rs`) import them
with `use crate::log_warn;`; a feature crate imports them from `hardviz_core`
(`use hardviz_core::{log_info, log_warn};`). The macros expand to `tracing::`
paths, so the calling crate also needs a `tracing` dependency. Prefer the
level-named macros over calling `log_internal!` directly.

```rust
log_warn!("something happened", "my_function", None::<&str>);
```

## Mutexes and unwrap

- Lock a `std::sync::Mutex` through `hardviz_core::utils::sync::lock_unpoisoned`.
  `clippy.toml` rejects a direct `lock()` in production code, because one panic
  under a lock would otherwise panic every later caller.
- Where a panic may have left a device or driver session half done, fail closed
  instead: keep the direct `lock()`, return the error, and state the reason in
  `#[expect(clippy::disallowed_methods, reason = "...")]`.
- `unwrap` itself is allowed where the code just above it guarantees the value
  and it reads simpler than the alternative.

## Crate ownership

Crate ownership and dependency direction are owned by
`docs/architecture/backend.md`,
[ADR 0033](../../docs/adr/0033-split-core-into-base-and-feature-crates.md),
and the scoped `hardviz/core/AGENTS.md` and `hardviz/app/AGENTS.md`. For
hardware access, the direction is **Commands → Services →
`hardviz_core::platform` → `hardviz_core::providers` / OS APIs**. App wire
DTOs and their `From<core::...>` conversions are generated from the allowlist
or implemented at the boundary; follow ADR 0009.

## Platform-conditional code

- Use `#[cfg(target_os = "windows")]`, `#[cfg(target_os = "linux")]`, `#[cfg(target_os = "macos")]` for OS-specific code.
- Pure helper functions used only by platform-gated callers should use `#[cfg(any(target_os = "...", test))]` to keep them available for unit tests across all platforms.

## Testing

- Run Rust tests with cargo-nextest, as CI does: `cargo tauri-test` for the
  workspace, or `cargo nextest run -p hardviz-core` /
  `cargo nextest run -p hardviz-persistence` /
  `cargo nextest run -p hardviz-component-setup` /
  `cargo nextest run -p hardviz-product-analytics` /
  `cargo nextest run -p hardware_visualizer` for one crate. Install it once with
  `cargo install cargo-nextest --locked`. Plain `cargo test` runs the tests of
  each binary inside one shared process, so it does not give the per-test
  process isolation CI relies on; use nextest for results that match CI.
- In a sandbox, Rust tests can fail before exercising code because the default
  `HOME` is not writable. Retry with a writable temporary `HOME` while
  preserving the configured `RUSTUP_HOME` and `CARGO_HOME`. Treat
  `No space left on device` as a build-artifact/environment diagnosis before
  treating it as a code failure.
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
- A GPUI screen gets a test in `hardviz/gpui/src/views/tests/` for what the user
  does with it and what is saved. Rules that need no window stay in pure
  functions with a test beside them. See
  [`hardviz/gpui/README.md`](../../hardviz/gpui/README.md#test).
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
- To find Core or GPUI logic a change leaves untested, run cargo-mutants on the
  diff as described in `docs/development/mutation-testing.md`.
