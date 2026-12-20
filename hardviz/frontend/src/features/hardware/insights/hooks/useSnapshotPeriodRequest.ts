import { useAtom, useSetAtom } from "jotai";
import { useCallback } from "react";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";
import { snapshotPeriodRequestAtom } from "@/features/hardware/store/snapshotRequest";

/** Ask Insight Snapshot to show `period` the next time it renders. */
export const useRequestSnapshotPeriod = () => {
  const setRequest = useSetAtom(snapshotPeriodRequestAtom);
  return useCallback(
    (period: SnapshotPeriod) => setRequest(period),
    [setRequest],
  );
};

/** The pending request, and a way for Snapshot to mark it taken. */
export const useSnapshotPeriodRequest = () => {
  const [request, setRequest] = useAtom(snapshotPeriodRequestAtom);
  const clearRequest = useCallback(() => setRequest(null), [setRequest]);
  return { request, clearRequest };
};
