import type {
  StorageHealthDeviceHistory,
  StorageHealthRecord,
  StorageHealthStatus,
} from "@/rspc/bindings";

/** Signals shown as their latest value rather than as a line. */
export const currentValueSignals = [
  "hostWritesBytes",
  "availableSparePercent",
  "powerOnHours",
] as const;

/** Cumulative counters, where a rise is what the user needs to see. */
export const counterSignals = [
  "mediaErrors",
  "errorLogEntries",
  "unsafeShutdownCount",
  "reallocatedSectorCount",
  "currentPendingSectorCount",
  "offlineUncorrectableCount",
] as const;

export type CurrentValueSignal = (typeof currentValueSignals)[number];
export type CounterSignal = (typeof counterSignals)[number];
export type StorageSignal =
  | "percentageUsed"
  | CurrentValueSignal
  | CounterSignal;

/** Every signal Storage Insight shows, in display order. */
const displayedSignals: StorageSignal[] = [
  "percentageUsed",
  ...currentValueSignals,
  ...counterSignals,
];

export const signalValue = (
  record: StorageHealthRecord,
  signal: StorageSignal,
): number | null => record[signal];

const healthRank: Record<StorageHealthStatus, number> = {
  good: 0,
  unknown: 1,
  warning: 2,
  critical: 3,
};

const latestRecord = (history: StorageHealthDeviceHistory) =>
  history.records[history.records.length - 1];

const latestDateOf = (histories: StorageHealthDeviceHistory[]) =>
  histories.reduce<string | null>((latest, history) => {
    const date = latestRecord(history)?.date ?? null;
    return date && (!latest || date > latest) ? date : latest;
  }, null);

/**
 * Active devices recorded on the latest date among active devices first, by
 * that record's severity and then by name: the candidates and order the
 * dashboard uses to pick its Focus Storage Device. The rest follow, active
 * devices first, each by its last record's severity and then by name.
 */
export const orderDeviceHistories = (
  histories: StorageHealthDeviceHistory[],
): StorageHealthDeviceHistory[] => {
  const latestDate = latestDateOf(
    histories.filter((history) => history.isActive),
  );
  const onLatestDate = (history: StorageHealthDeviceHistory) =>
    history.isActive && latestRecord(history).date === latestDate;
  return [...histories].sort((a, b) => {
    if (onLatestDate(a) !== onLatestDate(b)) return onLatestDate(a) ? -1 : 1;
    if (a.isActive !== b.isActive) return a.isActive ? -1 : 1;
    const latestA = latestRecord(a);
    const latestB = latestRecord(b);
    const rankDiff =
      healthRank[latestB.healthStatus] - healthRank[latestA.healthStatus];
    if (rankDiff !== 0) return rankDiff;
    return latestA.displayName.localeCompare(latestB.displayName);
  });
};

const isWarning = (record: StorageHealthRecord) =>
  record.warningLevel === "warning" || record.warningLevel === "critical";

/**
 * The first record of the warning the latest record still shows, or null when
 * the latest record is not a warning. An `unknown` day ends the run: it is no
 * evidence that the warning had already started (DP-02).
 */
export const warningSince = (
  records: StorageHealthRecord[],
): StorageHealthRecord | null => {
  let since: StorageHealthRecord | null = null;
  for (let index = records.length - 1; index >= 0; index -= 1) {
    if (!isWarning(records[index])) break;
    since = records[index];
  }
  return since;
};

/**
 * The device Storage Insight opens on: the Selected Storage Device while it
 * has history in the period, active or not, otherwise the Focus Storage
 * Device (DP-06).
 */
export const chooseSubjectDeviceId = (
  histories: StorageHealthDeviceHistory[],
  selectedDeviceId: string | null,
): string | null => {
  if (
    selectedDeviceId &&
    histories.some((history) => history.deviceId === selectedDeviceId)
  ) {
    return selectedDeviceId;
  }
  return orderDeviceHistories(histories)[0]?.deviceId ?? null;
};

const DAY_MS = 24 * 60 * 60 * 1000;

const dateKeyToUtc = (key: string) => {
  const [year, month, day] = key.split("-").map(Number);
  return Date.UTC(year, month - 1, day);
};

const utcToDateKey = (time: number) =>
  new Date(time).toISOString().slice(0, 10);

export type DailyPoint = { date: string; value: number | null };

/**
 * One point per local date from `since` to `until`. A date without a record,
 * or a record without the signal, is `null` so the chart shows a gap instead
 * of joining across it.
 */
export const dailySeries = (
  records: StorageHealthRecord[],
  signal: StorageSignal,
  since: string,
  until: string,
): DailyPoint[] => {
  const byDate = new Map(records.map((record) => [record.date, record]));
  const points: DailyPoint[] = [];
  for (
    let time = dateKeyToUtc(since);
    time <= dateKeyToUtc(until);
    time += DAY_MS
  ) {
    const date = utcToDateKey(time);
    const record = byDate.get(date);
    points.push({ date, value: record ? signalValue(record, signal) : null });
  }
  return points;
};

/**
 * The bytes the host wrote on each local date: the rise in the cumulative
 * host writes since the previous date. A date whose own record or previous
 * date's record is missing stays `null`, since the rise then spans days the
 * app did not see and cannot be attributed to one of them (DP-02).
 */
export const dailyWrites = (
  records: StorageHealthRecord[],
  since: string,
  until: string,
): DailyPoint[] => {
  const byDate = new Map(records.map((record) => [record.date, record]));
  const total = (date: string) => {
    const record = byDate.get(date);
    return record ? signalValue(record, "hostWritesBytes") : null;
  };
  return dailySeries(records, "hostWritesBytes", since, until).map(
    ({ date }) => {
      const today = total(date);
      const previous = total(utcToDateKey(dateKeyToUtc(date) - DAY_MS));
      return {
        date,
        value:
          today != null && previous != null && today >= previous
            ? today - previous
            : null,
      };
    },
  );
};

/** Percent points kept below and above Storage Wear's recorded range. */
const WEAR_AXIS_PADDING = 2;

/**
 * The Storage Wear axis: the recorded range with a little room, not 0 to
 * 100, since wear moves a few points a year and would read as flat. There is
 * no ceiling: a drive past its rated endurance reports more than 100.
 */
export const wearDomain = (points: DailyPoint[]): [number, number] => {
  const values = points.flatMap(({ value }) => (value == null ? [] : [value]));
  if (values.length === 0) return [0, 100];
  return [
    Math.max(0, Math.floor(Math.min(...values)) - WEAR_AXIS_PADDING),
    Math.ceil(Math.max(...values)) + WEAR_AXIS_PADDING,
  ];
};

export type CounterChange = {
  first: number;
  last: number;
  increaseDates: string[];
  /**
   * Every rise added up. A pending sector count can go back down once the
   * sectors are reallocated, so `last - first` would hide the rise.
   */
  totalRise: number;
};

/** How a counter moved over the period, or null when it was never reported. */
export const counterChange = (
  records: StorageHealthRecord[],
  signal: CounterSignal,
): CounterChange | null => {
  let first: number | null = null;
  let previous: number | null = null;
  const increaseDates: string[] = [];
  let totalRise = 0;
  for (const record of records) {
    const value = signalValue(record, signal);
    if (value == null) continue;
    if (first === null) first = value;
    if (previous !== null && value > previous) {
      increaseDates.push(record.date);
      totalRise += value - previous;
    }
    previous = value;
  }
  if (first === null || previous === null) return null;
  return { first, last: previous, increaseDates, totalRise };
};

export type CounterSummary =
  | { kind: "notReported" }
  | { kind: "unchanged" }
  | { kind: "rose"; rises: { signal: CounterSignal; delta: number }[] };

/**
 * A device's counters in one line: which rose and by how much, or that none
 * rose, or that the device reports none, which is not the same as none rising
 * (DP-02).
 */
export const counterSummary = (
  records: StorageHealthRecord[],
): CounterSummary => {
  const changes = counterSignals.flatMap((signal) => {
    const change = counterChange(records, signal);
    return change ? [{ signal, delta: change.totalRise }] : [];
  });
  if (changes.length === 0) return { kind: "notReported" };
  const rises = changes.filter(({ delta }) => delta > 0);
  return rises.length > 0 ? { kind: "rose", rises } : { kind: "unchanged" };
};

/** The signals reported on at least one day, in display order. */
export const reportedSignals = (
  records: StorageHealthRecord[],
): StorageSignal[] =>
  displayedSignals.filter((signal) =>
    records.some((record) => signalValue(record, signal) != null),
  );

const localDateKey = (date: Date) =>
  `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;

/**
 * The local dates a `periodDays` read covers, today included: the same range
 * `get_storage_health_history` reads.
 */
export const periodRange = (
  periodDays: number,
  now: Date = new Date(),
): { since: string; until: string } => {
  const until = localDateKey(now);
  const since = utcToDateKey(
    dateKeyToUtc(until) - (Math.max(periodDays, 1) - 1) * DAY_MS,
  );
  return { since, until };
};
