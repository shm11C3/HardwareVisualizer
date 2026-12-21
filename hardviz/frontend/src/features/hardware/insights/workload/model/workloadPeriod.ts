import {
  type ArchivedValueUnit,
  archivedUnitSymbol,
  displayArchivedValue,
} from "@/features/hardware/insights/model/snapshotAxis";
import type { WorkloadMetricSummary, WorkloadPeriod } from "@/rspc/bindings";

/**
 * A reading a Workload Period can be compared on. The process ones are the
 * period's own name, summed over its archived processes; the machine-wide
 * ones come from the hardware archive; the GPU ones read the selected GPU.
 */
export const workloadMetrics = [
  "processCpuUsage",
  "processGpuUsage",
  "cpuUsage",
  "memoryUsage",
  "cpuTemperature",
  "cpuPower",
  "gpuPower",
  "anePower",
  "packagePower",
  "gpuUsage",
  "gpuTemperature",
  "gpuDedicatedMemory",
] as const;

export type WorkloadMetric = (typeof workloadMetrics)[number];

export type WorkloadStat = "max" | "avg";

/** How the list is ordered: newest first, or by one metric, largest first. */
export type WorkloadSort =
  | { kind: "start" }
  | { kind: "metric"; metric: WorkloadMetric; stat: WorkloadStat };

export const defaultWorkloadSort: WorkloadSort = { kind: "start" };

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

/** Largest first, with a value that was not recorded last, never as zero. */
const largestFirst = (left: number | null, right: number | null): number => {
  if (left == null || right == null) {
    return (left == null ? 1 : 0) - (right == null ? 1 : 0);
  }
  return right - left;
};

/**
 * The periods in `sort` order. A metric sort puts the largest value first
 * and a period that did not record the metric last, never as zero.
 */
export const sortWorkloadPeriods = (
  periods: readonly WorkloadPeriod[],
  sort: WorkloadSort,
  gpuName: string | null,
): WorkloadPeriod[] => {
  if (sort.kind === "start") {
    return [...periods].sort(
      (a, b) => new Date(b.start).getTime() - new Date(a.start).getTime(),
    );
  }
  const value = (period: WorkloadPeriod) =>
    workloadMetricSummary(period, sort.metric, gpuName)[sort.stat];
  return [...periods].sort((a, b) => {
    const left = value(a);
    const right = value(b);
    return largestFirst(left, right);
  });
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

/** One application's Workload Periods in the range, summed up. */
export type WorkloadApplication = {
  processName: string;
  genericRuntime: boolean;
  periodCount: number;
  highLoadMinutes: number;
  /** The latest end among its periods, for the newest-first order. */
  lastEnd: string;
  /** The highest peak of the metric across its periods. */
  max: number | null;
  /**
   * The metric's average over its periods, each weighted by the minutes its
   * average covered (`recorded_minutes`), so a period that recorded the
   * metric for a few minutes counts for those minutes only. Periods that did
   * not record the metric are left out.
   */
  avg: number | null;
};

/**
 * The periods grouped by process name, in `sort` order: newest activity
 * first, or by the metric's peak or average, largest first, with an
 * application that never recorded the metric last.
 */
export const compareWorkloadApplications = (
  periods: readonly WorkloadPeriod[],
  metric: WorkloadMetric,
  sort: WorkloadSort,
  gpuName: string | null,
): WorkloadApplication[] => {
  const byName = new Map<string, WorkloadPeriod[]>();
  for (const period of periods) {
    const group = byName.get(period.process_name) ?? [];
    group.push(period);
    byName.set(period.process_name, group);
  }

  const applications = [...byName.entries()].map(
    ([processName, group]): WorkloadApplication => {
      let max: number | null = null;
      let weighted = 0;
      let weight = 0;
      for (const period of group) {
        const summary = workloadMetricSummary(period, metric, gpuName);
        if (summary.max != null) {
          max = max == null ? summary.max : Math.max(max, summary.max);
        }
        if (summary.avg != null) {
          weighted += summary.avg * summary.recorded_minutes;
          weight += summary.recorded_minutes;
        }
      }
      return {
        processName,
        genericRuntime: group.some((period) => period.generic_runtime),
        periodCount: group.length,
        highLoadMinutes: group.reduce(
          (total, period) => total + period.high_load_minutes,
          0,
        ),
        lastEnd: group.reduce(
          (latest, period) =>
            new Date(period.end) > new Date(latest) ? period.end : latest,
          group[0].end,
        ),
        max,
        avg: weight > 0 ? weighted / weight : null,
      };
    },
  );

  if (sort.kind === "start") {
    return applications.sort(
      (a, b) => new Date(b.lastEnd).getTime() - new Date(a.lastEnd).getTime(),
    );
  }
  return applications.sort((a, b) => {
    const left = a[sort.stat];
    const right = b[sort.stat];
    return largestFirst(left, right);
  });
};
