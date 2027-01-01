---
scope: "app/gpui/src/views/**/*.rs,app/gpui/src/ui/**/*.rs,app/gpui/lang/**/*.json"
---

# Interface Instructions

These rules add to [`rust.md`](rust.md) for the screens of the app. Read
[`app/gpui/README.md`](../../app/gpui/README.md),
[`docs/design-principles.md`](../../docs/design-principles.md), and `CONTEXT.md`
before introducing a product term, a persisted setting, or a monitoring view.
For persisted values, also follow [`settings.md`](settings.md).

- Preserve partial availability. Do not label missing data as zero, healthy,
  disconnected, or failed without evidence.
- Report a failed read where its data would appear, with a way to try again. An
  empty result is never shown as a failure, or the reverse. Report a failed
  user action in one line under its control.
- Keep live, archived, daily-record, selected, and focus concepts distinct.
- Do not let a new sample redraw what it does not change.
- Add user-visible strings to every language folder under `app/gpui/lang/`.
- For visual or interaction changes, inspect the rendered result with `--demo`
  at a usual and a small window size. A passing test alone is not visual
  approval.
