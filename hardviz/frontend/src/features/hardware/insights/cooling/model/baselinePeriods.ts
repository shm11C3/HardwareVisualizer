import type {
  CoolingBaselinePeriod,
  CoolingBaselineState,
  CoolingPinnedBaseline,
  HardwareChange,
  TemperatureUnit,
} from "@/rspc/bindings";
import { type BaselineBand, resolveBaselineBand } from "./thermalTimeline";

/**
 * The Hardware Change the current Baseline Period follows (#2544): the record
 * on the last period's change date. `null` for the period before the first
 * change, and while either read is not there yet.
 */
export const currentPeriodChange = (
  periods: readonly CoolingBaselinePeriod[] | null,
  changes: readonly HardwareChange[],
): HardwareChange | null => {
  const date = periods?.at(-1)?.changeDate;
  return date == null
    ? null
    : (changes.find((change) => change.date === date) ?? null);
};

/**
 * What deleting the change on `date` hands the present back to: the period
 * before it, with the baseline it pinned, or `null` when that period never
 * established one. `undefined` when the periods are not known.
 */
export const baselineBeforeChange = (
  periods: readonly CoolingBaselinePeriod[] | null,
  date: string,
): CoolingPinnedBaseline | null | undefined => {
  if (periods == null) {
    return undefined;
  }
  const index = periods.findIndex((period) => period.changeDate === date);
  // A change after today has no period yet: deleting it leaves the current
  // period, the last one, as it is.
  const before = index < 0 ? periods.at(-1) : periods[index - 1];
  return before?.baseline ?? null;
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
 * earlier periods' bands are what they pinned. Without `periods` the whole
 * timeline belongs to the current period, as it did before periods existed.
 */
export const placeTimelineBaselines = (
  rows: readonly { key: string }[],
  rowDate: (key: string) => string,
  periods: readonly CoolingBaselinePeriod[] | null,
  current: CoolingBaselineState | null,
  unit: TemperatureUnit,
): TimelineBaselines => {
  const known = periods != null && periods.length > 0 ? periods : null;
  const lastIndex = known == null ? 0 : known.length - 1;
  const bands = Array.from({ length: lastIndex + 1 }, (_, index) =>
    index === lastIndex
      ? resolveBaselineBand(current, unit)
      : pinnedBand(known?.[index].baseline ?? null, unit),
  );
  const periodOf = (date: string): number => {
    if (known == null) {
      return 0;
    }
    // "YYYY-MM-DD" sorts lexicographically as chronologically.
    let index = 0;
    for (const [candidate, period] of known.entries()) {
      if (period.changeDate == null || period.changeDate < date) {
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
    const band = bands[group.period];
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

/** The local `YYYY-MM-DD` date of an instant in epoch milliseconds. */
export const localDateOf = (epochMs: number): string => {
  const day = new Date(epochMs);
  const month = String(day.getMonth() + 1).padStart(2, "0");
  const date = String(day.getDate()).padStart(2, "0");
  return `${day.getFullYear()}-${month}-${date}`;
};
