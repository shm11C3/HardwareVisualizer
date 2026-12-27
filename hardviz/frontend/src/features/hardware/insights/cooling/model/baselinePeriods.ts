import type {
  CoolingBaselinePeriod_Serialize as CoolingBaselinePeriod,
  CoolingBaselineState,
  CoolingPinnedBaseline,
  HardwareChange_Serialize as HardwareChange,
  TemperatureUnit,
} from "@/rspc/bindings";
import { type BaselineBand, resolveBaselineBand } from "./thermalTimeline";

/**
 * The date of the Hardware Change the current Baseline Period follows
 * (#2544): the latest record on or before `today`, as Core's
 * `BaselinePeriod::current` picks it. `null` before the first change.
 */
export const currentChangeDate = (
  changes: readonly HardwareChange[],
  today: string,
): string | null => {
  let latest: string | null = null;
  for (const change of changes) {
    // "YYYY-MM-DD" sorts lexicographically as chronologically.
    if (change.date <= today && (latest == null || change.date > latest)) {
      latest = change.date;
    }
  }
  return latest;
};

/**
 * The Hardware Change the current Baseline Period follows, or `null` before
 * the first change.
 */
export const currentPeriodChange = (
  changes: readonly HardwareChange[],
  today: string,
): HardwareChange | null => {
  const date = currentChangeDate(changes, today);
  return date == null
    ? null
    : (changes.find((change) => change.date === date) ?? null);
};

/**
 * What deleting the change on `date` does to the baselines.
 *
 * - `current`: the change starts the current period, so the present goes
 *   back to the period before it, with the baseline that period pinned
 *   (`null` when it never established one, `undefined` while the periods
 *   are not known).
 * - `earlier`: a later change starts the current period, so the current
 *   baseline stays; only the days after this change join the period before.
 */
export type DeleteConsequence =
  | { kind: "current"; before: CoolingPinnedBaseline | null | undefined }
  | { kind: "earlier" };

export const deleteConsequence = (
  periods: readonly CoolingBaselinePeriod[] | null,
  changes: readonly HardwareChange[],
  date: string,
  today: string,
): DeleteConsequence => {
  if (currentChangeDate(changes, today) !== date) {
    return { kind: "earlier" };
  }
  if (periods == null) {
    return { kind: "current", before: undefined };
  }
  const index = periods.findIndex((period) => period.changeDate === date);
  return {
    kind: "current",
    before: index > 0 ? (periods[index - 1].baseline ?? null) : null,
  };
};

/** One period's baseline band, drawn from row `x1` to row `x2`. */
export type BaselineSegment = { x1: string; x2: string; band: BaselineBand };

/**
 * The timeline's baselines: one band per Baseline Period it shows, and the
 * band of the row each row's tooltip compares against.
 */
export type TimelineBaselines = {
  segments: BaselineSegment[];
  byRowKey: ReadonlyMap<string, BaselineBand>;
};

const pinnedBand = (
  baseline: CoolingPinnedBaseline | null,
  unit: TemperatureUnit,
): BaselineBand | null =>
  baseline == null
    ? null
    : resolveBaselineBand(
        {
          status: "established",
          idleTemperatureAvg: baseline.idleTemperatureAvg,
          windowStartDate: baseline.windowStartDate,
          windowEndDate: baseline.windowEndDate,
          sampleMinutes: 0,
        },
        unit,
      );

/**
 * Place each Baseline Period's baseline over its own rows (#2544), so the
 * timeline never draws today's baseline across the days of a configuration
 * that a Hardware Change replaced.
 *
 * A row belongs to the period of its local date: the last period whose
 * change is before that date, so the change day stays with the period
 * before, as in Core. Each period's band reaches to the first row of the
 * next one, so the bands meet without a gap.
 *
 * The current period's band is `current`, the baseline the comparisons read,
 * because it can establish before the periods read sees it pinned. The
 * earlier periods' bands are what they pinned. While the periods are not
 * known (still read, or the read failed), only the current period's rows,
 * the days after `currentChange`, get a band: an earlier row's baseline is
 * unknown, and today's must not stand in for it. While the changes are not
 * known either (`currentChange` is `undefined`), no row gets one.
 */
export const placeTimelineBaselines = (
  rows: readonly { key: string }[],
  rowDate: (key: string) => string,
  periods: readonly CoolingBaselinePeriod[] | null,
  currentChange: string | null | undefined,
  current: CoolingBaselineState | null,
  unit: TemperatureUnit,
): TimelineBaselines => {
  const starts = periodStarts(periods, currentChange, current, unit);
  const periodOf = (date: string): number => {
    let index = -1;
    for (const [candidate, start] of starts.entries()) {
      if (start.after == null || start.after < date) {
        index = candidate;
      }
    }
    return index;
  };

  const groups: { period: number; keys: string[] }[] = [];
  for (const row of rows) {
    const period = periodOf(rowDate(row.key));
    const last = groups.at(-1);
    if (last != null && last.period === period) {
      last.keys.push(row.key);
    } else {
      groups.push({ period, keys: [row.key] });
    }
  }

  const segments: BaselineSegment[] = [];
  const byRowKey = new Map<string, BaselineBand>();
  for (const [index, group] of groups.entries()) {
    const band = starts[group.period]?.band ?? null;
    if (band == null) {
      continue;
    }
    segments.push({
      x1: group.keys[0],
      x2: groups[index + 1]?.keys[0] ?? group.keys[group.keys.length - 1],
      band,
    });
    for (const key of group.keys) {
      byRowKey.set(key, band);
    }
  }
  return { segments, byRowKey };
};

/** Where each period starts (after which change date) and the band it draws. */
const periodStarts = (
  periods: readonly CoolingBaselinePeriod[] | null,
  currentChange: string | null | undefined,
  current: CoolingBaselineState | null,
  unit: TemperatureUnit,
): { after: string | null; band: BaselineBand | null }[] => {
  const currentBand = resolveBaselineBand(current, unit);
  if (periods != null && periods.length > 0) {
    const lastIndex = periods.length - 1;
    return periods.map((period, index) => ({
      after: period.changeDate,
      band:
        index === lastIndex ? currentBand : pinnedBand(period.baseline, unit),
    }));
  }
  if (currentChange === undefined) {
    return [];
  }
  return currentChange == null
    ? [{ after: null, band: currentBand }]
    : [
        { after: null, band: null },
        { after: currentChange, band: currentBand },
      ];
};

/** The local `YYYY-MM-DD` date of an instant in epoch milliseconds. */
export const localDateOf = (epochMs: number): string => {
  const day = new Date(epochMs);
  const month = String(day.getMonth() + 1).padStart(2, "0");
  const date = String(day.getDate()).padStart(2, "0");
  return `${day.getFullYear()}-${month}-${date}`;
};
