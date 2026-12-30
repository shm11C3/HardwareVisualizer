# Baseline Periods After Hardware Changes

Status: accepted

Decided on 2026-11-08 in
[#2544](https://github.com/shm11C3/HardwareVisualizer/issues/2544#issuecomment-6724489747).
This changes one invariant of the cooling baseline (#2016) and the Thermal
Delta Baseline (#2045, #2062): that each is established once and pinned for
good. The establishment rule, the qualifying bars, the comparison thresholds
and the one-source rule are unchanged.

## Context

Both baselines are derived from a machine's first qualifying days and then
pinned, so they do not drift as old rollup rows age out of their Retention
Period. After a Hardware Change (#2543), such as a new CPU cooler or fresh
thermal paste, that pinned reference still describes the hardware that was
removed. Every consumer keeps comparing today against it: the observation
strip reports a sustained rise or drop, and the load-band comparison, the
load-temperature Explorer and the co-variate comparison anchor their baseline
side to it. The only way out was to delete the history.

## Decision

1. **A Hardware Change starts a new Baseline Period.** Every recorded change
   does, with no per-record choice: recording the change is the user's
   explicit statement that the configuration changed (DP-06), and a choice
   per record would add a state to every record (DP-12). The change day itself
   mixes both configurations, so it belongs to the period before.
2. **Each period establishes its own baselines** from its own days, by the
   existing rule. Until they establish, every consumer reports the existing
   `Establishing` state instead of comparing against the previous
   configuration (DP-02), and no recent window reaches back across the change.
3. **A pinned baseline is never recomputed in place.** Each period pins its
   own baselines once. Earlier periods keep theirs:
   - Adding parts to a change, or editing its note, keeps its period.
   - Moving a change to another date re-derives the period it starts, from the
     new date.
   - Deleting a change merges its period into the one before, which takes over
     the present with the baselines it already pinned. They need not be derived
     again, which matters because their days may have aged out.
4. **Storage follows ADR 0030.** The single-row `cooling_baseline` and
   `cooling_delta_baseline` stay the baselines of the period before the first
   change. The periods after changes pin into the native-only
   `cooling_period_baseline` and `cooling_period_delta_baseline` tables
   (native schema version 7), keyed by the change's date. The Hardware Change
   writes remove a change's rows in the same transaction that moves or
   deletes it. While SQLite is authoritative there are no Hardware Changes, so
   every day belongs to the first period and nothing changes there.
5. **Retention keeps every period's evidence.** The cleanup exempts each
   period's pinned windows and each period's per-source first qualifying days,
   as it already did for the first period, because any period can become
   current again.

## Revision: one verdict judges the cooling in v2.0.0

Reason: the observation strip of 1.x compares idle temperatures only. A warmer room
then looks the same as dust or old thermal paste, and a day on which the PC was off
ends a rise that is still there.

The maintainer decided on 2026-12-29
([#3303](https://github.com/shm11C3/HardwareVisualizer/issues/3303)):

- The Cooling tab answers one question: has the cooling become worse?
- With a room temperature sensor, the difference to the room is judged, once it has a
  baseline and enough recent readings of its own.
- Otherwise the idle temperature is judged. The verdict is then never the most serious
  one, and it says that a warmer room can be the reason. With a year of history, the
  same weeks a year ago are compared too, within one Baseline Period.
- Idle temperature is compared with the idle baseline only.
- A day without a recording does not end a rise.

The Baseline Periods and the rules by which a baseline is established stay as decided
above. The numbers are choices of the implementation: the thresholds of 5 °C, 10 °C and
three days are those of 1.x, and "the same weeks" means 364 days back with 7 days to
each side. A break in the recordings of 30 days or more does end a rise, because what
was recorded before it is not recent. [Backend Architecture](../architecture/backend.md) describes them.

## Revision: the time of a change divides its day

Reason: a change day that belongs to no configuration costs one recorded day on each
side, and on the day of a CPU cooler swap the user sees no effect of it at all.

The maintainer asked on 2026-12-31 for a time on the record, so that the change day is
no longer left out:

- A Hardware Change has an optional local time, to the minute (native schema version
  11). Existing records have none.
- With a time, the change day is divided at it. The minutes before it count for the
  period before the change, and those after it start the new Baseline Period. Both parts
  follow the rules for any other day, so a part with too few idle minutes does not
  qualify.
- Without a time, nobody knows which minutes belong to which configuration, so the change
  day stays out of both, as decided above.
- The two parts are folded from the one-minute archive when they are read. No rollup
  table gains a second row for a day, and correcting the time needs no repair. For that,
  the retention cleanup keeps the archived minutes of every change day. The rollup does not
  read them again once the daily rows of that day have expired.
- The application may suggest a change it can detect itself, such as another CPU. The
  suggestion starts no period and is never recorded without the user, because a record is
  the user's statement that the configuration changed.
- Editing the time of the latest change re-derives the baselines of the period it starts,
  like moving the change to another date does. An earlier period keeps the baselines it
  pinned: only the current period derives any, and a part of one day moves them little.

## Consequences

- A user who records a cooler swap sees the observation strip and the
  comparisons establish again from the days after it, instead of reporting the
  swap as a sustained drop. The before/after comparison (#2543) is the
  comparison for the change itself.
- History is not deleted. The previous configuration's days stay in the
  timeline lanes and in the before/after comparison.
- Every consumer that reads a baseline reads the current period's days only, so
  each loader filters its rows by the current period before deriving.
- A change recorded by mistake costs nothing lasting: deleting it restores the
  previous period's pinned baselines exactly.

## Alternatives Considered

| Alternative                                          | Why not selected                                                                                                                                                      |
| ---------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Let the user choose per record whether to start over | Adds a state to every record, and allows a strip that compares today against a configuration the user said is gone.                                                   |
| Overwrite the one pinned row at each change          | Deleting a change could then only re-derive the previous baseline from rows that may have aged out, so the restored reference could differ from the one the user had. |
| Add a period key column to `cooling_baseline`        | ADR 0030 decision 3: an existing SQLite-sourced table gains no native-only column before v2.0.0.                                                                      |
| Keep using the Insights data reset                   | Deletes the history the user may still want.                                                                                                                          |
