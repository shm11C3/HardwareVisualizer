import type { ProcessStat } from "@/features/hardware/insights/types/processStats";
import type { ProcessStatRecord } from "@/rspc/bindings";

/** The archive stores 0 for a running time it could not read. */
export const toProcessStat = (record: ProcessStatRecord): ProcessStat => ({
  ...record,
  total_execution_sec: record.total_execution_sec || null,
});
