/**
 * Storage Insight's volume capacity model: turns a capacity history read
 * into one chart series per volume, with gaps where a sampling pass or a day
 * is missing.
 */
import type {
  VolumeCapacityHistory,
  VolumeCapacityRecord,
  VolumeCapacitySample,
} from "@/rspc/bindings";

const DAY_MS = 24 * 60 * 60 * 1000;

/**
 * Two samples further apart than two sampling intervals have a missed pass
 * between them: the app was not running, or the machine slept.
 */
const MISSED_PASS_INTERVALS = 2;

/** One chart point: an instant in milliseconds, or null where there is a gap. */
export type CapacityPoint = { time: number; used: number | null };

/**
 * Sample points in time order, with a null point inside every gap longer
 * than two sampling intervals so the chart breaks there instead of joining
 * across it (DP-02).
 */
export const samplePoints = (
  samples: VolumeCapacitySample[],
  sampleIntervalSeconds: number,
): CapacityPoint[] => {
  const gapMs = MISSED_PASS_INTERVALS * sampleIntervalSeconds * 1000;
  const points: CapacityPoint[] = [];
  let previous: number | null = null;
  for (const sample of samples) {
    const time = Date.parse(sample.sampledAt);
    if (previous != null && time - previous > gapMs) {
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
  /** The projected used-space line, or null when the volume draws none. */
  projection: CapacityProjection | null;
};

export type CapacityChartRange =
  | { kind: "samples"; from: number; to: number }
  | { kind: "records"; since: string; until: string };

/**
 * How far the chart reaches past now for the projected line, as a share of
 * the shown period: six hours on 24 hours, about three months on a year.
 */
export const PROJECTION_HORIZON_SHARE = 0.25;

/** The fewest daily records in the trend window a projection is fitted to. */
export const MIN_TREND_RECORDS = 14;

/** A straight projected line from the newest recorded point. */
export type CapacityProjection = {
  from: { time: number; used: number };
  to: { time: number; used: number };
  /** Whether the line stops because it reached the volume's total size. */
  reachesTotal: boolean;
};

/**
 * The growth of used bytes per day, fitted by least squares to the used
 * bytes at the end of each daily record. Null with fewer than
 * {@link MIN_TREND_RECORDS} records, or when used space did not grow: a flat
 * or shrinking trend projects nothing rather than a line that never ends
 * (DP-02).
 */
export const trendBytesPerDay = (
  records: VolumeCapacityRecord[],
): number | null => {
  if (records.length < MIN_TREND_RECORDS) return null;
  const days = records.map((record) => dateKeyToUtc(record.date) / DAY_MS);
  const used = records.map((record) => record.endUsedBytes);
  const meanDay = days.reduce((sum, day) => sum + day, 0) / days.length;
  const meanUsed = used.reduce((sum, value) => sum + value, 0) / used.length;
  let covariance = 0;
  let variance = 0;
  for (let index = 0; index < days.length; index += 1) {
    covariance += (days[index] - meanDay) * (used[index] - meanUsed);
    variance += (days[index] - meanDay) ** 2;
  }
  if (variance === 0) return null;
  const slope = covariance / variance;
  return slope > 0 ? slope : null;
};

/** The first and last instants a chart range covers before any projection. */
export const rangeBounds = (range: CapacityChartRange): [number, number] =>
  range.kind === "samples"
    ? [range.from, range.to]
    : [dateKeyToUtc(range.since), dateKeyToUtc(range.until)];

/** Where a chart with a projected line ends. */
export const projectionEnd = (range: CapacityChartRange) => {
  const [start, end] = rangeBounds(range);
  return end + (end - start) * PROJECTION_HORIZON_SHARE;
};

const latestPoint = (points: CapacityPoint[]) => {
  for (let index = points.length - 1; index >= 0; index -= 1) {
    const used = points[index].used;
    if (used != null) return { time: points[index].time, used };
  }
  return null;
};

/**
 * The projected line of one volume: from its newest point, at the trend of
 * its daily records, to the end of the chart or to its total size,
 * whichever comes first. Only a volume still mounted projects; a past
 * volume's trend does not continue from today.
 */
export const projectCapacity = (
  volume: Pick<CapacityVolume, "isCurrent" | "totalBytes" | "points">,
  trendRecords: VolumeCapacityRecord[],
  end: number,
): CapacityProjection | null => {
  if (!volume.isCurrent) return null;
  const perDay = trendBytesPerDay(trendRecords);
  const from = latestPoint(volume.points);
  if (perDay == null || from == null || from.time >= end) return null;
  if (from.used >= volume.totalBytes) return null;
  const fullAt =
    from.time + ((volume.totalBytes - from.used) / perDay) * DAY_MS;
  if (fullAt <= end) {
    return {
      from,
      to: { time: fullAt, used: volume.totalBytes },
      reachesTotal: true,
    };
  }
  return {
    from,
    to: { time: end, used: from.used + ((end - from.time) / DAY_MS) * perDay },
    reachesTotal: false,
  };
};

/** A chart point that may also carry the projected line. */
export type CapacityChartPoint = CapacityPoint & { projected?: number };

/**
 * The volume's points with the projected line added: it starts on the
 * newest recorded point and ends on a point of its own past it.
 */
export const chartPoints = (volume: CapacityVolume): CapacityChartPoint[] => {
  const { projection } = volume;
  if (projection == null) return volume.points;
  return [
    ...volume.points.map((point) =>
      point.time === projection.from.time && point.used != null
        ? { ...point, projected: point.used }
        : point,
    ),
    { time: projection.to.time, used: null, projected: projection.to.used },
  ];
};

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
 * sends them: volumes in the newest sampling pass first. `dates` are the
 * local dates a records read covers, and `range` is the chart the series are
 * drawn on, which a projected line extends past.
 */
export const capacityVolumes = (
  history: Exclude<VolumeCapacityHistory, { kind: "needsNativeDatabase" }>,
  dates: { since: string; until: string },
  range: CapacityChartRange,
): CapacityVolume[] => {
  const trendRecords = new Map(
    history.trendRecords.map((series) => [series.volumeId, series.records]),
  );
  const end = projectionEnd(range);
  const withProjection = (
    volume: Omit<CapacityVolume, "projection">,
  ): CapacityVolume => ({
    ...volume,
    projection: projectCapacity(
      volume,
      trendRecords.get(volume.volumeId) ?? [],
      end,
    ),
  });
  const volumes: Omit<CapacityVolume, "projection">[] =
    history.kind === "samples"
      ? history.volumes.map((volume) => ({
          volumeId: volume.volumeId,
          mountPoint: volume.mountPoint,
          totalBytes: volume.totalBytes,
          isCurrent: volume.isCurrent,
          lastRecorded: lastRecorded(volume.lastSampledAt, undefined),
          points: samplePoints(volume.samples, history.sampleIntervalSeconds),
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
          points: recordPoints(volume.records, dates.since, dates.until),
        }));
  return volumes.map(withProjection);
};

/** The share of the volume in use, in whole percent. */
export const usedPercent = (used: number, total: number) =>
  total > 0 ? Math.round((used / total) * 100) : 0;

/** The instants a samples read covers: the same window the backend reads. */
export const sampleWindow = (periodDays: number, now: number) => ({
  from: now - periodDays * DAY_MS,
  to: now,
});
