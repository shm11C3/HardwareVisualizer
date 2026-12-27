import { useCallback, useEffect, useRef, useState } from "react";
import { chartConfig } from "@/consts/chart";
import type { WorkloadRange } from "@/features/hardware/insights/workload/model/workloadRange";
import {
  commands,
  type WorkloadPeriods_Serialize as WorkloadPeriods,
} from "@/rspc/bindings";
import { isError } from "@/types/result";

export type WorkloadPeriodsRead =
  | { status: "loading" }
  | { status: "ready"; periods: WorkloadPeriods }
  | { status: "failed" };

/**
 * The Workload Periods of the last `range` minutes, ending at the newest
 * complete archive minute as the other Insights reads do. A failed read is
 * its own state, never an empty list.
 */
export const useWorkloadPeriods = (range: WorkloadRange) => {
  const [read, setRead] = useState<WorkloadPeriodsRead>({ status: "loading" });
  const requestIdRef = useRef(0);

  const load = useCallback(async () => {
    const requestId = requestIdRef.current + 1;
    requestIdRef.current = requestId;
    setRead({ status: "loading" });

    const end = new Date(Date.now() - chartConfig.archiveUpdateIntervalMilSec);
    const start = new Date(end.getTime() - range * 60 * 1000);
    try {
      const result = await commands.getWorkloadPeriods(
        start.toISOString(),
        end.toISOString(),
      );
      if (isError(result)) {
        throw new Error(`Failed to fetch workload periods: ${result.error}`);
      }
      if (requestIdRef.current === requestId) {
        setRead({ status: "ready", periods: result.data });
      }
    } catch (error) {
      console.error(error);
      if (requestIdRef.current === requestId) {
        setRead({ status: "failed" });
      }
    }
  }, [range]);

  useEffect(() => {
    void load();
    return () => {
      requestIdRef.current += 1;
    };
  }, [load]);

  const retry = useCallback(() => {
    void load();
  }, [load]);

  return { read, retry };
};
