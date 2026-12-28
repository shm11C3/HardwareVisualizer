import type {
  ArchiveSeriesPoint_Serialize as ArchiveSeriesPoint,
  WorkloadPeriod_Serialize as WorkloadPeriod,
  WorkloadPeriodRule,
} from "@/rspc/bindings";

const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;

/** The Workload Periods that started on one local day, newest first. */
export type ActivityDay = {
  /** Local midnight of the day, in epoch milliseconds. */
  date: number;
  periods: WorkloadPeriod[];
};

export const groupPeriodsByDay = (
  periods: readonly WorkloadPeriod[],
): ActivityDay[] => {
  const byDate = new Map<number, WorkloadPeriod[]>();
  for (const period of periods) {
    const date = new Date(period.start).setHours(0, 0, 0, 0);
    byDate.set(date, [...(byDate.get(date) ?? []), period]);
  }
  return [...byDate.entries()]
    .map(([date, group]) => ({
      date,
      periods: group.sort((a, b) => Date.parse(b.start) - Date.parse(a.start)),
    }))
    .sort((a, b) => b.date - a.date);
};

/** The span a timeline draws, in epoch milliseconds. */
export type TimelineWindow = { start: number; end: number };

/**
 * The whole local hours that hold every period, so short ones stay wide
 * enough to see. It runs past midnight when a period does.
 */
export const timelineWindow = (
  periods: readonly WorkloadPeriod[],
): TimelineWindow => {
  const start = new Date(
    Math.min(...periods.map((period) => Date.parse(period.start))),
  ).setMinutes(0, 0, 0);
  const lastEnd = Math.max(...periods.map((period) => Date.parse(period.end)));
  return {
    start,
    end: start + Math.ceil((lastEnd - start) / HOUR_MS) * HOUR_MS,
  };
};

const MAX_TICKS = 8;
const TICK_HOURS = [1, 2, 3, 6, 12, 24];

/** Evenly spaced hours to label, few enough to stay readable. */
export const timelineTicks = ({ start, end }: TimelineWindow): number[] => {
  const hours = (end - start) / HOUR_MS;
  const step =
    TICK_HOURS.find((candidate) => hours / candidate < MAX_TICKS) ??
    Math.ceil(hours / MAX_TICKS);
  return Array.from(
    { length: Math.floor(hours / step) + 1 },
    (_, index) => start + index * step * HOUR_MS,
  );
};

const MAX_BUCKETS = 300;
const BUCKET_MINUTES = [1, 2, 5, 10, 15, 30];

export const timelineBucketMs = ({ start, end }: TimelineWindow): number => {
  const minutes = (end - start) / MINUTE_MS;
  const width =
    BUCKET_MINUTES.find((candidate) => minutes / candidate <= MAX_BUCKETS) ??
    30;
  return width * MINUTE_MS;
};

/**
 * One value per bucket across the whole window. The archive aligns buckets
 * to the epoch, which a local hour need not be (Nepal is UTC+5:45), so each
 * step reads the bucket it falls in. The archive leaves out a bucket it
 * recorded nothing for, which stays `null` here, never zero.
 */
export const fillTimeline = (
  points: readonly ArchiveSeriesPoint[],
  window: TimelineWindow,
  bucketMs: number,
): (number | null)[] => {
  const values = new Map(points.map((point) => [point.timestamp, point.value]));
  return Array.from(
    { length: (window.end - window.start) / bucketMs + 1 },
    (_, index) => {
      const at = window.start + index * bucketMs;
      return values.get(Math.floor(at / bucketMs) * bucketMs) ?? null;
    },
  );
};

/**
 * The period's average CPU usage as a number of fully used CPU threads, or
 * `null` when it was not recorded. It is an amount of CPU time: the archive
 * does not say how many threads shared it.
 */
export const averageCpuThreads = (
  period: WorkloadPeriod,
  rule: WorkloadPeriodRule,
): number | null => {
  const { avg } = period.process_cpu_usage;
  return avg == null ? null : (avg / 100) * rule.logical_processors;
};

/** What a period mainly used: the reason it is in the list. */
export type WorkloadDriver = "cpu" | "gpu";

/**
 * A period whose CPU usage never reached the rule can only be here for its
 * GPU usage. When the CPU did reach it, the larger average decides, unless
 * only the CPU's average meets the rule: one busy thread is a few percent of a
 * many-thread CPU, so a light GPU load would outweigh the reason the period is
 * listed. The GPU average leaves out minutes without a reading, so it is spread
 * over the whole period first: one busy GPU minute does not outweigh an hour of
 * CPU work.
 */
export const workloadDriver = (
  period: WorkloadPeriod,
  rule: WorkloadPeriodRule,
): WorkloadDriver => {
  const cpu = period.process_cpu_usage;
  if ((cpu.max ?? 0) < rule.cpu_percent) {
    return "gpu";
  }
  const gpu = period.process_gpu_usage;
  const gpuOverPeriod =
    ((gpu.avg ?? 0) * gpu.recorded_minutes) / period.high_load_minutes;
  const cpuAverage = cpu.avg ?? 0;
  if (
    cpuAverage >= rule.cpu_percent &&
    gpuOverPeriod < (rule.gpu_percent ?? 0)
  ) {
    return "cpu";
  }
  return gpuOverPeriod > cpuAverage ? "gpu" : "cpu";
};
