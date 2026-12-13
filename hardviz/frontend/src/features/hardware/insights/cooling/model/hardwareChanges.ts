import type {
  CoolingLoadBand,
  HardwareChange,
  HardwareChangeBandComparison,
  HardwareChangeBandDeltaComparison,
  HardwareChangeComparison,
  HardwareChangePart,
  TemperatureUnit,
} from "@/rspc/bindings";
import {
  convertTemperatureDelta,
  formatSignedTemperatureDelta,
} from "./temperatureUnit";
import { toDisplayTemperature } from "./thermalTimeline";

/** Every part a Hardware Change can name, in display order (Core's order). */
export const HARDWARE_CHANGE_PARTS = [
  "cpu",
  "motherboard",
  "cooler",
  "thermalPaste",
  "fan",
  "case",
  "other",
] as const satisfies readonly HardwareChangePart[];

/** One Hardware Change placed on a timeline row. */
export type HardwareChangeMarker = {
  change: HardwareChange;
  /** The `key` of the row the marker is drawn at. */
  rowKey: string;
};

/**
 * The marker's short label: the part names when there are one or two
 * ("Cooler + Fan"), a count otherwise. The full list is in the marker's
 * tooltip.
 */
export const hardwareChangeMarkerLabel = (
  parts: readonly HardwareChangePart[],
  partName: (part: HardwareChangePart) => string,
  partCount: (count: number) => string,
): string =>
  parts.length <= 2 ? parts.map(partName).join(" + ") : partCount(parts.length);

/** Local midnight of a `YYYY-MM-DD` date, in epoch milliseconds. */
const localDayStart = (date: string): number => {
  const [year, month, day] = date.split("-").map(Number);
  return new Date(year, month - 1, day).getTime();
};

/**
 * Place each change on the row that holds its local date. Daily rows are
 * keyed by the date itself. Archive rows are keyed by their bucket's end in
 * epoch milliseconds (`stepMs` wide), so a change lands on the first bucket
 * that overlaps its local day. A change outside the rows' window has no
 * marker.
 */
export const placeHardwareChangeMarkers = (
  changes: readonly HardwareChange[],
  rows: readonly { key: string }[],
  grid: { kind: "daily" } | { kind: "archive"; stepMs: number },
): HardwareChangeMarker[] => {
  if (grid.kind === "daily") {
    const keys = new Set(rows.map((row) => row.key));
    return changes
      .filter((change) => keys.has(change.date))
      .map((change) => ({ change, rowKey: change.date }));
  }

  const markers: HardwareChangeMarker[] = [];
  for (const change of changes) {
    const dayStart = localDayStart(change.date);
    // The next local midnight, through the calendar rather than + 24h, so a
    // daylight-saving day keeps its real length.
    const start = new Date(dayStart);
    const dayEnd = new Date(
      start.getFullYear(),
      start.getMonth(),
      start.getDate() + 1,
    ).getTime();
    const row = rows.find((row) => {
      const bucketEnd = Number(row.key);
      return bucketEnd > dayStart && bucketEnd - grid.stepMs < dayEnd;
    });
    if (row != null) {
      markers.push({ change, rowKey: row.key });
    }
  }
  return markers;
};

/**
 * What the dialog's date field says about `date`, before anything is saved:
 *
 * - `outOfRange`: outside the dates Core accepts. `existing` is another
 *   record already on that date: one that aged out of the range can still
 *   be opened, to correct or delete it.
 * - `taken`: an edit would move the record onto another record's date.
 *   Core rejects that rather than merging, so Save stays disabled.
 * - `adds`: a new record on a date that already has one. Saving adds the
 *   parts to that record, so the dialog shows it.
 * - `free`: nothing to say.
 */
export type HardwareChangeDateState =
  | { kind: "outOfRange"; existing: HardwareChange | null }
  | { kind: "taken"; existing: HardwareChange }
  | { kind: "adds"; existing: HardwareChange }
  | { kind: "free" };

export const hardwareChangeDateState = (
  date: string,
  range: { earliestDate: string; latestDate: string },
  changes: readonly HardwareChange[],
  /** The date of the record being edited, or `null` for a new record. */
  originalDate: string | null,
): HardwareChangeDateState => {
  const existing = changes.find((change) => change.date === date);
  // "YYYY-MM-DD" sorts lexicographically as chronologically.
  if (date === "" || date < range.earliestDate || date > range.latestDate) {
    return {
      kind: "outOfRange",
      existing: existing == null || date === originalDate ? null : existing,
    };
  }
  if (existing == null || date === originalDate) {
    return { kind: "free" };
  }
  return originalDate == null
    ? { kind: "adds", existing }
    : { kind: "taken", existing };
};

/**
 * A `YYYY-MM-DD` date in the reader's locale. Formatted at UTC midnight in
 * UTC, so no time zone can move it to a neighbouring day.
 */
export const formatHardwareChangeDate = (date: string): string =>
  new Intl.DateTimeFormat(undefined, {
    year: "numeric",
    month: "numeric",
    day: "numeric",
    timeZone: "UTC",
  }).format(new Date(`${date}T00:00:00Z`));

/**
 * The comparison the before/after panel shows: the selected change's, or
 * the latest change's while none is selected or the selected one is gone.
 * `comparisons` is oldest first, as Core returns them.
 */
export const selectHardwareChangeComparison = (
  comparisons: readonly HardwareChangeComparison[],
  selectedDate: string | null,
): HardwareChangeComparison | null =>
  comparisons.find((comparison) => comparison.changeDate === selectedDate) ??
  comparisons.at(-1) ??
  null;

/**
 * One band's cell in the before/after table: the two readings and their
 * difference, already formatted, or why the band is withheld. The delta is
 * neutral: it says by how much, never whether that is better (DP-02).
 */
export type HardwareChangeComparisonCell =
  | { kind: "compared"; before: string; after: string; delta: string }
  | {
      kind: "withheld";
      beforeMinutes: number;
      afterMinutes: number;
      requiredMinutes: number;
    };

export type HardwareChangeComparisonRow = {
  band: CoolingLoadBand;
  cell: HardwareChangeComparisonCell;
};

const temperatureSuffix = (unit: TemperatureUnit) =>
  unit === "C" ? "°C" : "°F";

/**
 * A band's row from its two readings in °C, `toDisplay` converting one
 * reading into the display unit. Withheld unless Core found the band
 * comparable and both readings exist.
 */
const comparisonRow = (
  band: CoolingLoadBand,
  before: { value: number | null; sampleMinutes: number },
  after: { value: number | null; sampleMinutes: number },
  comparable: boolean,
  requiredMinutes: number,
  unit: TemperatureUnit,
  toDisplay: (celsius: number) => number,
): HardwareChangeComparisonRow => {
  if (!comparable || before.value == null || after.value == null) {
    return {
      band,
      cell: {
        kind: "withheld",
        beforeMinutes: before.sampleMinutes,
        afterMinutes: after.sampleMinutes,
        requiredMinutes,
      },
    };
  }
  const suffix = temperatureSuffix(unit);
  return {
    band,
    cell: {
      kind: "compared",
      before: `${toDisplay(before.value).toFixed(1)}${suffix}`,
      after: `${toDisplay(after.value).toFixed(1)}${suffix}`,
      delta: formatSignedTemperatureDelta(
        convertTemperatureDelta(after.value - before.value, unit),
        suffix,
      ),
    },
  };
};

/** The absolute CPU temperature rows of a compared change. */
export const hardwareChangeTemperatureRows = (
  bands: readonly HardwareChangeBandComparison[],
  unit: TemperatureUnit,
  requiredMinutes: number,
): HardwareChangeComparisonRow[] =>
  bands.map((entry) =>
    comparisonRow(
      entry.band,
      {
        value: entry.before.temperatureAvg,
        sampleMinutes: entry.before.sampleMinutes,
      },
      {
        value: entry.after.temperatureAvg,
        sampleMinutes: entry.after.sampleMinutes,
      },
      entry.comparability === "comparable",
      requiredMinutes,
      unit,
      (celsius) => toDisplayTemperature(celsius, unit) ?? celsius,
    ),
  );

/**
 * The Thermal Delta rows of a compared change whose windows share one
 * ambient source. A Thermal Delta is itself a difference, so it converts by
 * scale only.
 */
export const hardwareChangeThermalDeltaRows = (
  bands: readonly HardwareChangeBandDeltaComparison[],
  unit: TemperatureUnit,
  requiredMinutes: number,
): HardwareChangeComparisonRow[] =>
  bands.map((entry) =>
    comparisonRow(
      entry.band,
      {
        value: entry.before.deltaAvg,
        sampleMinutes: entry.before.sampleMinutes,
      },
      {
        value: entry.after.deltaAvg,
        sampleMinutes: entry.after.sampleMinutes,
      },
      entry.comparability === "comparable",
      requiredMinutes,
      unit,
      (celsius) => convertTemperatureDelta(celsius, unit),
    ),
  );
