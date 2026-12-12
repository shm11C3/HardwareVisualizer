---
scope: "**"
---

# Design And Evidence Instructions

For product, architecture, persistence, monitoring, or UX decisions, read
`docs/design-principles.md`, `CONTEXT.md`, the relevant accepted ADR, and the
nearest scoped `AGENTS.md`, and answer the
[Decision Checklist](../../docs/design-principles.md#decision-checklist).
In addition:

- In multi-slice performance or architecture work, when a slice's measurement
  changes what the remaining slices are for, re-measure their claim before
  building them; a plan's original premise is not evidence.
- For navigation changes, identify each level explicitly as a sidebar
  destination, in-screen tab, or content section before implementing routes.
- If a specific exception is needed, add or update an ADR rather than silently
  crossing a documented boundary.
