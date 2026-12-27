import type {
  CoolingLoadBand,
  HardwareChange_Serialize as HardwareChange,
  HardwareChangeBandComparison_Serialize as HardwareChangeBandComparison,
  HardwareChangeBandDeltaComparison_Serialize as HardwareChangeBandDeltaComparison,
  HardwareChangeBandMetricComparison_Serialize as HardwareChangeBandMetricComparison,
  HardwareChangeComparison_Serialize as HardwareChangeComparison,
  HardwareChangePart,
  TemperatureUnit,
} from "@/rspc/bindings";
import {
  convertTemperatureDelta,
  formatSignedTemperatureDelta,
  MINUS_SIGN,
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
    }
  /** No ΔT-per-watt line could be fitted on at least one side. */
  | { kind: "noFit" };

export type HardwareChangeComparisonRow = {
  band: CoolingLoadBand;
  cell: HardwareChangeComparisonCell;
};

const temperatureSuffix = (unit: TemperatureUnit) =>
  unit === "C" ? "°C" : "°F";

/** How one metric's readings and their difference are written. */
type RowFormat = {
  value: (raw: number) => string;
  delta: (raw: number) => string;
};

/** Temperature readings in the display unit; `toDisplay` converts one. */
const temperatureFormat = (
  unit: TemperatureUnit,
  toDisplay: (celsius: number) => number,
): RowFormat => {
  const suffix = temperatureSuffix(unit);
  return {
    value: (celsius) => `${toDisplay(celsius).toFixed(1)}${suffix}`,
    delta: (celsius) =>
      formatSignedTemperatureDelta(
        convertTemperatureDelta(celsius, unit),
        suffix,
      ),
  };
};

/**
 * A band's row from its two readings, written by `format`. Withheld unless
 * Core found the band comparable and both readings exist.
 */
const comparisonRow = (
  band: CoolingLoadBand,
  before: { value: number | null; sampleMinutes: number },
  after: { value: number | null; sampleMinutes: number },
  comparable: boolean,
  requiredMinutes: number,
  format: RowFormat,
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
  return {
    band,
    cell: {
      kind: "compared",
      before: format.value(before.value),
      after: format.value(after.value),
      delta: format.delta(after.value - before.value),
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
      temperatureFormat(
        unit,
        (celsius) => toDisplayTemperature(celsius, unit) ?? celsius,
      ),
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
      temperatureFormat(unit, (celsius) =>
        convertTemperatureDelta(celsius, unit),
      ),
    ),
  );

/** Watts, rpm or K/W with a typographic minus on a signed difference. */
const quantityFormat = (fractionDigits: number, suffix: string): RowFormat => ({
  value: (raw) => `${raw.toFixed(fractionDigits)}${suffix}`,
  delta: (raw) => {
    const rounded = Number(raw.toFixed(fractionDigits));
    const sign = rounded < 0 ? MINUS_SIGN : "+";
    return `${sign}${Math.abs(rounded).toFixed(fractionDigits)}${suffix}`;
  },
});

const metricRows = (
  bands: readonly HardwareChangeBandMetricComparison[],
  requiredMinutes: number,
  format: RowFormat,
): HardwareChangeComparisonRow[] =>
  bands.map((entry) =>
    comparisonRow(
      entry.band,
      { value: entry.before.avg, sampleMinutes: entry.before.sampleMinutes },
      { value: entry.after.avg, sampleMinutes: entry.after.sampleMinutes },
      entry.comparability === "comparable",
      requiredMinutes,
      format,
    ),
  );

/** The package power rows of a compared change, in watts. */
export const hardwareChangePowerRows = (
  bands: readonly HardwareChangeBandMetricComparison[],
  requiredMinutes: number,
): HardwareChangeComparisonRow[] =>
  metricRows(bands, requiredMinutes, quantityFormat(1, " W"));

/** One fan's speed rows of a compared change, in whole rpm. */
export const hardwareChangeFanRows = (
  bands: readonly HardwareChangeBandMetricComparison[],
  requiredMinutes: number,
): HardwareChangeComparisonRow[] =>
  metricRows(bands, requiredMinutes, quantityFormat(0, " rpm"));

/**
 * The ΔT-per-watt rows of a compared change whose windows share one ambient
 * source: each side's fitted slope, converted by scale only like any
 * temperature difference. A band with no fit on a side reads `noFit`.
 */
export const hardwareChangeDeltaPerWattRows = (
  bands: readonly HardwareChangeBandDeltaComparison[],
  unit: TemperatureUnit,
  requiredPairedMinutes: number,
): HardwareChangeComparisonRow[] => {
  const scale = (kelvinPerWatt: number) =>
    convertTemperatureDelta(kelvinPerWatt, unit);
  const suffix = unit === "C" ? " K/W" : " °F/W";
  const base = quantityFormat(2, suffix);
  const format: RowFormat = {
    value: (raw) => base.value(scale(raw)),
    delta: (raw) => base.delta(scale(raw)),
  };
  return bands.map(
    ({ band, deltaPerWatt: { before, after, comparability } }) =>
      // A side with no fit may hold many paired minutes whose readings did not
      // vary, so it is withheld without claiming a minute count for it.
      before == null || after == null
        ? { band, cell: { kind: "noFit" } }
        : comparisonRow(
            band,
            { value: before.slope, sampleMinutes: before.pairedMinutes },
            { value: after.slope, sampleMinutes: after.pairedMinutes },
            comparability === "comparable",
            requiredPairedMinutes,
            format,
          ),
  );
};

/** A marker label to place: the marker's x and the label's width, in pixels. */
export type MarkerLabelBox = { x: number; width: number };

/**
 * Where a marker label is drawn: its left edge, and its tier. Tier 0 sits
 * right above the plot; each higher tier sits one label row above the last.
 */
export type PlacedMarkerLabel = { left: number; tier: number };

/** The space kept between two labels on one tier, in pixels. */
export const MARKER_LABEL_GAP = 4;

/**
 * Place the marker labels so that no two overlap (#2969), left to right.
 *
 * A label sits beside its marker: to the right in the plot's left half and
 * to the left in its right half, so it never runs off the plot. Where that
 * would overlap a label already placed, it flips to the other side if that
 * side fits inside the plot, and otherwise moves up a tier and tries again.
 * An isolated marker therefore keeps tier 0 and its usual side.
 *
 * Returns one placement per box, in the order of `boxes`.
 */
export const placeMarkerLabels = (
  boxes: readonly MarkerLabelBox[],
  plot: { left: number; right: number },
): PlacedMarkerLabel[] => {
  const middle = (plot.left + plot.right) / 2;
  const tiers: { left: number; right: number }[][] = [];
  const placed: PlacedMarkerLabel[] = new Array(boxes.length);
  const order = boxes
    .map((box, index) => ({ box, index }))
    .sort((a, b) => a.box.x - b.box.x);

  const fits = (tier: number, left: number, width: number) =>
    (tiers[tier] ?? []).every(
      (span) =>
        left + width + MARKER_LABEL_GAP <= span.left ||
        left >= span.right + MARKER_LABEL_GAP,
    );

  for (const { box, index } of order) {
    const toRight = box.x;
    const toLeft = box.x - box.width;
    const [preferred, other] =
      box.x >= middle ? [toLeft, toRight] : [toRight, toLeft];
    const otherInsidePlot =
      other >= plot.left && other + box.width <= plot.right;
    for (let tier = 0; ; tier++) {
      const left = fits(tier, preferred, box.width)
        ? preferred
        : otherInsidePlot && fits(tier, other, box.width)
          ? other
          : null;
      if (left != null) {
        tiers[tier] = [
          ...(tiers[tier] ?? []),
          { left, right: left + box.width },
        ];
        placed[index] = { left, tier };
        break;
      }
    }
  }
  return placed;
};
