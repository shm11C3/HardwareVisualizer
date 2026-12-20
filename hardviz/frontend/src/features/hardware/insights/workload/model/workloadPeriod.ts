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
    if (left == null || right == null) {
      return (left == null ? 1 : 0) - (right == null ? 1 : 0);
    }
    return right - left;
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
