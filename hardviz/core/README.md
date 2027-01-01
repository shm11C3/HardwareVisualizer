# hardviz-core

Tauri-independent core crate for HardwareVisualizer.

`hardviz-core` (library name `hardviz_core`) owns sensor collection, the
in-process event bus, and Core-consumed settings. It is the lower half of
the Core / App split introduced by [#1402][issue-1402]: everything that does
not need a Tauri context lives here or in a feature crate in a subdirectory
of `hardviz/core/`, and the Tauri app crate ([`hardviz/app/`](../app)) depends
on them via path dependencies.

[ADR 0033](../../docs/adr/0033-split-core-into-base-and-feature-crates.md)
makes this crate the base that the feature crates depend on. It must not
depend on any of them. A part moves out only when its dependencies, privilege
or process differ from the rest of Core: SQLite and DuckDB persistence lives in
[`hardviz-persistence`](persistence/README.md), and External Component Setup
execution in [`hardviz-component-setup`](component-setup/README.md).

[issue-1402]: https://github.com/shm11C3/HardwareVisualizer/issues/1402

## Responsibilities

- Sample CPU / memory / GPU / process metrics on a periodic loop.
- Hold sensor history (ring buffers) behind a Core-owned read API.
- Publish each tick as a `MetricsSnapshot` on a single in-process broadcast bus
  that any number of subscribers (window, future tray / overlay / alerts) can
  fan out from.
- Derive the Storage Health device identity that Live Storage Health and the
  Storage Health Record share.
- Hold the subset of on-disk settings whose values change Core behavior.
- Expose the platform abstraction (Windows / Linux / macOS) and the
  low-level providers (sysinfo, NVAPI, WMI, procfs, …) used by it.

## Design rules

These rules are enforced by structure, not by review:

1. **No `tauri` dependency.** No crate under `hardviz/core/` lists a `tauri*` or
   `specta*` dependency, so any `use tauri::*;` in Core fails to compile.
   [`tests/tauri_independence.rs`](tests/tauri_independence.rs) rejects such a
   direct dependency, which Cargo itself would accept.
2. **No `window.emit(...)` in Core.** Emitting a Tauri event needs the `tauri`
   crate, which rule 1 keeps out. Core publishes `MetricsSnapshot` to
   `EventBus`. Translating a snapshot into a Tauri event is an App-side
   concern (`hardviz/app/src/adapters/window.rs`).
3. **No dependency on a feature crate.** `hardviz/core/Cargo.toml` lists no
   other workspace crate, so a feature crate can depend on Core without a
   cycle. Persistence's own rules, including that it never shares state with
   the collector, live in its [README](persistence/README.md).
4. **Settings split by consumer.** `CoreSettings` deserializes only the keys
   that affect Core (currently `hardwareArchive`). UI-only keys (`theme`,
   `language`, `lineGraph*`, `temperatureUnit`, …) stay App-side. Both crates
   read the same JSON file, but only the App writes it.
   `CoreSettings::merge_into_document` merges Core's sections into the
   document the App's single writer holds, so App-owned keys survive and the
   two owners cannot overwrite each other (#2538).
5. **Presentation lives in App.** Core stores temperatures in °C; conversion
   to °F is done in the App-side adapter, not in the collector.

## Module layout

```text
hardviz/core/src/
├── lib.rs
├── event_bus.rs           ← tokio broadcast<MetricsSnapshot> fan-out
├── storage_health.rs      ← Storage Health device identity and SMART values
├── external_component_setup/ ← setup plan, catalog, status and result types
├── collector/             ← sampling loop + history ring buffers
│   ├── history.rs           HistoryStore (Arc<Mutex<...>> behind a read API)
│   ├── sampling.rs          sample_system / sample_gpu cycle
│   └── system_monitor.rs    SystemMonitorController (drives the tokio task)
├── settings/              ← Core-consumed settings (subset of settings.json)
│   ├── mod.rs               CoreSettings (load / save with App-key merge)
│   ├── hardware_archive.rs  HardwareArchiveSettings
│   └── storage_health.rs    Storage Health settings and identity key
├── platform/              ← Cross-platform hardware access
│   ├── traits.rs            Memory / GPU / Network / Motherboard traits
│   ├── factory.rs           PlatformFactory (compile-time OS selection)
│   ├── windows/  linux/  macos/
├── providers/             ← External I/O backing the platform layer
│                            (sysinfo / NVAPI / WMI / procfs / DRM / …)
├── monitoring/            ← Monitoring state types
├── models/                ← Shared data types (MetricsSnapshot, GpuMetric, …)
├── enums/                 ← Cross-cutting enums (errors, hardware, settings)
└── utils/                 ← Logger macros, formatters, IP / rounding helpers
```

Feature crates sit beside `src/` in this directory. Persistence workers, the
`dispatch` boundary and the native database runtime live in
[`hardviz-persistence`](persistence/README.md) at `hardviz/core/persistence/`.
The setup download, installation and refresh live in
[`hardviz-component-setup`](component-setup/README.md) at
`hardviz/core/component-setup/`.

## Windows Sensor Service

Core owns the versioned local IPC client and privileged provider implementation
under `sensor_service/`. The separate [`sensor-service`](../sensor-service/README.md)
executable hosts only privileged Windows sampling. The ordinary Core collector
keeps fallback, EventBus and persistence in the app; a service disconnect never
starts an app-local PawnIO provider or a second archive owner.

## Provider inventory

`hardviz/core/src/providers/` contains lower-level data access helpers
used by the platform layer and Core services.

Cross-platform providers:

- `sysinfo_provider.rs` reads CPU and storage facts through `sysinfo`. The
  collector refreshes live CPU usage, memory, and process data on its periodic
  loop; the provider refreshes CPU frequency on demand when CPU hardware facts
  are requested. That value can be static; the live CPU clock in
  `MetricsSnapshot` comes from the platform providers below, and
  `cpu_clock.rs` picks the fastest core for all of them.
- `smartctl.rs` wraps the external `smartctl` command and parses SMART data.

Windows providers:

- `windows/wmi_provider.rs` reads Windows WMI data for memory, motherboard, and
  network-related facts.
- `windows/nvapi_provider.rs` reads NVIDIA GPU data through NVAPI.
- `windows/nvml_provider.rs` reads why an NVIDIA GPU is limiting its clocks from
  the driver's NVML library, with a bounded wait. `nvml_clock_limits.rs` holds
  the meaning of the reason bits for the Windows and Linux providers.
- `windows/adl_provider.rs` reads AMD GPU sensors through AMD ADL.
- `windows/pdh_provider.rs` reads GPU engine utilization and the live
  CPU clock through PDH.
- `windows/directx.rs` reads DXGI adapter data.
- `windows/setupdi_provider.rs` enumerates display adapters and PCI BDF
  addresses through SetupDi.
- `windows/smart.rs` reads Storage Health for each drive from DeviceIoControl,
  Windows WMI, `smartctl` and Storage Management CIM, in the order of ADR 0012.

Linux providers:

- `linux/procfs.rs` reads procfs data such as memory facts.
- `linux/cpufreq_sysfs.rs` reads the live CPU clock from the CPUFreq policies.
- `linux/net_sys.rs` reads network interface facts from Linux system files and
  commands.
- `linux/drm_sys.rs`, `linux/hwmon.rs`, `linux/kernel.rs`, and
  `linux/lspci.rs` read GPU-related data from DRM/sysfs/debugfs/lspci sources.
- `linux/nvml_provider.rs` samples detected NVIDIA DRM adapters by full PCI
  address using the system-provided NVML library. DRM detection keeps
  runtime-suspended adapters visible without querying NVML for them.
- `linux/dmidecode.rs` reads DMI hardware facts through `dmidecode`.
- `linux/smart.rs` reads SMART data through `smartctl`, including Linux device
  candidate fallback.

macOS providers:

- `macos/sysctl.rs` reads low-level values through `sysctlbyname`.
- `macos/system_profiler_displays.rs` and
  `macos/system_profiler_memory.rs` parse `system_profiler` JSON output.
- `macos/gpu.rs` and `macos/gpu_info.rs` read GPU usage and adapter facts. The
  IOReport sampler behind `gpu.rs` also reads power and the live CPU clock.
- `macos/net_sys.rs` reads network interface facts from macOS OS APIs.
- `macos/smart.rs` reads SMART data through `smartctl`, including diskutil
  candidate fallback.

Provider modules should stay below Core. App code should call Core APIs or App
services instead of reaching into providers directly.

## Build & test

`hardviz-core` is a workspace member. From the repository root:

```bash
# Build only the core crate
cargo build -p hardviz-core

# Run Core tests without spinning up a Tauri runtime (CI parity)
cargo nextest run -p hardviz-core
```

CI runs the Core tests through [cargo-nextest](https://nexte.st) with the
`ci` profile from `.config/nextest.toml`, in the `test-core` job together with
the [`hardviz-component-setup`](component-setup/README.md) tests. The
[`hardviz-persistence`](persistence/README.md) tests run in their own job,
`test-persistence`. Install it once
with `cargo install cargo-nextest --locked`. Plain `cargo test -p hardviz-core`
still works as a fallback.

Core is also covered by the workspace-wide `cargo tauri-fmt` /
`cargo tauri-lint` / `cargo tauri-test` aliases defined in
`.cargo/config.toml` at the repository root.

## Relationship to the App crate

```text
hardviz-core (this crate)
    │  ├─ publishes MetricsSnapshot on EventBus
    │  ├─ exposes HistoryStore read API
    │  └─ exposes SystemMonitorController
    ▼
hardviz/app/ (App)
    ├─ adapters::window   ─ subscribes to EventBus, emits HardwareMonitorUpdate
    ├─ adapters::tray     ─ subscribes to EventBus, updates tray widget output
    ├─ commands::*        ─ thin delegation to Core API + Tauri input/output
    ├─ app::startup       ─ wires Core setup + DB preflight error dialog flow
    └─ workers::*         ─ owns Core controller / adapter handles for shutdown
```

## References

- Epic: [#1402 — split backend into Tauri-independent Core and thin App
adapters][issue-1402]
- Architecture: [`docs/architecture/backend.md`](../../docs/architecture/backend.md)
- App crate: [`hardviz/app/README.md`](https://github.com/shm11C3/HardwareVisualizer/blob/v1.x/hardviz/app/README.md)
