# Retire Classic Navigation in v2.0.0

Status: accepted

The maintainer decided on 2026-12-30 that v2.0.0 has no Classic Navigation. This is
the separate record that
[ADR 0010](0010-grouped-navigation-with-classic-fallback.md) and
[ADR 0015](0015-performance-and-system-specifications-destinations.md) ask for.
1.x keeps Classic Navigation as those records describe it.

Tracking issue: [#3303](https://github.com/shm11C3/HardwareVisualizer/issues/3303),
decision D1.

## Context

Classic Navigation is the opt-out layout with five flat entries. Three of them,
Hardware Dashboard, Usage and CPU, show almost the same readings as Performance and
System Specifications.

v2.0.0 replaces the whole interface
([ADR 0038](0038-replace-tauri-and-react-with-gpui.md)). Keeping the layout would mean
writing three more screens in GPUI, and changing them with every new reading after
that.

## Decision

1. **v2.0.0 ships grouped navigation only.** There is no setting for the layout, and
   Hardware Dashboard, Usage and CPU are not rebuilt.
2. **What only the Classic screens show moves first.** v2.0.0 does not ship before
   Performance and System Specifications have:
   - the list of every named temperature sensor,
   - the graph for each logical processor,
   - the number of processes,
   - where the GPU usage comes from,
   - why drive health readings are missing,
   - the switch that hides screen titles.
3. **The Monitor view replaces the Usage screen**, so it has to be in v2.0.0
   ([ADR 0014](0014-performance-views-and-specification-sheet.md)).

## Consequences

- Users of Classic Navigation lose the one page with everything on it, the order of
  its cards and the choice of which cards it shows. The panels of Performance can
  still be ordered and hidden.
- A user whose last screen was a Classic one starts on Performance after the update.
  The stored layout and screen of 1.x are not migrated.
- [ADR 0035](0035-performance-analysis-destination.md) places Performance Analysis in
  both layouts. In v2.0.0 only its grouped structure applies.
- Hardware Dashboard, Dashboard Item and Classic Navigation in `CONTEXT.md` are terms
  of 1.x.

## Alternatives

| Alternative                              | Why not selected                                                                               |
| ---------------------------------------- | ---------------------------------------------------------------------------------------------- |
| Rebuild the three screens in GPUI        | Three more screens to write and maintain for readings that two other screens already show.     |
| Retire them without moving what they add | Readings and settings that exist only there would disappear for everyone, not just the layout. |
| Add them in a later 2.x release          | The updater offers v2.0.0 from its release, so the screens would disappear and then come back. |
