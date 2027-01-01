# Group App Code by Feature

Status: proposed

This record changes how the App crate (`hardviz/app/src/`) is divided into
modules. The Core / App ownership of [ADR 0002](0002-core-app-split.md), the
Core crates of [ADR 0033](0033-split-core-into-base-and-feature-crates.md) and
the generated IPC contract are unchanged.

## Context

The App crate is divided by technical role: `commands/`, `services/`,
`models/`, `enums/` and `adapters/`. A change to one product feature
therefore spreads over several directories:

- `cooling_insight`, `external_component_setup`, `external_component_guidance`
  and `background_image` each have a file in `commands/`, `services/` and
  `models/`.
- Of the 46 commits that touched a role directory between 2026-11-23, when
  `hardviz/app/src` got its current path, and 2026-12-27, 26 touched more than
  one. The count includes `workers/` and `app/`.

A role directory also hides which feature owns a file:

- `commands/hardware.rs` holds 32 commands for live usage, hardware details,
  the compatibility report, Storage Health, volume capacity and the Hardware
  Archive.
- `services/external_sensor_device_service.rs` writes the evidence cache of
  `services/hardware_compatibility_service.rs`, whose tests call back into it.
  Nothing in the layout shows that the two belong together.

Imports also run upward today. All 12 Cooling Insight commands call the
database gate in `app/database_availability.rs`, several commands take
`workers::WorkersState`, and the settings types use `TrayWidgetSettings` from
`tray/`.

Two parts already have the other shape. `analytics/` keeps its logic in one
module, and the frontend groups its code under `features/`
([ADR 0027](0027-frontend-layer-boundaries-and-state-ownership.md)).

## Decision

1. **App code that serves one product feature lives in one module**,
   `hardviz/app/src/features/<feature>/`. The roles become files inside it, and
   a feature has only the files it needs:

   ```text
   hardviz/app/src/
   ├── features/
   │   └── cooling_insight/
   │       ├── mod.rs
   │       ├── commands.rs     Tauri commands
   │       ├── service.rs      use cases and Core API calls
   │       └── models.rs       wire DTOs
   ├── settings/               shared by most features
   ├── identity/, database/    shared App foundations
   ├── external_component_guidance/, report_evidence/    state several features use
   ├── adapters/, tray/, workers/, app/, lifecycle.rs
   └── lib.rs                  composition root
   ```

2. **The role rules stay.** Commands validate and delegate, services hold the
   use case, and presentation conversion stays at the App boundary. Only the
   place of the files changes.
3. **Imports point one way**: composition (`lib.rs`, `app/`, `workers/`,
   `adapters/`, `tray/`) → features → shared modules. A feature does not
   import another feature. Code two features need moves to a shared module, or
   to Core when it is a hardware fact. Two parts that need each other are one
   feature. The imports of today that break this rule are resolved as follows:

   | Import                                                                                                                                | Resolution                                                                                                                                                                                                                                                                                                               |
   | ------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
   | `app::database_availability` and the `app::native_lifecycle` state it reads                                                           | Move to the shared `database/`. They need only the schema definitions and Core                                                                                                                                                                                                                                           |
   | `tray::widget::TrayWidgetSettings`, `commands::settings::AppState`                                                                    | Move to the shared `settings/`, which persists and holds them                                                                                                                                                                                                                                                            |
   | `workers::WorkersState` in a feature                                                                                                  | Composition code registers each handle a feature reads as its own managed state, typed with Core types: the SwitchBot provider, the two on-demand collectors and the latest `MetricsSnapshot`. Two features can then read one handle without importing each other. Each handle changes in the slice of its first feature |
   | `WorkersState::switchbot_scan`, which the SwitchBot command stops                                                                     | Becomes managed state in the same way. The ambient sensor feature stops it when the source is turned off, and `WorkersState` still drains it at shutdown, in the current order                                                                                                                                           |
   | `ReportEvidenceCache`, written by the hardware details, Storage Health and external sensor reads and read by the compatibility report | Moves to a shared `report_evidence/`. It takes plain evidence values, not the DTOs of the features that write it                                                                                                                                                                                                         |
   | `ExternalComponentGuidanceState` and the guidance key normalizer, used by hardware commands, settings and `adapters/`                 | Move to a shared `external_component_guidance/`. The guidance and setup commands form the feature                                                                                                                                                                                                                        |
   | Settings commands that act on a feature: the SwitchBot source and the guidance acknowledgement                                        | Move to the ambient sensor and External Component features, which call the shared settings writer. `settings/` imports no feature and no composition module                                                                                                                                                              |
   | `set_product_analytics_consent`, which calls `AnalyticsService`                                                                       | Moves next to the analytics commands. Analytics uses settings, not the reverse                                                                                                                                                                                                                                           |
   | `set_elevated_startup_mode`, which restarts the App                                                                                   | Moves to the composition code that owns restart, and calls the shared settings writer                                                                                                                                                                                                                                    |
   | `window_appearance_service`, called by the transparency and blur commands and at startup                                              | Moves into `settings/`. It only applies saved settings to the window                                                                                                                                                                                                                                                     |
   | Commands that drive the whole process: database conversion, application restart and quit, update installation                         | Not features. They stay with the composition code they call                                                                                                                                                                                                                                                              |

4. **Settings stay shared.** Settings types and `settings_service` are used
   across commands, services, adapters, analytics and the tray, and one writer
   owns the settings document. Splitting them by feature would split that
   writer.
5. **A feature is a product capability, not a hardware kind or a screen.** Use
   the terms of [CONTEXT.md](../../CONTEXT.md). GPU, memory and network reads
   that serve the same live view belong to one feature.
6. **Core keeps its own axis.** `platform/` and `providers` isolate the
   differences between operating systems and vendors, and one provider serves
   many features. ADR 0033 decides when a part of Core leaves the base crate.

## Migration

Each slice moves one feature in one PR, changes no behavior, and leaves
`hardviz/frontend/src/rspc/bindings.ts` unchanged.

1. **Preparation.** Move the database gate and the lifecycle state it reads to
   `database/`, so that the pilot can follow the import rule.
2. **Pilot: `cooling_insight`.** It takes the command, service and model files of
   that name, and `models/hardware_change.rs`: only Cooling Insight uses the
   Hardware Change DTOs, and they build on its own. After slice 1 it needs no
   other boundary change. The slice also adds a test that fails when a feature
   imports another feature or a composition module, because the Rust module
   system does not forbid that inside a crate.
3. **Review the pilot.** Continue only if the feature reads better in one
   place. Otherwise revise or drop this record and move the pilot back.
4. **Settings and the features whose files already line up**: `settings/` with
   the types it takes over and without the commands it gives up, then External
   Component guidance and setup, the ambient sensor, and background images.
5. **Split `commands/hardware.rs`** into live hardware, the compatibility
   report with external sensor devices, Storage Health with volume capacity,
   and Hardware Archive history. `report_evidence/` leaves the compatibility
   service first, because three of these features use it. These slices decide
   real boundaries.
6. **`analytics/`** moves last, if at all. `.review-policy.yaml` requires a
   maintainer's approval by its path, so the move must update that rule in the
   same PR. Its CPU read must also stop going through `hardware_service`, which
   becomes feature code in slice 5.

Until a feature moves, its code stays where it is. New features start under
`features/` once the pilot is accepted.

## Alternatives Considered

- **Keep the role directories.** No migration cost, and a reader who looks for
  "all commands" finds them in one place. `collect_commands![...]` in `lib.rs`
  already gives that list, while no place lists the parts of one feature.
- **Split only the large files.** Dividing `commands/hardware.rs` alone makes
  that file smaller, but each feature stays spread over the role directories.
- **One crate per App feature.** Cargo would enforce the import direction, but
  ADR 0033 splits crates by dependency, privilege or process, and App features
  differ in none of them.
- **Group Core by feature too.** A provider such as NVML serves live
  monitoring, the archive and performance analysis, so most providers would
  have no single owner.
- **Move everything in one PR.** It would conflict with every open App change
  and leave no point at which to judge the layout.

## Consequences

- A feature change stays mostly inside one directory, and a new edge between
  features becomes visible.
- Until the migration ends, the App has two layouts.
- Module paths change with each slice. Tauri generates helper items beside each
  command, so `collect_commands![...]` must name the module that defines the
  command.
- Each slice updates the App sections of
  [`docs/architecture/backend.md`](../architecture/backend.md) and
  [`hardviz/app/README.md`](https://github.com/shm11C3/HardwareVisualizer/blob/v1.x/hardviz/app/README.md) for what it moves.
- Deciding whether code belongs to a feature or a shared module becomes a
  recurring review question. Shared modules need an owner's name; a general
  `common` module would recreate the current problem.
