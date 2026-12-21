import type { archivePeriods } from "@/features/hardware/consts/chart";

/**
 * The ranges the Workload Periods tab offers, in minutes: one day to thirty
 * days. A period needs several minutes of sustained load, so shorter ranges
 * would rarely hold one, and every read scans the process archive of the
 * whole range, so it stops where Process Insight does.
 */
export const workloadRanges = [
  1440, 10080, 20160, 43200,
] as const satisfies readonly (typeof archivePeriods)[number][];

export type WorkloadRange = (typeof workloadRanges)[number];

export const defaultWorkloadRange: WorkloadRange = 10080;
