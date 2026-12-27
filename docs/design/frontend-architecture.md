# Frontend Architecture Design

Decision: [ADR 0027](../adr/0027-frontend-layer-boundaries-and-state-ownership.md)
(accepted). Migration tracking: [#2325](https://github.com/shm11c3/HardwareVisualizer/issues/2325).

## Problem

The frontend has no enforced dependency direction and no single owner for
Jotai state. Generic layers import features, features import each other, and
atoms are declared wherever they were first needed. Those are the conditions
under which a boundary erodes one convenient import at a time.

## Layers

A layer may import from the layers listed above it, never from the layers
listed below it.

| Layer             | Paths                                                                                                                                              | May import                                                                           |
| ----------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| Foundation        | `hardviz/frontend/src/rspc`, `hardviz/frontend/src/types`, `hardviz/frontend/src/consts`, `hardviz/frontend/src/lib`, `hardviz/frontend/src/model` | Foundation only. No React, no Jotai.                                                 |
| Store             | `hardviz/frontend/src/store`, `hardviz/frontend/src/features/<f>/store`                                                                            | Foundation, plus the feature's own non-UI modules. No React or Jotai React bindings. |
| Shared hooks      | `hardviz/frontend/src/hooks`                                                                                                                       | Foundation, store                                                                    |
| UI primitives     | `hardviz/frontend/src/components/ui`, `hardviz/frontend/src/components/icons`                                                                      | Foundation. Never IPC `commands` or `events`. No Jotai.                              |
| Shared components | `hardviz/frontend/src/components/charts`, `hardviz/frontend/src/components/*.tsx`                                                                  | All of the above. Charts never import shared components.                             |
| Feature           | `hardviz/frontend/src/features/<f>`                                                                                                                | All of the above and its own feature. Never another feature.                         |
| App               | `hardviz/frontend/src/app`, `hardviz/frontend/src/main*.tsx`                                                                                       | Anything                                                                             |

The root directories (`types`, `consts`, `lib`, `model`, `store`, `hooks`,
`components`) are the shared layer, organized by kind. `lib` holds helpers any
frontend could use; `model` holds domain logic that several features, shared
hooks or components, or the app layer share, such as the Product Analytics
consent predicates, and that therefore has no single feature to live in. Grouping by
concern happens in sub-folders inside them (for example `hardviz/frontend/src/hooks/window`), never as new
top-level directories, so the path scopes above stay fixed.

Within a feature, `store/` and `hooks/` import their own feature through a
closed allow-list rather than an open exemption:

- `store/` may import the feature's `store`, `types`, `consts`, `utils`, and
  `model` modules.
- `hooks/` may import the same modules plus the feature's `hooks`.
- Feature root modules such as `hardware/gpuIdentity` are allowed by name.

A feature's `model/` holds its domain logic: pure functions that know the
feature's data, such as turning a command's answer into chart series. A
function that only calls a command for a hook is part of that hook's read
path and lives in `hooks/`. Its `utils/` is only for helpers that would read
the same in any feature.

An allow-list is used because specifiers carry no file extension, so a deny
pattern cannot tell a screen component from a logic module.

Two rules close the obvious bypasses:

- **No parent-relative imports.** Every import that leaves its own directory
  uses `@/`, because the path rules match the specifier as written.
- **No barrels and no `export *`.** Every dependency stays visible at the
  import site.

## State Ownership

| Where                        | Declare atoms | Write atoms      | Read atoms          |
| ---------------------------- | ------------- | ---------------- | ------------------- |
| `store/` modules             | yes           | in derived atoms | yes                 |
| Hooks                        | no            | yes              | yes                 |
| Components and the app layer | no            | no               | `useAtomValue` only |

- `hardviz/frontend/src/store` holds cross-feature state, including Application Preferences,
  which live in `hardviz/frontend/src/store/settings.ts` with their hook in
  `hardviz/frontend/src/hooks/settings/useSettingsAtom.ts`. `hardviz/frontend/src/features/<f>/store` holds state owned by
  one feature.
- The app mounts exactly one Jotai `Provider` per window, at the composition
  root (`AppStateProvider`). That store is the unit of reset: error-boundary
  recovery remounts the Provider, so the app restarts from initial state.
  `createStore` and `getDefaultStore` stay out of production code. Tests mount
  their own Provider with a seeded store.
- Module-scope `let` is allowed only in store modules, because only there is it
  visible as owned state. Anything shared between hook instances becomes an
  atom or store-keyed state, for example the `WeakMap` keyed by the Jotai store
  that `useProcessInfo` uses.
- The persistence boundary does not change. Application Preferences still
  persist through typed Rust settings commands, and Tauri Store remains only
  for UI-local state.

### Live metrics subscriptions

The monitor stream writes about twenty atoms once a second. Render cost scales
with who subscribes to them and what sits under those subscribers, not with the
number of writes (the 19 writes batch into one commit), so three rules keep a
tick from fanning out ([#1638](https://github.com/shm11c3/HardwareVisualizer/issues/1638)):

1. **The listener never publishes a new reference for an unchanged value.**
   `useHardwareEventListener` writes every non-history map or array with a
   functional update that returns the previous value when the new one is
   shallow-equal (`shallowEqualRecord` / `shallowEqualArray` in
   `hardviz/frontend/src/lib/shallowEqual.ts`). Jotai skips subscribers whose value is
   `Object.is`-equal, so an unchanged map costs nothing. History atoms are the
   exception: they change every sample.
2. **Components subscribe to the narrowest derived atom.** A component that
   needs a count, a flag, or one adapter's value reads a derived scalar or
   per-key atom from the owning `store/` module (`processorCountAtom`,
   `hasCpuUsageHistoryAtom`, `gpuAdaptersAtom`, `gpuTemperatureValueAtom`, ...),
   never a whole history or map to take one value out of it. Static UI (spec
   tables, tooltips, buttons) lives in components that do not read live atoms,
   so only the elements that show a live value re-render.
3. **The numbers are guarded by a test.** `hardviz/frontend/src/features/hardware/renderFanout.test.tsx`
   mounts each live screen, replays a fixture series through the real listener,
   and holds per-screen upper bounds on components re-rendered, chart leaves
   rendered and commits per steady update. The bounds only go down: a change
   that lowers a count lowers the bound in the same change.

## Enforcement

Root `biome.jsonc` enables `noImportCycles`, `noBarrelFile`, and
`noReExportAll`. It extends `.config/biome/frontend-boundaries.jsonc`, which
holds one `noRestrictedImports` override per layer scope, plus the GritQL
plugin `.config/biome/no-module-scope-let.grit`.

| Rule                                                                                                                                                                | Mechanism                                                                                  |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| Downward-only imports, no cross-feature imports                                                                                                                     | `noRestrictedImports` pattern groups per scope                                             |
| Alias-only cross-directory imports                                                                                                                                  | `../**` in every scope's group                                                             |
| Jotai API placement                                                                                                                                                 | `paths.jotai.importNames` per scope, plus `jotai/**` subpaths banned outside store modules |
| UI primitives never call IPC                                                                                                                                        | `paths["@/rspc/bindings"].importNames` = `commands`, `events`                              |
| No bypass through namespace imports                                                                                                                                 | `*` is listed wherever specific names are restricted                                       |
| No OS error dialogs from the hardware feature                                                                                                                       | `paths["@/hooks/tauri/useTauriDialog"]` banned in the `features/hardware` overrides        |
| No module-scope `let` outside store modules                                                                                                                         | GritQL plugin through an override                                                          |
| No cycles, barrels, or `export *`                                                                                                                                   | `noImportCycles`, `noBarrelFile`, `noReExportAll`                                          |
| File name matches its export: components PascalCase `.tsx`, other modules camelCase `.ts`, `hardviz/frontend/src/components/ui` kebab-case, tests either of the two | `useFilenamingConvention` overrides in root `biome.jsonc`                                  |

The restricted Jotai names follow jotai's root exports. Jotai 3 added
`useAtomValueRaw`, `useAtomValueRawSync`, and `INTERNAL_overrideCreateStore`,
and a new export is allowed until it is listed. Re-check the lists against
the package's exports whenever jotai is upgraded.

Test files are outside the boundary scopes. They legitimately seed a
`createStore` and import across layers to build fixtures.

`hardviz/frontend/src/main*.tsx` and `hardviz/frontend/src/e2e/**` are composition roots and test
infrastructure, so they are also unscoped.

Every feature has three overrides: UI, `hooks/`, and `store/`. A feature
directory with no overrides of its own falls into a catch-all that bans every
`@/features/**` import, including its own. A new feature therefore fails lint
until it gets its own overrides.

### Pending exceptions

A target constraint that the code still violates is recorded in the boundary
file as a pending exception tagged with the #2325 slice that removes it.
Negated patterns (`!@/features/settings/**`) exempt one dependency, and
commented-out entries disable one API or pattern.

No pending exceptions remain as of the state-ownership slice (S5): every
constraint in the boundary file is enforced.

These rules keep the pending list honest:

- The list shrinks only. Each migration slice deletes the exceptions it
  resolves, and it is empty now.
- New code that needs a new exception is a design discussion, not a config
  edit.
- The app override covers `hardviz/frontend/src/app/**` and must stay last, so the app layer
  keeps its own rules wherever other scopes overlap it.

### Biome behaviors this relies on

These behaviors were verified on Biome 2.5.

- **A later override replaces the options of a rule configured earlier for the
  same file. It does not merge them.** Scopes must stay disjoint, every
  override must carry its complete set, and the app override must stay last.
- `noRestrictedImports` group patterns are gitignore-style and support
  negation (`!`).
- Plugin paths in an extended config resolve from the repository root.
- The snippet `let $x = $y` does not match in GritQL, while `const $x = $y`
  does. The plugin therefore matches `JsVariableDeclaration()` by source text.
- Plugin diagnostics are suppressed with `// biome-ignore lint/plugin: <reason>`.
- `biome lint` prints only 20 diagnostics by default. Use `--max-diagnostics`
  when counting.

Changes to the boundary file have to be proven against canaries, because a
mistyped scope does not fail. It silently disables the rule. To prove a
change, place one file per affected scope with one import that each
constraint must reject and one that it must allow, then confirm the
diagnostics line by line.

## Failure Reporting

A failed read or action is reported on two axes. Blast radius decides the
surface; who started the work decides when it may interrupt.

| Tier                | Surface                                                                                                                              | When                                                                                                                             | Examples                                                              |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------- |
| App cannot continue | Blocking dialog (`useTauriDialog`, backend `error_event`)                                                                            | Immediately                                                                                                                      | Database cannot open, conversion failed                               |
| One panel's read    | Failure state where the data would appear, with retry                                                                                | Never interrupts; automatic refreshes keep retrying                                                                              | Insight charts, Cooling panels, Storage Health, process table         |
| Secondary lane      | Nothing in the UI; log only                                                                                                          | Never                                                                                                                            | Fan and ambient lanes next to a primary series                        |
| User action failed  | One translated line under the control that was used (`hardviz/frontend/src/components/ActionFailure.tsx`); no toast, no retry button | Immediately, once; the next successful write of the same control (action id) clears only its own entry, never an unrelated write | Settings toggles, tray and autostart actions, background image upload |

Rules that follow from the axes:

- A read hook exposes `hasError` (and `hasLoaded` when the panel needs to
  tell "not yet" from "empty"), and a `retry` function. It never opens a
  dialog. The panel renders the shared failure component
  (`hardviz/frontend/src/components/LoadFailure.tsx`) in place of the data. A read that more
  than one panel shares is a shared-read atom instead, described below.
- A failed read is a distinct state from an empty result (DP-02). Empty data
  renders the panel's empty state; a failure renders the failure state.
- Failure copy is translated and does not embed Rust error strings. The
  technical detail goes to `console.error` and to the App's log at `warn`
  with the query arguments, which is what makes a report reproducible.
- Once a failure is a state, interval refreshes cannot stack notices, so no
  per-streak dedup is needed for the UI. Logging may dedup per streak.
- The failure state is only for a failed query. Domain states the Cooling
  Insight already models (establishing baseline, recording coverage, sensor
  unsupported) stay their own states and are never rendered as failures.

- A failure is attributed to one control. The id is the setting key when the
  control owns the whole setting (`theme`), or `<key>.<part>` when several
  controls write parts of one setting (`hardwareArchive.retentionDays`,
  `hardwareArchive.scheduledDeletion`, `environmentalSensors.device`). Hooks
  that are not settings use a named action (background image: `upload` and
  `delete`; selecting an image is a write of `selectedBackgroundImg`). One id
  per control the user can operate; each control lists exactly its own ids.
  Failures are held per id, so a second control failing does not hide the
  first, and only the next success of the same id clears its own entry, never
  an unrelated write.
- A failed user action is state, not a dialog. The optimistic update has
  already rolled the control back, and the line under the control says why.
  Application Preference writes record failures in
  `settingsWriteFailuresAtom` (`hardviz/frontend/src/store/settings.ts`, owned by the store
  layer, written by `useSettingsAtom`, whose every write goes through
  `persistOptimistic` (apply, write, roll back) or `persistThenApply` (write,
  then apply), so a failure is recorded or cleared once per write). A control asks `useSettingWriteFailure`
  (or renders `SettingWriteFailure`) for its action ids. The backend detail is
  kept in that state and in `console.error`, never in the copy.
- A shared hook that several components use (`useBackgroundImage`) returns the
  failure as state, and the component that owns the control renders it.
- A flow that is already a modal dialog keeps the native dialog: the startup
  dialogs and `FullScreenExit` in `hardviz/frontend/src/app/`, which are the only places that
  may import `useTauriDialog`. The one other dialog site is the backend
  `error_event` listener in `hardviz/frontend/src/hooks/tauri/useTauriEventListener.ts` (the
  app-cannot-continue tier); it uses the dialog plugin directly, not
  `useTauriDialog`. In-app modals such as the restart prompt (`NeedRestart`,
  an `AlertDialog`) are not native dialogs and are unaffected by this rule.

Enforcement: no layer outside `hardviz/frontend/src/app/**` may import `useTauriDialog`
(`noRestrictedImports` in every layer override and the `hardviz/frontend/src/main*.tsx` entry-point override; `useTauriEventListener.ts`
calls the Tauri dialog plugin directly and needs no exception).

### Shared reads

A read stays a hook in the one panel that renders it. A read that feeds
several panels, or that would otherwise be passed down through a component
that only forwards it, is a shared-read atom in a `store/` module
(`createSharedRead` in `hardviz/frontend/src/features/hardware/store/sharedRead.ts`; the Cooling
reads in `coolingReads.ts` are the first users). The convention:

- **Three states.** The atom reads as `{ kind: "loading" }`,
  `{ kind: "ready"; params; data }` or `{ kind: "failed"; params }`, where
  `params` are the exact values the request was made with. The underlying
  async atom never rejects: the fetch is caught and becomes `failed`, which
  stays distinct from an empty `ready` result. A panel switches on `kind`,
  renders `LoadFailure` for `failed`, and gets its retry from a small hook
  that writes `"refresh"` to the atom (`atomWithRefresh` underneath).
- **`unwrap` lives in the store module.** `jotai/utils` is importable only
  there. The async atom is unwrapped with a fallback that carries the previous
  value out, and a derived atom applies the params rule, because `unwrap`'s
  fallback only receives the previous value, not the params the new request is
  for. The rule: a previous value is shown only if its `params` equal the
  current ones, otherwise the state is `loading`. A period change therefore
  shows loading and never the old period's data under the new label, while a
  periodic refresh of the same params keeps the last data visible until the
  new one lands. A retry from a failure reads as `loading`, so "Try again" has
  a visible response. Params are compared with `Object.is`, so they are
  primitives.
- **No request-id guard.** Jotai drops a superseded promise on its own, so the
  per-hook request counter is deleted for atomised reads. Hooks that stay hooks
  keep theirs.
- **Lifetime follows the subscribers.** Subscribers share one request, and
  nothing fetches while no panel is subscribed. No atom schedules its own
  refetch: a periodic refresh is a hook (for example
  `useCoolingArchiveRefresh`) that holds the interval while its panel is
  mounted and writes the atom. A settled read is refetched once when a later
  visit subscribes; a request still in flight is reused, not duplicated.

### Call-site classification

| Call site                                                                                        | Tier                                                               | Status                                                                                           |
| ------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------ |
| Insight main chart hook, Cooling hooks, process stats, snapshot                                  | One panel's read                                                   | Done in #2311; Cooling reads shared by several panels are shared-read atoms (#2390)              |
| GPU archive names, hardware inventory, process list polling                                      | One panel's read, or log only when the screen renders without them | Done in #2311                                                                                    |
| Dashboard Storage Health reads                                                                   | One panel's read                                                   | Done in #2311                                                                                    |
| Settings toggles and actions (`useSettingsAtom`, tray, autostart, elevation, documentation link) | User action failed                                                 | Done in #2388: `ActionFailure` under the control                                                 |
| Background image upload, select and delete                                                       | User action failed                                                 | Done in #2388: failure state from `useBackgroundImage`, rendered by the upload and list controls |
| External Component Setup run                                                                     | User action failed                                                 | Done in #2388: `ActionFailure` under the component card                                          |
| License page reads                                                                               | One panel's read                                                   | Done in #2388: `LoadFailure` with retry                                                          |
| F11 window decoration toggle (`useKeydown`)                                                      | Keyboard action, no control on screen                              | Log only                                                                                         |
| Startup reads without a control: selected background image, background image list                | Automatic read                                                     | Log only                                                                                         |
| Settings load at startup (`loadSettings`, shown by `AppContent`)                                 | App cannot continue as configured                                  | Dialog kept in `hardviz/frontend/src/app/App.tsx`; the hook only logs and returns `false`        |
| Startup dialogs and `FullScreenExit` in `hardviz/frontend/src/app`                               | Already inside a dialog flow                                       | Dialog kept; the only importers of `useTauriDialog`                                              |
| Backend `error_event` (`useErrorModalListener`)                                                  | App cannot continue                                                | Unchanged                                                                                        |

## Migration

The migration is complete. It landed as five stacked slices tracked in #2325:

| Slice | Change                                                                                        | PR    |
| ----- | --------------------------------------------------------------------------------------------- | ----- |
| S1    | `@/` alias instead of parent-relative imports                                                 | #2374 |
| S2    | Shared chart vocabulary in foundation; generated settings types                               | #2375 |
| S3    | Application Preference state in `hardviz/frontend/src/store` and `hardviz/frontend/src/hooks` | #2376 |
| S4    | `hardviz/frontend/src/app/` composition layer                                                 | #2377 |
| S5    | Atoms only in store modules; `chart.ts` split by subject                                      | #2380 |

A future structural change to these boundaries follows the same pattern:

- Record a pending exception only for code that already exists.
- Remove the exception in the change that fixes that code.
- Run `npm run lint:ci`, `npm run build`, and `npm test` before merging.
- If the change alters live event fan-out, add the focused regression test
  that `hardviz/frontend/AGENTS.md` requires.

## Open Questions

- Whether presentation components may call IPC `commands` directly, or only
  hooks may. Today only UI primitives are restricted. Read hooks now own the
  failure state, which pulls reads into hooks; the remaining question is
  operation commands called from components.
- Whether a user-action failure needs a surface that outlives its screen.
  Every current site is a settings row or a control with its own panel, so
  the inline line is enough; a cross-screen notice would need a demonstrated
  case first.
