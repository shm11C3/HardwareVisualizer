import {
  type ArchivedValueUnit,
  archivedUnitSymbol,
  displayArchivedValue,
} from "@/features/hardware/insights/model/snapshotAxis";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";
import type {
  WorkloadMetricSummary_Serialize as WorkloadMetricSummary,
  WorkloadPeriod_Serialize as WorkloadPeriod,
} from "@/rspc/bindings";

/**
 * The archived readings of the machine that can stand beside an application's
 * own usage. The GPU ones read the selected GPU.
 */
export const machineMetrics = [
  "cpuTemperature",
  "gpuTemperature",
  "cpuUsage",
  "gpuUsage",
  "memoryUsage",
  "gpuDedicatedMemory",
  "cpuPower",
  "gpuPower",
  "packagePower",
  "anePower",
] as const;

export type MachineMetric = (typeof machineMetrics)[number];

/**
 * A reading of a Workload Period: the machine's, or the period's own name
 * summed over its archived processes.
 */
export type WorkloadMetric =
  "processCpuUsage" | "processGpuUsage" | MachineMetric;

export type WorkloadStat = "max" | "avg";

/** What the list is ordered by, always newest or largest first. */
export type WorkloadSort =
  | { kind: "latest" }
  | { kind: "minutes" }
  | { kind: "metric"; metric: WorkloadMetric; stat: WorkloadStat };

export const defaultWorkloadSort: WorkloadSort = { kind: "latest" };

export const isSameWorkloadSort = (
  a: WorkloadSort,
  b: WorkloadSort,
): boolean =>
  a.kind === "metric" && b.kind === "metric"
    ? a.metric === b.metric && a.stat === b.stat
    : a.kind === b.kind;

const metricUnits: Record<WorkloadMetric, ArchivedValueUnit> = {
  processCpuUsage: "percent",
  processGpuUsage: "percent",
  cpuUsage: "percent",
  memoryUsage: "percent",
  cpuTemperature: "temperature",
  cpuPower: "watt",
  gpuPower: "watt",
  anePower: "watt",
  packagePower: "watt",
  gpuUsage: "percent",
  gpuTemperature: "temperature",
  gpuDedicatedMemory: "gigabyte",
};

export const workloadMetricUnit = (metric: WorkloadMetric): ArchivedValueUnit =>
  metricUnits[metric];

/** Whether the metric reads the selected GPU. */
export const isGpuWorkloadMetric = (metric: WorkloadMetric): boolean =>
  metric === "gpuUsage" ||
  metric === "gpuTemperature" ||
  metric === "gpuDedicatedMemory";

const notRecorded: WorkloadMetricSummary = {
  avg: null,
  max: null,
  recorded_minutes: 0,
};

/**
 * One period's summary for `metric`. A GPU metric reads `gpuName`; with no
 * such GPU in the period it is not recorded.
 */
export const workloadMetricSummary = (
  period: WorkloadPeriod,
  metric: WorkloadMetric,
  gpuName: string | null,
): WorkloadMetricSummary => {
  const gpu = period.gpus.find((candidate) => candidate.gpu_name === gpuName);
  switch (metric) {
    case "processCpuUsage":
      return period.process_cpu_usage;
    case "processGpuUsage":
      return period.process_gpu_usage;
    case "cpuUsage":
      return period.system.cpu_usage;
    case "memoryUsage":
      return period.system.memory_usage;
    case "cpuTemperature":
      return period.system.cpu_temperature;
    case "cpuPower":
      return period.system.cpu_power;
    case "gpuPower":
      return period.system.gpu_power;
    case "anePower":
      return period.system.ane_power;
    case "packagePower":
      return period.system.package_power;
    case "gpuUsage":
      return gpu?.usage ?? notRecorded;
    case "gpuTemperature":
      return gpu?.temperature ?? notRecorded;
    case "gpuDedicatedMemory":
      return gpu?.dedicated_memory ?? notRecorded;
  }
};

const SHORT_PERIOD_MS = 5 * 60 * 1000;

/**
 * The range Insight Snapshot opens for a period: the period itself, or, when it
 * is under five minutes, five more on each side. The archive holds one reading
 * a minute, so a benchmark that ran for one has no curve to read by itself.
 */
export const snapshotRange = ({
  start,
  end,
}: Pick<WorkloadPeriod, "start" | "end">): SnapshotPeriod => {
  const from = Date.parse(start);
  const to = Date.parse(end);
  return to - from >= SHORT_PERIOD_MS
    ? { start, end }
    : {
        start: new Date(from - SHORT_PERIOD_MS).toISOString(),
        end: new Date(to + SHORT_PERIOD_MS).toISOString(),
      };
};

/** Largest first, with a value that was not recorded last, never as zero. */
const largestFirst = (left: number | null, right: number | null): number => {
  if (left == null || right == null) {
    return (left == null ? 1 : 0) - (right == null ? 1 : 0);
  }
  return right - left;
};

/**
 * The highest peak of `metric` over `periods`, and its average weighted by the
 * minutes each period's average covered (`recorded_minutes`), so a period that
 * recorded the metric for a few minutes counts for those minutes only. A
 * period that did not record the metric is left out.
 */
export const summarizeWorkloadMetric = (
  periods: readonly WorkloadPeriod[],
  metric: WorkloadMetric,
  gpuName: string | null,
): Record<WorkloadStat, number | null> => {
  let max: number | null = null;
  let weighted = 0;
  let weight = 0;
  for (const period of periods) {
    const summary = workloadMetricSummary(period, metric, gpuName);
    if (summary.max != null) {
      max = max == null ? summary.max : Math.max(max, summary.max);
    }
    if (summary.avg != null) {
      weighted += summary.avg * summary.recorded_minutes;
      weight += summary.recorded_minutes;
    }
  }
  return { max, avg: weight > 0 ? weighted / weight : null };
};

/** The high-load minutes `periods` hold together. */
export const totalHighLoadMinutes = (
  periods: readonly WorkloadPeriod[],
): number =>
  periods.reduce((total, period) => total + period.high_load_minutes, 0);

/** When the latest of `periods` ended, in epoch milliseconds. */
export const latestEnd = (periods: readonly WorkloadPeriod[]): number =>
  Math.max(...periods.map((period) => new Date(period.end).getTime()));

const sortValue = (
  periods: readonly WorkloadPeriod[],
  sort: WorkloadSort,
  gpuName: string | null,
): number | null => {
  switch (sort.kind) {
    case "latest":
      return latestEnd(periods);
    case "minutes":
      return totalHighLoadMinutes(periods);
    case "metric":
      return summarizeWorkloadMetric(periods, sort.metric, gpuName)[sort.stat];
  }
};

/** One application's Workload Periods in the range, in the list's order. */
export type WorkloadApplication = {
  processName: string;
  genericRuntime: boolean;
  periods: WorkloadPeriod[];
};

/**
 * The periods grouped by process name. Applications, and the periods inside
 * each, are in `sort` order, with one that did not record the metric last.
 */
export const groupWorkloadApplications = (
  periods: readonly WorkloadPeriod[],
  sort: WorkloadSort,
  gpuName: string | null,
): WorkloadApplication[] => {
  const byName = new Map<string, WorkloadPeriod[]>();
  for (const period of periods) {
    const group = byName.get(period.process_name) ?? [];
    group.push(period);
    byName.set(period.process_name, group);
  }

  return [...byName.entries()]
    .map(([processName, group]) => ({
      processName,
      genericRuntime: group.some((period) => period.generic_runtime),
      periods: group.sort((a, b) =>
        largestFirst(
          sortValue([a], sort, gpuName),
          sortValue([b], sort, gpuName),
        ),
      ),
    }))
    .sort((a, b) =>
      largestFirst(
        sortValue(a.periods, sort, gpuName),
        sortValue(b.periods, sort, gpuName),
      ),
    );
};

/** Every archived GPU name the periods carry, in name order. */
export const workloadGpuNames = (
  periods: readonly WorkloadPeriod[],
): string[] =>
  [
    ...new Set(periods.flatMap((period) => period.gpus.map((g) => g.gpu_name))),
  ].sort();

/**
 * The GPU to show when the user has not chosen one, or chose one these
 * periods do not carry: the one with the most use over the periods' minutes.
 */
export const resolveWorkloadGpuName = (
  periods: readonly WorkloadPeriod[],
  chosen: string | null,
): string | null => {
  const names = workloadGpuNames(periods);
  if (chosen != null && names.includes(chosen)) {
    return chosen;
  }
  let best: { name: string; use: number } | null = null;
  for (const name of names) {
    const use = periods.reduce((total, period) => {
      const usage = period.gpus.find((g) => g.gpu_name === name)?.usage.avg;
      return total + (usage ?? 0) * period.high_load_minutes;
    }, 0);
    if (best == null || use > best.use) {
      best = { name, use };
    }
  }
  return best?.name ?? null;
};

/**
 * A metric value as the list prints it, in the unit the settings ask for, or
 * `null` when the period did not record it.
 */
export const formatWorkloadValue = (
  metric: WorkloadMetric,
  value: number | null,
  temperatureUnit: "C" | "F",
): string | null => {
  if (value == null) {
    return null;
  }
  const unit = workloadMetricUnit(metric);
  const shown = displayArchivedValue(unit, value, temperatureUnit);
  return `${shown.toFixed(1)} ${archivedUnitSymbol(unit, temperatureUnit)}`;
};
