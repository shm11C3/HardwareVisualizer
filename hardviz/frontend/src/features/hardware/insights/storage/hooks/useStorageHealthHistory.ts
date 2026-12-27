import { useCallback, useEffect, useState } from "react";
import { periodRange } from "@/features/hardware/insights/storage/model/storageHistory";
import {
  commands,
  type StorageHealthDeviceHistory_Serialize as StorageHealthDeviceHistory,
} from "@/rspc/bindings";
import { isError } from "@/types/result";

export type StorageHealthHistoryState =
  | { status: "loading" }
  | { status: "failed" }
  | {
      status: "loaded";
      histories: StorageHealthDeviceHistory[];
      /** The local dates the read covered, from the day it was requested. */
      since: string;
      until: string;
    };

/**
 * Storage Insight's one read: every device's daily records for the period.
 * A failed read is its own state, never an empty history (DP-02).
 */
export const useStorageHealthHistory = (periodDays: number) => {
  const [state, setState] = useState<StorageHealthHistoryState>({
    status: "loading",
  });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    // `attempt` re-runs the read on retry.
    void attempt;
    let cancelled = false;
    setState({ status: "loading" });
    const range = periodRange(periodDays);
    commands.getStorageHealthHistory(periodDays).then((result) => {
      if (cancelled) return;
      if (isError(result)) {
        console.error("Failed to fetch storage health history", result.error);
        setState({ status: "failed" });
        return;
      }
      setState({ status: "loaded", histories: result.data, ...range });
    });
    return () => {
      cancelled = true;
    };
  }, [periodDays, attempt]);

  const retry = useCallback(() => setAttempt((value) => value + 1), []);

  return { state, retry };
};
