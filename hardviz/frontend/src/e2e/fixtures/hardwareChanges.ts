import type {
  CoolingBaselinePeriod_Serialize as CoolingBaselinePeriod,
  CoolingLoadBand,
  HardwareChange_Serialize as HardwareChange,
  HardwareChangeAmbientReading_Serialize as HardwareChangeAmbientReading,
  HardwareChangeBandComparison_Serialize as HardwareChangeBandComparison,
  HardwareChangeBandMetricComparison_Serialize as HardwareChangeBandMetricComparison,
  HardwareChangeComparison_Serialize as HardwareChangeComparison,
  HardwareChangeComparisons_Serialize as HardwareChangeComparisons,
  HardwareChangeComparisonWindow_Serialize as HardwareChangeComparisonWindow,
  HardwareChangePower_Serialize as HardwareChangePower,
  HardwareChanges_Serialize as HardwareChanges,
  HardwareChangeWriteOutcome,
} from "@/rspc/bindings";

/** Same window Core keeps for Hardware Changes: the cooling daily summary's
 * retention, ending today. */
const RECORDABLE_DAYS = 400;
const DAY_MS = 24 * 60 * 60 * 1000;

/** `YYYY-MM-DD` of the local calendar day `offsetDays` before now. The E2E
 * browser runs in UTC with a pinned clock, so this is deterministic. */
const localDate = (offsetDays: number): string => {
  const day = new Date(Date.now() - offsetDays * DAY_MS);
  const month = String(day.getMonth() + 1).padStart(2, "0");
  const date = String(day.getDate()).padStart(2, "0");
  return `${day.getFullYear()}-${month}-${date}`;
};

/**
 * Records for `?hardwareChanges=recorded`: one today (inside the default
 * 24h view), one in the 30-day view and one only the 90-day view reaches.
 */
const recordedFixture = (): HardwareChange[] => [
  {
    date: localDate(40),
    parts: ["case"],
    note: null,
  },
  {
    date: localDate(12),
    parts: ["fan"],
    note: "Added two intake fans",
  },
  {
    date: localDate(0),
    parts: ["cooler", "thermalPaste"],
    note: "Swapped to a 360 mm AIO",
  },
];

/**
 * Records for `?hardwareChanges=adjacent`: three changes on consecutive days
 * and one a day after a gap, all inside the 30-day view, so their labels
 * would overlap if each sat beside its marker (#2969).
 */
const adjacentFixture = (): HardwareChange[] => [
  { date: localDate(9), parts: ["cpu", "motherboard"], note: null },
  { date: localDate(8), parts: ["cooler"], note: null },
  { date: localDate(7), parts: ["thermalPaste"], note: null },
  { date: localDate(5), parts: ["fan"], note: null },
];

/** Which records the mock starts with (`?hardwareChanges=`). */
export type HardwareChangeScenario = "recorded" | "adjacent" | null;

export const hardwareChangeScenario = (
  value: string | null,
): HardwareChangeScenario =>
  value === "recorded" || value === "adjacent" ? value : null;

/** Mutable Hardware Change records, answered by the Core rules: a record on
 * a date that already has one adds its parts and takes the new note, an edit
 * onto another record's date is refused, and dates outside the kept window
 * are refused. */
export type HardwareChangeMockState = {
  changes: HardwareChange[];
};

export const createHardwareChangeMockState = (
  scenario: HardwareChangeScenario,
): HardwareChangeMockState => ({
  changes:
    scenario === "recorded"
      ? recordedFixture()
      : scenario === "adjacent"
        ? adjacentFixture()
        : [],
});

const sorted = (changes: HardwareChange[]) =>
  [...changes].sort((left, right) => left.date.localeCompare(right.date));

const outOfRange = (date: string) =>
  date < localDate(RECORDABLE_DAYS) || date > localDate(0);

const normalized = (change: HardwareChange): HardwareChange => {
  const note = change.note?.trim();
  return { ...change, note: note ? note : null };
};

export const hardwareChangesAnswer = (
  state: HardwareChangeMockState,
  needsNativeDatabase: boolean,
): HardwareChanges =>
  needsNativeDatabase
    ? { kind: "needsNativeDatabase" }
    : {
        kind: "available",
        earliestDate: localDate(RECORDABLE_DAYS),
        latestDate: localDate(0),
        changes: sorted(state.changes),
      };

export const recordHardwareChange = (
  state: HardwareChangeMockState,
  change: HardwareChange,
): HardwareChangeWriteOutcome => {
  if (outOfRange(change.date)) return "dateOutOfRange";
  const incoming = normalized(change);
  const existing = state.changes.find((row) => row.date === incoming.date);
  if (existing == null) {
    state.changes.push(incoming);
    return "saved";
  }
  existing.parts = [...new Set([...existing.parts, ...incoming.parts])];
  existing.note = incoming.note;
  return "saved";
};

export const updateHardwareChange = (
  state: HardwareChangeMockState,
  originalDate: string,
  change: HardwareChange,
): HardwareChangeWriteOutcome => {
  if (outOfRange(change.date)) return "dateOutOfRange";
  const index = state.changes.findIndex((row) => row.date === originalDate);
  if (index < 0) return "notFound";
  if (
    change.date !== originalDate &&
    state.changes.some((row) => row.date === change.date)
  ) {
    return "dateTaken";
  }
  state.changes[index] = normalized(change);
  return "saved";
};

export const deleteHardwareChange = (
  state: HardwareChangeMockState,
  date: string,
): HardwareChangeWriteOutcome => {
  const index = state.changes.findIndex((row) => row.date === date);
  if (index < 0) return "notFound";
  state.changes.splice(index, 1);
  return "saved";
};

/** Baseline the period before the first change pins; the same window the
 * established `get_cooling_baseline_delta` fixture reports. */
const FIRST_PERIOD_BASELINE = {
  idleTemperatureAvg: 32,
  windowStartDate: "2025-11-01",
  windowEndDate: "2025-11-14",
};

/** Idle temperature each later period pins, one degree lower per change. */
const AFTER_CHANGE_BASELINE_STEP = 1;

/**
 * `get_cooling_baseline_periods`: the period before the first change, then
 * one per recorded change up to today. A period pins its baseline once the
 * seven days after its change have passed; a newer one is still
 * establishing.
 */
export const baselinePeriodsAnswer = (
  state: HardwareChangeMockState,
): CoolingBaselinePeriod[] => {
  const today = dayNumber(localDate(0));
  const changes = sorted(state.changes).filter(
    (change) => dayNumber(change.date) <= today,
  );
  return [
    { changeDate: null, baseline: FIRST_PERIOD_BASELINE },
    ...changes.map((change, index) => {
      const first = dayNumber(change.date) + 1;
      const last = first + WINDOW_DAYS - 1;
      return {
        changeDate: change.date,
        baseline:
          last < today
            ? {
                idleTemperatureAvg:
                  FIRST_PERIOD_BASELINE.idleTemperatureAvg -
                  (index + 1) * AFTER_CHANGE_BASELINE_STEP,
                windowStartDate: dayText(first),
                windowEndDate: dayText(last),
              }
            : null,
      };
    }),
  ];
};

/** Which ambient reading the mocked comparisons carry
 * (`?hardwareChangeAmbient=`): none by default, one source on both sides, or
 * a different source on each side. */
export type HardwareChangeAmbientScenario =
  "none" | "sameSource" | "sourceDiffers";

/** Recorded days in a full window, as Core's
 * `HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS`. */
const WINDOW_DAYS = 7;
const REQUIRED_SAMPLE_MINUTES = 30;
/** Core's `COOLING_COVARIATE_COMPARISON_MINIMUM_PAIRED_MINUTES`. */
const DELTA_PER_WATT_REQUIRED_PAIRED_MINUTES = 60;

const dayNumber = (date: string) =>
  Date.UTC(
    Number(date.slice(0, 4)),
    Number(date.slice(5, 7)) - 1,
    Number(date.slice(8, 10)),
  ) / DAY_MS;

const dayText = (day: number) =>
  new Date(day * DAY_MS).toISOString().slice(0, 10);

/** A window of `count` consecutive days starting at day `first`. */
const mockWindow = (
  first: number,
  count: number,
  cutBy: string | null,
): HardwareChangeComparisonWindow => ({
  dates:
    count === 0
      ? null
      : { startDate: dayText(first), endDate: dayText(first + count - 1) },
  recordedDays: count,
  cutBy: count < WINDOW_DAYS ? cutBy : null,
});

const mockBands: HardwareChangeBandComparison[] = [
  {
    band: "idle",
    before: { temperatureAvg: 41.2, sampleMinutes: 2_940 },
    after: { temperatureAvg: 37.8, sampleMinutes: 2_760 },
    comparability: "comparable",
  },
  {
    band: "low",
    before: { temperatureAvg: 52.4, sampleMinutes: 1_180 },
    after: { temperatureAvg: 48.9, sampleMinutes: 1_240 },
    comparability: "comparable",
  },
  {
    band: "mid",
    before: { temperatureAvg: 63.0, sampleMinutes: 95 },
    after: { temperatureAvg: 60.1, sampleMinutes: 80 },
    comparability: "comparable",
  },
  {
    band: "high",
    before: { temperatureAvg: 74.5, sampleMinutes: 40 },
    after: { temperatureAvg: 71.0, sampleMinutes: 12 },
    comparability: "tooFewSampleMinutes",
  },
];

/** Made-up per-band readings: each side's mean and its minutes, gated
 * like the temperature (`REQUIRED_SAMPLE_MINUTES`). */
const mockMetricBands = (
  rows: [CoolingLoadBand, number, number, number, number][],
): HardwareChangeBandMetricComparison[] =>
  rows.map(([band, before, beforeMinutes, after, afterMinutes]) => ({
    band,
    before: { avg: before, sampleMinutes: beforeMinutes },
    after: { avg: after, sampleMinutes: afterMinutes },
    comparability:
      beforeMinutes >= REQUIRED_SAMPLE_MINUTES &&
      afterMinutes >= REQUIRED_SAMPLE_MINUTES
        ? "comparable"
        : "tooFewSampleMinutes",
  }));

const mockPower: HardwareChangePower = {
  kind: "compared",
  bands: mockMetricBands([
    ["idle", 14.2, 2_940, 14.0, 2_760],
    ["low", 28.6, 1_180, 28.1, 1_240],
    ["mid", 61.0, 95, 60.4, 80],
    ["high", 88.0, 40, 87.5, 12],
  ]),
};

const mockCpuFanBands = mockMetricBands([
  ["idle", 1_120, 2_940, 860, 2_760],
  ["low", 1_380, 1_180, 1_010, 1_240],
  ["mid", 1_760, 95, 1_290, 80],
  ["high", 2_150, 40, 1_640, 12],
]);

const mockCaseFanBands = mockMetricBands([
  ["idle", 780, 2_940, 760, 2_760],
  ["low", 820, 1_180, 800, 1_240],
  ["mid", 950, 95, 930, 80],
  ["high", 1_100, 40, 1_080, 12],
]);

const mockAmbient = (
  scenario: HardwareChangeAmbientScenario,
): HardwareChangeAmbientReading => {
  if (scenario === "sameSource") {
    return {
      kind: "sameSource",
      source: "Room sensor",
      requiredSampleMinutes: REQUIRED_SAMPLE_MINUTES,
      deltaPerWattRequiredPairedMinutes: DELTA_PER_WATT_REQUIRED_PAIRED_MINUTES,
      bands: mockBands.map((entry) => ({
        band: entry.band,
        before: {
          deltaAvg:
            entry.before.temperatureAvg == null
              ? null
              : entry.before.temperatureAvg - 22.5,
          sampleMinutes: entry.before.sampleMinutes,
        },
        after: {
          deltaAvg:
            entry.after.temperatureAvg == null
              ? null
              : entry.after.temperatureAvg - 21.9,
          sampleMinutes: entry.after.sampleMinutes,
        },
        comparability: entry.comparability,
        deltaPerWatt:
          entry.band === "idle" || entry.band === "low"
            ? {
                before: {
                  slope: 0.42,
                  pairedMinutes: entry.before.sampleMinutes,
                },
                after: {
                  slope: 0.31,
                  pairedMinutes: entry.after.sampleMinutes,
                },
                comparability: "comparable",
              }
            : {
                before: null,
                after: null,
                comparability: "tooFewSampleMinutes",
              },
      })),
    };
  }
  if (scenario === "sourceDiffers") {
    return {
      kind: "sourceDiffers",
      before: "Room sensor",
      after: "Desk sensor",
    };
  }
  return { kind: "noAmbientReading" };
};

/**
 * The comparison of every record, by the same window rules as Core over a
 * machine that recorded every day up to yesterday: seven days on each side,
 * the change day in neither, each window cut at a neighbouring change, and
 * the after window collecting until it is full. The band readings are the
 * same made-up numbers for every change.
 */
export const hardwareChangeComparisonsAnswer = (
  state: HardwareChangeMockState,
  needsNativeDatabase: boolean,
  ambient: HardwareChangeAmbientScenario,
): HardwareChangeComparisons => {
  if (needsNativeDatabase) {
    return { kind: "needsNativeDatabase" };
  }
  const yesterday = dayNumber(localDate(1));
  const changes = sorted(state.changes);
  return {
    kind: "available",
    comparisons: changes.map((change, index) => {
      const day = dayNumber(change.date);
      const previous = changes[index - 1]?.date ?? null;
      const next = changes[index + 1]?.date ?? null;
      const beforeCount = Math.min(
        WINDOW_DAYS,
        previous == null ? WINDOW_DAYS : day - dayNumber(previous) - 1,
      );
      const afterLast = Math.min(
        yesterday,
        next == null ? Number.POSITIVE_INFINITY : dayNumber(next) - 1,
      );
      const afterCount = Math.max(0, Math.min(WINDOW_DAYS, afterLast - day));
      const before = mockWindow(day - beforeCount, beforeCount, previous);
      const after = mockWindow(day + 1, afterCount, next);
      const comparison: HardwareChangeComparison = {
        changeDate: change.date,
        windowDays: WINDOW_DAYS,
        state:
          afterCount < WINDOW_DAYS && next == null
            ? { status: "collecting", before, after }
            : {
                status: "compared",
                before,
                after,
                bands: mockBands,
                requiredSampleMinutes: REQUIRED_SAMPLE_MINUTES,
                ambient: mockAmbient(ambient),
                power: mockPower,
                fans: change.parts.includes("motherboard")
                  ? {
                      kind: "notPaired",
                      before: ["CPU_FAN", "SYS_FAN1"],
                      after: ["CPU_FAN", "SYS_FAN2"],
                    }
                  : {
                      kind: "paired",
                      fans: [
                        { fanSource: "CPU_FAN", bands: mockCpuFanBands },
                        { fanSource: "SYS_FAN1", bands: mockCaseFanBands },
                      ],
                      beforeOnly: [],
                      afterOnly: ["PUMP"],
                    },
              },
      };
      return comparison;
    }),
  };
};

/** The ambient scenario a `?hardwareChangeAmbient=` value names. */
export const hardwareChangeAmbientScenario = (
  value: string | null,
): HardwareChangeAmbientScenario =>
  value === "sameSource" || value === "sourceDiffers" ? value : "none";
