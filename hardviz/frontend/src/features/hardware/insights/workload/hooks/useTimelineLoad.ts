import { useEffect, useMemo, useState } from "react";
import type { SnapshotAxis } from "@/features/hardware/insights/model/snapshotAxis";
import { getArchivedRecord } from "@/features/hardware/insights/snapshot/hooks/snapshotReads";
import {
  fillTimeline,
  timelineBucketMs,
} from "@/features/hardware/insights/workload/model/activityDay";

/** One lane's values, or `null` when it has none to show. */
type TimelineLane = (number | null)[] | null;

export type TimelineLoad = { cpu: TimelineLane; gpu: TimelineLane };

const CPU_AXIS: SnapshotAxis = { kind: "system", hardwareType: "cpu" };

/**
 * One lane's values between `start` and `end`. Values read for another axis or
 * window are never returned: they would show under the wrong GPU or time.
 */
const useTimelineLane = (
  axis: SnapshotAxis | null,
  start: number,
  end: number,
): TimelineLane => {
  const [read, setRead] = useState<{
    axis: SnapshotAxis;
    start: number;
    end: number;
    values: TimelineLane;
  } | null>(null);

  useEffect(() => {
    if (axis == null) {
      return;
    }
    let current = true;
    const window = { start, end };
    const bucketMs = timelineBucketMs(window);
    getArchivedRecord(axis, new Date(start), new Date(end), bucketMs)
      .then((points) => fillTimeline(points, window, bucketMs))
      .catch((error: unknown) => {
        console.error("Failed to read an activity timeline lane", error);
        return null;
      })
      .then((values) => {
        if (current) {
          setRead({ axis, start, end, values });
        }
      });
    return () => {
      current = false;
    };
  }, [axis, start, end]);

  return read?.axis === axis && read?.start === start && read.end === end
    ? read.values
    : null;
};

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
  const gpuAxis = useMemo<SnapshotAxis | null>(
    () =>
      gpuName == null ? null : { kind: "gpu", gpuName, dataType: "usage" },
    [gpuName],
  );
  return {
    cpu: useTimelineLane(CPU_AXIS, start, end),
    gpu: useTimelineLane(gpuAxis, start, end),
  };
};
