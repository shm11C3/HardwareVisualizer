import { useCallback, useEffect, useState } from "react";
import { periodRange } from "@/features/hardware/insights/storage/model/storageHistory";
import {
  type CapacityChartRange,
  type CapacityVolume,
  capacityVolumes,
  sampleWindow,
} from "@/features/hardware/insights/storage/model/volumeCapacity";
import { commands } from "@/rspc/bindings";
import { isError } from "@/types/result";

export type VolumeCapacityHistoryState =
  | { status: "loading" }
  | { status: "failed" }
  | { status: "needsNativeDatabase" }
  | {
      status: "loaded";
      volumes: CapacityVolume[];
      /** The window the read covered, from the moment it was requested. */
      range: CapacityChartRange;
    };

/**
 * The capacity section's one read: every volume's used bytes over the
 * period. A failed read and a database that cannot hold capacity history
 * are their own states, never an empty history (DP-02).
 */
export const useVolumeCapacityHistory = (periodDays: number) => {
  const [state, setState] = useState<VolumeCapacityHistoryState>({
    status: "loading",
  });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    // `attempt` re-runs the read on retry.
    void attempt;
    let cancelled = false;
    setState({ status: "loading" });
    const now = new Date();
    const dates = periodRange(periodDays, now);
    const window = sampleWindow(periodDays, now.getTime());
    commands.getVolumeCapacityHistory(periodDays).then((result) => {
      if (cancelled) return;
      if (isError(result)) {
        console.error("Failed to fetch volume capacity history", result.error);
        setState({ status: "failed" });
        return;
      }
      const history = result.data;
      if (history.kind === "needsNativeDatabase") {
        setState({ status: "needsNativeDatabase" });
        return;
      }
      const range: CapacityChartRange =
        history.kind === "samples"
          ? { kind: "samples", ...window }
          : { kind: "records", ...dates };
      setState({
        status: "loaded",
        volumes: capacityVolumes(history, dates, range),
        range,
      });
    });
    return () => {
      cancelled = true;
    };
  }, [periodDays, attempt]);

  const retry = useCallback(() => setAttempt((value) => value + 1), []);

  return { state, retry };
};
