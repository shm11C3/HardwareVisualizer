# One Period for the Whole Insights History

Status: accepted

The maintainer decided on 2026-12-29 to merge the tabs and to use one period. It
applies to v2.0.0 only
([ADR 0038](0038-replace-tauri-and-react-with-gpui.md)).

Tracking issues: [#3303](https://github.com/shm11C3/HardwareVisualizer/issues/3303),
decision D2, and [#3302](https://github.com/shm11C3/HardwareVisualizer/issues/3302).

## Context

In 1.x the Insights Screen has a tab for CPU and memory, one for each recorded GPU,
one for processes and one for a snapshot of a time range. Each chart has a period of
its own. To find out what happened at one moment, a user sets the same time several
times on several tabs.

## Decision

1. **CPU and memory, GPU, Process and Snapshot become one History tab.** Cooling,
   Storage and Activity stay tabs of their own.
2. **One period drives every chart and the list of apps.** It is a preset up to now,
   or an exact start and end. It stays when the user changes to another tab and back.
3. **A way back returns to the period before**, so that zooming in too far does not
   lose the place.
4. **One chart for each reading** shows the average with the minimum and the maximum,
   and says how much of the period was recorded. In 1.x these are separate choices.
5. **A list of apps with bars is all there is for processes; the bubble chart is not
   ported** (decided by the maintainer on 2026-12-30). The Activity tab serves a
   similar need and is in effect the successor of the bubble chart. The list has one
   row for each app, sorted by its use added up over the period, with bars for CPU and
   GPU use.
6. **One chart can be shown large** (decided by the maintainer on 2026-12-30 in
   [#3302](https://github.com/shm11C3/HardwareVisualizer/issues/3302)). There the plain
   wheel zooms and moves in time, and holding a button keeps moving, as in 1.x. The
   chart uses the same period, so closing it keeps the place. This was not implemented
   when it was recorded; the issue tracks the work.

These parts are choices of the implementation and can change without a new record:
the list of presets, the shortest period of ten minutes, and that the plain wheel
scrolls the page of charts, where it zooms or moves only with a key held.

## Consequences

- Two charts can no longer show different periods side by side. This is what the merge
  itself gives up.
- 1.x remembers a period for each chart. None of them is taken over, because History
  has only one.
- A short heavy load and a long light one can no longer be told apart by their place in
  a chart. The average and the recorded time in the list show the difference as numbers.
- A saved tab of 1.x that is now part of History opens History.
- Hardware Insight, Process Insight and Insight Snapshot stay names for kinds of data.
  In v2.0.0 they are not tabs.
