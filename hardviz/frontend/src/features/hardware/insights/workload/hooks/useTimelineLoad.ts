import { useEffect, useState } from "react";
import { getArchivedRecord } from "@/features/hardware/insights/snapshot/hooks/snapshotReads";
import {
  fillTimeline,
  timelineBucketMs,
} from "@/features/hardware/insights/workload/model/activityDay";

export type TimelineLoad = {
  cpu: (number | null)[];
  /** `null` when the periods carry no GPU. */
  gpu: (number | null)[] | null;
};

/**
 * The machine's CPU and GPU usage between `start` and `end`, behind the
 * applications' bars. They are secondary lanes: a failed read is logged and
 * leaves them out, and the bars stay.
 */
export const useTimelineLoad = (
  start: number,
  end: number,
  gpuName: string | null,
): TimelineLoad | null => {
  const [load, setLoad] = useState<TimelineLoad | null>(null);

  useEffect(() => {
    let current = true;
    const window = { start, end };
    const bucketMs = timelineBucketMs(window);
    const read = async (axis: Parameters<typeof getArchivedRecord>[0]) =>
      fillTimeline(
        await getArchivedRecord(axis, new Date(start), new Date(end), bucketMs),
        window,
        bucketMs,
      );

    Promise.all([
      read({ kind: "system", hardwareType: "cpu" }),
      gpuName == null
        ? null
        : read({ kind: "gpu", gpuName, dataType: "usage" }),
    ])
      .then(([cpu, gpu]) => {
        if (current) {
          setLoad({ cpu, gpu });
        }
      })
      .catch((error) => {
        console.error("Failed to read the activity timeline load", error);
        if (current) {
          setLoad(null);
        }
      });
    return () => {
      current = false;
    };
  }, [start, end, gpuName]);

  return load;
};
