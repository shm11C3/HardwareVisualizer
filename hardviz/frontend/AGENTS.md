# Frontend Instructions

These instructions add to the repository root `AGENTS.md` for work under
`hardviz/frontend/`. They are the frontend's shared rule;
[`frontend.md`](../../.agents/rules/frontend.md) points here.

## Boundaries

- Call the backend through generated commands from `@/rspc/bindings` and handle
  the generated Result shape.
- Use Jotai for shared frontend state. Follow the layer boundaries in
  [ADR 0027](../../docs/adr/0027-frontend-layer-boundaries-and-state-ownership.md),
  which `npm run lint:ci` enforces. Pending exceptions in
  `.config/biome/frontend-boundaries.jsonc` only shrink: never add one to make
  new code pass. Prove any edit to that file with canaries, because a mistyped
  scope silently disables the rule.
- Classify every persisted value with
  [`settings.md`](../../.agents/rules/settings.md) before choosing between
  typed Rust settings commands and Tauri Store.
- Report a failed read where its data would appear: the read hook exposes
  `hasError` and `retry` (a read several panels share is a shared-read atom
  with a loading/ready/failed state, retried by writing `"refresh"` to it), the
  panel renders `LoadFailure`, and secondary lanes log only. An empty result is
  never rendered as a failure, or the reverse. A failed user action is one
  translated `ActionFailure` line under its control (settings writes record it
  in `settingsWriteFailuresAtom`, per control action id). Only
  `hardviz/frontend/src/app/**` may use `useTauriDialog` (lint); the backend
  `error_event` listener, `useErrorModalListener` in
  `hardviz/frontend/src/hooks/tauri/useTauriEventListener.ts`, is the one other
  dialog site (app-cannot-continue tier) and uses the dialog plugin directly.
  See the Failure Reporting section of `docs/design/frontend-architecture.md`.
- Add user-visible strings to the language files under
  `hardviz/frontend/src/lang/` and use `useTranslation()`.

Read [`hardviz/frontend/README.md`](README.md),
[`docs/design-principles.md`](../../docs/design-principles.md), and `CONTEXT.md`
before introducing a new product term, persisted setting, or monitoring view.

## UX And Performance

- Preserve partial availability in the UI. Do not label missing data as zero,
  healthy, disconnected, or failed without evidence.
- Keep live, archived, daily-record, selected, and focus concepts distinct.
- Do not let high-frequency updates rerender unrelated subtrees. Add a focused
  render/behavior regression test when changing live event fan-out.
- For visual or interaction changes, inspect the rendered result at relevant
  desktop and compact viewports. A passing unit test or screenshot capture alone
  is not visual approval.
- Keep controls readable and stable across supported backgrounds and window
  states. Inspect E2E screenshots and artifacts, and verify overlays and
  first-run dialogs, before weakening E2E selectors.

## Validation

Run the smallest relevant test first, then broaden as needed:

```bash
npx vitest run path/to/focused.test.tsx
npm run lint:ci
npm test
npm run build
```
