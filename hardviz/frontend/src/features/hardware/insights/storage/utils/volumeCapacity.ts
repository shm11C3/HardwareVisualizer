import type {
  VolumeCapacityHistory,
  VolumeCapacityRecord,
  VolumeCapacitySample,
} from "@/rspc/bindings";

/**
 * The capacity section's periods. Periods up to 30 days read the
 * 10-minute samples, so unlike Storage Health they include 24 hours and
 * 7 days; longer ones read the daily records.
 */
export const capacityPeriods = [
  "24h",
  "7d",
  "30d",
  "90d",
  "1y",
  "all",
] as const;

export type CapacityPeriod = (typeof capacityPeriods)[number];

export const isCapacityPeriod = (value: unknown): value is CapacityPeriod =>
  capacityPeriods.includes(value as CapacityPeriod);

const fixedCapacityPeriodDays: Record<
  Exclude<CapacityPeriod, "all">,
  number
> = {
  "24h": 1,
  "7d": 7,
  "30d": 30,
  "90d": 90,
  "1y": 365,
};

/**
 * `all` reads the whole retained range. Daily capacity records share the
 * Storage Health retention setting.
 */
export const capacityPeriodDays = (
  period: CapacityPeriod,
  retentionDays: number,
): number =>
  period === "all" ? retentionDays : fixedCapacityPeriodDays[period];

const DAY_MS = 24 * 60 * 60 * 1000;

/** How often the app samples volume capacity. */
const SAMPLE_INTERVAL_MS = 10 * 60 * 1000;

/**
 * Two samples further apart than two sampling intervals have a missed pass
 * between them: the app was not running, or the machine slept.
 */
const SAMPLE_GAP_MS = 2 * SAMPLE_INTERVAL_MS;

/** One chart point: an instant in milliseconds, or null where there is a gap. */
export type CapacityPoint = { time: number; used: number | null };

/**
 * Sample points in time order, with a null point inside every gap longer
 * than two sampling intervals so the chart breaks there instead of joining
 * across it (DP-02).
 */
export const samplePoints = (
  samples: VolumeCapacitySample[],
): CapacityPoint[] => {
  const points: CapacityPoint[] = [];
  let previous: number | null = null;
  for (const sample of samples) {
    const time = Date.parse(sample.sampledAt);
    if (previous != null && time - previous > SAMPLE_GAP_MS) {
      points.push({ time: (previous + time) / 2, used: null });
    }
    points.push({ time, used: sample.usedBytes });
    previous = time;
  }
  return points;
};

const dateKeyToUtc = (key: string) => {
  const [year, month, day] = key.split("-").map(Number);
  return Date.UTC(year, month - 1, day);
};

/**
 * One point per local date from `since` to `until`, at the date's UTC
 * midnight. The line is the used bytes at the end of each date; a date the
 * app did not run has no record and is null.
 */
export const recordPoints = (
  records: VolumeCapacityRecord[],
  since: string,
  until: string,
): CapacityPoint[] => {
  const byDate = new Map(
    records.map((record) => [record.date, record.endUsedBytes]),
  );
  const points: CapacityPoint[] = [];
  for (
    let time = dateKeyToUtc(since);
    time <= dateKeyToUtc(until);
    time += DAY_MS
  ) {
    const date = new Date(time).toISOString().slice(0, 10);
    points.push({ time, used: byDate.get(date) ?? null });
  }
  return points;
};

/** A point with no neighbour on either side, which a line cannot draw. */
export const isIsolatedPoint = (points: CapacityPoint[], index: number) =>
  points[index]?.used != null &&
  points[index - 1]?.used == null &&
  points[index + 1]?.used == null;

/** The newest used bytes in the period, or null when every point is a gap. */
export const latestUsedBytes = (points: CapacityPoint[]): number | null => {
  for (let index = points.length - 1; index >= 0; index -= 1) {
    const used = points[index].used;
    if (used != null) return used;
  }
  return null;
};

/** One volume ready to chart, whichever tier the period read. */
export type CapacityVolume = {
  volumeId: string;
  mountPoint: string;
  totalBytes: number;
  isCurrent: boolean;
  /**
   * When a volume that is no longer sampled was last recorded: its newest
   * sample, or its newest daily record's date once the samples expired.
   */
  lastRecorded:
    | { kind: "instant"; at: string }
    | { kind: "date"; date: string }
    | null;
  points: CapacityPoint[];
};

export type CapacityChartRange =
  | { kind: "samples"; from: number; to: number }
  | { kind: "records"; since: string; until: string };

const lastRecorded = (
  lastSampledAt: string | null,
  lastDate: string | undefined,
): CapacityVolume["lastRecorded"] => {
  if (lastSampledAt != null) return { kind: "instant", at: lastSampledAt };
  if (lastDate != null) return { kind: "date", date: lastDate };
  return null;
};

/**
 * The volumes of a loaded history as chart series, in the order the backend
 * sends them: volumes in the newest sampling pass first.
 */
export const capacityVolumes = (
  history: Exclude<VolumeCapacityHistory, { kind: "needsNativeDatabase" }>,
  range: { since: string; until: string },
): CapacityVolume[] =>
  history.kind === "samples"
    ? history.volumes.map((volume) => ({
        volumeId: volume.volumeId,
        mountPoint: volume.mountPoint,
        totalBytes: volume.totalBytes,
        isCurrent: volume.isCurrent,
        lastRecorded: lastRecorded(volume.lastSampledAt, undefined),
        points: samplePoints(volume.samples),
      }))
    : history.volumes.map((volume) => ({
        volumeId: volume.volumeId,
        mountPoint: volume.mountPoint,
        totalBytes: volume.totalBytes,
        isCurrent: volume.isCurrent,
        lastRecorded: lastRecorded(
          volume.lastSampledAt,
          volume.records.at(-1)?.date,
        ),
        points: recordPoints(volume.records, range.since, range.until),
      }));

/** The share of the volume in use, in whole percent. */
export const usedPercent = (used: number, total: number) =>
  total > 0 ? Math.round((used / total) * 100) : 0;

const BYTES_PER_MB = 1_000_000;
const BYTES_PER_GB = 1_000_000_000;
const BYTES_PER_TB = 1_000_000_000_000;

/**
 * Volume sizes in decimal units, as drive makers and the dashboard state
 * them. Below 1 GB it reads in MB, so a small fixed volume such as an EFI
 * partition does not read as 0 GB.
 */
export const formatCapacityBytes = (bytes: number) => {
  if (bytes >= BYTES_PER_TB) return `${(bytes / BYTES_PER_TB).toFixed(1)} TB`;
  if (bytes >= BYTES_PER_GB) {
    return `${Math.round(bytes / BYTES_PER_GB).toLocaleString()} GB`;
  }
  return `${Math.round(bytes / BYTES_PER_MB).toLocaleString()} MB`;
};

/** The instants a samples read covers: the same window the backend reads. */
export const sampleWindow = (periodDays: number, now: number) => ({
  from: now - periodDays * DAY_MS,
  to: now,
});
