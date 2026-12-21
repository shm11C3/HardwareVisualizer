import { useAtom, useSetAtom } from "jotai";
import { useCallback, useMemo } from "react";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";
import { snapshotPeriodRequestAtom } from "@/features/hardware/store/snapshotRequest";

/**
 * Ask Insight Snapshot to show a period the next time it renders, or withdraw
 * a request it has not taken.
 */
export const useRequestSnapshotPeriod = () => {
  const setRequest = useSetAtom(snapshotPeriodRequestAtom);
  return useMemo(
    () => ({
      request: (period: SnapshotPeriod) => setRequest(period),
      withdraw: () => setRequest(null),
    }),
    [setRequest],
  );
};

/** The pending request, and a way for Snapshot to mark it taken. */
export const useSnapshotPeriodRequest = () => {
  const [request, setRequest] = useAtom(snapshotPeriodRequestAtom);
  const clearRequest = useCallback(() => setRequest(null), [setRequest]);
  return { request, clearRequest };
};
