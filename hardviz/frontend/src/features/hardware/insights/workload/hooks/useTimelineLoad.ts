import { useEffect, useState } from "react";
import type { SnapshotAxis } from "@/features/hardware/insights/model/snapshotAxis";
import { getArchivedRecord } from "@/features/hardware/insights/snapshot/hooks/snapshotReads";
import {
  fillTimeline,
  timelineBucketMs,
} from "@/features/hardware/insights/workload/model/activityDay";

/** One lane's values, or `null` when it has none to show. */
type TimelineLane = (number | null)[] | null;

export type TimelineLoad = { cpu: TimelineLane; gpu: TimelineLane };

/**
 * The machine's CPU and GPU usage between `start` and `end`, behind the
 * applications' bars. They are secondary lanes: a failed read is logged and
 * leaves out its own lane only.
 */
export const useTimelineLoad = (
  start: number,
  end: number,
  gpuName: string | null,
): TimelineLoad => {
  const [load, setLoad] = useState<TimelineLoad>({ cpu: null, gpu: null });

  useEffect(() => {
    let current = true;
    const window = { start, end };
    const bucketMs = timelineBucketMs(window);
    const read = async (axis: SnapshotAxis): Promise<TimelineLane> => {
      try {
        const points = await getArchivedRecord(
          axis,
          new Date(start),
          new Date(end),
          bucketMs,
        );
        return fillTimeline(points, window, bucketMs);
      } catch (error) {
        console.error("Failed to read an activity timeline lane", error);
        return null;
      }
    };

    void Promise.all([
      read({ kind: "system", hardwareType: "cpu" }),
      gpuName == null
        ? null
        : read({ kind: "gpu", gpuName, dataType: "usage" }),
    ]).then(([cpu, gpu]) => {
      if (current) {
        setLoad({ cpu, gpu });
      }
    });
    return () => {
      current = false;
    };
  }, [start, end, gpuName]);

  return load;
};
