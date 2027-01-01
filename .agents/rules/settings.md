---
scope: "hardviz/gpui/src/saved/**,hardviz/gpui/src/views/settings/**,hardviz/core/src/settings/**"
---

# Settings Instructions

Classify every persisted value before choosing where it is saved:

- Application Preference: a user-facing choice expected to survive restart as
  app configuration. Persist it in `settings.json`
  (`hardviz/gpui/src/saved/settings.rs`).
- UI-local State: a resettable selection or view state that is not an explicit
  configuration. It may go to `store.json`
  (`hardviz/gpui/src/saved/view_state.rs`).

Core and App share one top-level settings object, and 1.x wrote the same files.
Each writer must merge and preserve keys it does not own. Apply
validation/normalization on every supported read path, including recovery
parsing, and add tests for invalid persisted values and unknown-key
preservation.
