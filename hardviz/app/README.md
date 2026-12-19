# hardware_visualizer (hardviz/app)

Tauri-aware app crate for HardwareVisualizer.

This crate is the upper half of the Core / App split introduced by
[#1402][issue-1402]. It depends on [`hardviz-core`](../core) via a workspace
path dependency and is the only crate in the workspace that links against
`tauri`. Everything that requires an `AppHandle`, a window, or a Tauri plugin
lives here; everything else belongs in `hardviz-core`.

[issue-1402]: https://github.com/shm11C3/HardwareVisualizer/issues/1402

The MSI-bundled Windows sensor service is a separate executable. This crate owns
its MSI feature, setup/status commands and deliberate elevated-startup
setting; Core owns authenticated IPC and providers. See the
[service owner guide](../sensor-service/README.md).

## Responsibilities

- Expose Tauri commands as the UI ↔ backend boundary; generate the matching
  TypeScript bindings via `tauri-specta`.
- Translate Core `MetricsSnapshot` events into Tauri events the frontend
  consumes (`HardwareMonitorUpdate`). This is the only place that calls
  `window.emit(...)` for sensor updates.
- Drive App startup: resolve OS-specific paths, hand the SQLite, native
  database, and marker paths to Core, surface the Core preflight result to
  the user (recovery dialog, restart), bring up Tauri plugins.
- Own the native database lifecycle: `app::native_lifecycle::NativeLifecycleOwner`
  tracks which of five states the conversion is in, and
  `app::native_conversion::run_conversion` drives an explicit,
  user-triggered conversion from SQLite to native (never started
  automatically; production calls it only through PR #2220's trigger,
  merged). `app::native_maintenance` retires the SQLite source (renamed
  in place with a `.retired` suffix) once a later boot finds native
  authoritative and verified.
- Own UI-only settings (theme, language, line graph styling, burn-in shift,
  temperature unit, background image, …) that have no effect on Core.
- Own App-side services for background images, language, settings, system
  lifecycle, UI-local state, and App DTO conversion.
- Hold worker handles (`WorkersState`) so the App can terminate Core
  controllers and adapters cleanly on quit.

## Module layout

```text
hardviz/app/src/
├── lib.rs                ← run() — Tauri builder, command registration, setup hook
├── main.rs               ← thin binary entry point
├── commands/             ← Tauri command handlers (UI boundary)
│   ├── background_image.rs
│   ├── hardware.rs
│   ├── settings.rs
│   ├── system.rs
│   ├── ui.rs
│   └── updater.rs
├── services/             ← App-side business logic
│   ├── background_image_service.rs
│   ├── gpu_service.rs / memory_service.rs / motherboard_service.rs / network_service.rs / …
│   ├── hardware_service.rs
│   ├── language_service.rs
│   ├── settings_service.rs
│   ├── system_service.rs
│   └── ui_service.rs
├── adapters/             ← Core EventBus → App outputs
│   ├── window.rs           subscribes to MetricsSnapshot, emits HardwareMonitorUpdate
│   └── tray.rs             subscribes to MetricsSnapshot, updates tray widget output
├── app/                  ← App lifecycle helpers
│   ├── startup.rs          DB preflight error dialog + reset-and-restart flow
│   ├── native_lifecycle.rs NativeLifecycleOwner + DatabaseLifecycleState
│   ├── native_conversion.rs explicit SQLite→native conversion driver
│   └── native_maintenance.rs SQLite retirement + native artifact cleanup
├── lifecycle.rs          ← close-to-tray, second instance, and run-event policy
├── webview_memory.rs     ← Windows hidden-WebView suspend and resume lifecycle
├── webview_recovery.rs   ← Windows WebView2 browser-crash restart
├── workers/              ← WorkersState — holds Core controller / adapter handles
├── tray/                 ← tray widget windows, surface helpers, and UI policy
├── infrastructure/       ← App identity, app data directory, and App-only DB code
│   ├── app_identity.rs     bundle identifier, product name, and version per build flavor
│   ├── app_data_dir.rs     app data directory for the current identity
│   └── database/migration.rs   SQL migration definitions (run by Core's migrator)
├── models/               ← App-side DTOs (HardwareMonitorUpdate, settings, storage health, …)
├── enums/                ← App-side enums (TemperatureUnit, hardware, settings, …)
├── utils/                ← Domain-neutral helpers (color, logger setup)
└── _tests/               ← Unit and command-level tests
```

## Design rules

These rules are inherited from #1402 and apply across the App crate:

1. **`hardviz-core` is the source of truth for sensor state.** Commands read
   through Core APIs (`HistoryStore`, `MetricsSnapshot`) — never through a
   `Mutex` reached out of Core internals.
2. **All `MetricsSnapshot → window.emit(...)` translation lives under
   `adapters/`.** The collector loop in Core never touches `AppHandle`.
3. **App lifecycle is App-owned.** Window creation, plugin wiring, shutdown,
   and any process-restart logic stay under `hardviz/app/`. Core lifecycle is
   driven by App-side controllers (`SystemMonitorController`,
   `ArchiveController`, `StorageHealthController`, `WindowAdapter`,
   `TrayAdapter`) held in `WorkersState`.
4. **UI-only settings stay App-side.** Theme, language, line graph styling,
   burn-in shift, `temperatureUnit`, and similar fields are owned here.
   Presentation conversions (e.g. °C → °F) happen in App, not in Core.
5. **No business logic in `commands/`.** Commands validate input, format
   output, and delegate to a service or to the Core API.

## Service categories

`hardviz/app/src/services/` contains both thin Core wrappers and App-owned
services:

- `gpu_service`, `memory_service`, `motherboard_service`, and
  `network_service` wrap Core platform APIs and convert results into App DTOs or
  App error types.
- `hardware_service` aggregates Core history, Core platform data, and provider
  data into App-facing system information.
- `settings_service`, `background_image_service`, `language_service`,
  `system_service`, and `ui_service` own App-side behavior, Tauri-aware state,
  or UI-local persistence.

## Backend layering

Within the App crate, the layering follows the existing
[`docs/architecture/backend.md`](../../docs/architecture/backend.md):

```text
Commands → Services → (Core API)         ─ App-owned
                    ↘ (Core: Platform → Infrastructure → OS APIs)
```

The `platform/` and `infrastructure/providers/` directories that the
architecture document references now live in [`hardviz/core/src/`](../core); the
App crate's `infrastructure/` keeps only App-specific code: the App's identity
and data directory (`app_identity.rs`, `app_data_dir.rs`) and `database/`
(the ordered schema migration definitions, executed at startup by Core's
migrator in `hardviz_persistence::database::migrate`). The native
database's own dispatch boundary, schema, and single-owner runtime live in
Core (`hardviz_persistence::database::{dispatch, native_database}`);
`app/native_lifecycle.rs`, `native_conversion.rs`, and `native_maintenance.rs`
own only the App-side decision of which engine is authoritative and the
explicit, user-triggered conversion between them.

## Frontend integration

- TypeScript bindings are generated by `tauri-specta` from the
  `collect_commands![ ... ]` macro in `lib.rs`. Output: `hardviz/frontend/src/rspc/bindings.ts`
  (do not edit by hand — regenerate via `npm run tauri:dev`).
- New backend commands must be added to `collect_commands![...]` in
  `hardviz/app/src/lib.rs` to be exposed to the frontend.
- Backend errors are surfaced to the frontend via `error_event`; the
  frontend renders them through `useErrorModalListener`
  (`hardviz/frontend/src/hooks/useTauriEventListener.ts`).

## Build & test

From the repository root:

```bash
# Desktop dev mode (regenerates TypeScript bindings)
# Uses the HardwareVisualizerDev app identity and separate app data.
npm run tauri:dev

# Production build
npm run tauri build

# Cargo aliases (CI parity)
cargo tauri-fmt
cargo tauri-lint
cargo tauri-test
```

The `cargo tauri-*` aliases are defined in `.cargo/config.toml` at the
workspace root and operate on the full workspace, including `hardviz-core`.

## References

- Epic: [#1402 — split backend into Tauri-independent Core and thin App
  adapters][issue-1402]
- Backend architecture: [`docs/architecture/backend.md`](../../docs/architecture/backend.md)
- Core crate: [`hardviz/core/README.md`](../core/README.md)
- Top-level user-facing README: [`README.md`](../../README.md)
