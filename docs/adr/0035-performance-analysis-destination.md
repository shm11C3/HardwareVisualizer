# Performance Analysis as a Sidebar Destination

Status: accepted

In v2.0.0 only the grouped structure below applies, because
[ADR 0040](0040-retire-classic-navigation-in-v2.md) retires Classic Navigation.

The product direction is agreed; the destination and analysis functionality
are not implemented by this record. This extends
[ADR 0015](0015-performance-and-system-specifications-destinations.md) and
the Classic Navigation structure in
[ADR 0010](0010-grouped-navigation-with-classic-fallback.md).
It addresses [#3214](https://github.com/shm11C3/HardwareVisualizer/issues/3214)
and [#3222](https://github.com/shm11C3/HardwareVisualizer/issues/3222).

## Context

Performance shows current hardware activity. Insights shows historical
observations organized by hardware subject or analytical view. Performance
Analysis serves a different job: choose an application and outcome, explicitly
record a run, use evidence to explain a possible limit, and evaluate a change
against the outcome.

In the current Insights Screen, Hardware, Cooling, Storage, GPU (one per
detected name), Process, Workload and Snapshot are peer tabs. The tab list
already scrolls in narrow windows. Making this new core workflow its last
tab would place a primary user goal behind a historical destination and
potentially off screen. It would also imply a historical observation
lifecycle for a user-controlled recording.

## Decision

Name the feature **Performance Analysis**, formerly Performance Insight; the
Japanese product label is パフォーマンス分析. Add a peer sidebar destination
called Performance Analysis to the application when the feature is delivered.

The intended navigation hierarchy is:

```text
Grouped navigation
  Performance                         [sidebar destination, live monitoring]
  System Specifications               [sidebar destination, hardware facts]
  Insights                            [sidebar destination, historical views]
    Existing Insight views            [in-screen tabs, unchanged]
  Performance Analysis                [sidebar destination, planned]
    Goal and recording                 [workspace content]
    Evidence and hypotheses            [workspace content]
    Comparison and run history         [workspace content]
  Settings                            [sidebar destination, bottom]

Classic Navigation
  Hardware Dashboard                  [sidebar destination, unchanged]
  Usage                               [sidebar destination, unchanged]
  CPU                                 [sidebar destination, unchanged]
  Insights                            [sidebar destination, unchanged]
  Performance Analysis                [sidebar destination, planned]
  Settings                            [sidebar destination, unchanged]
```

Classic users should have the same direct access to the new core feature:
add just this shared destination while preserving all five existing entries,
their behavior, the opt-out and selection normalization. The live Performance
destination remains the grouped default. Do not implement a second analysis
workspace, nested Insight tab, or new navigation-layout preference. Other
screens can provide context-preserving shortcuts into the same destination.
The workspace's internal arrangements remain a UI design decision, not
separate destinations.

A selected screen is UI-local state under ADR 0010 and ADR 0015. It must not
act as the persisted Analysis Run or start/stop trigger. Explicit recording
demand can legitimately continue while another screen is selected (DP-04 and
DP-06), with a visible status and a way to regain control. The implementation
must honor the existing hidden-window and application-lifecycle boundaries.

Before release, verify the destination in expanded and collapsed sidebar
states, both navigation layouts, restoration of a valid selection, and
explicit recording control across navigation. Show unsupported capabilities
honestly rather than quietly hiding away the core feature on supported
navigation layouts. The exact supported OS/device combinations and capture
architecture remain under investigation in
[#3215](https://github.com/shm11C3/HardwareVisualizer/issues/3215).

## Alternatives and consequences

- **Rightmost Insights tab:** rejected because it makes a goal-driven,
  explicitly recorded workflow subordinate to archived analysis and makes the
  core feature harder to discover as the tab list grows.
- **A separate destination for each goal:** rejected because it duplicates the
  recording, evidence and comparison workflow and increases navigation depth.
- **Performance Analysis as a peer destination:** one extra sidebar entry and
  a distinct icon and localized label are required, but it provides direct
  access, a coherent workspace and a clear separation from live monitoring.
  Classic Navigation gains one entry rather than losing functionality.

This decision does not specify a capture provider, classifier, storage schema,
or route identifier. Those decisions need evidence and must not become
implementation assumptions simply because the navigation is agreed. See the
[Performance Analysis Design Doc](../design/performance-analysis.md) for scope
and product semantics.
