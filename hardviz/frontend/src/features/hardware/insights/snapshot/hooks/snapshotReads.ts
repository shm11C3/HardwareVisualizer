import { toProcessStat } from "@/features/hardware/insights/model/processStat";
import type { SnapshotAxis } from "@/features/hardware/insights/model/snapshotAxis";
import type { ProcessStat } from "@/features/hardware/insights/types/processStats";
import {
  type ArchiveSeriesPoint_Serialize as ArchiveSeriesPoint,
  commands,
} from "@/rspc/bindings";
import { isError } from "@/types/result";

/** Each bucket's average of the archived minutes on `axis`. */
export const getArchivedRecord = async (
  axis: SnapshotAxis,
  start: Date,
  end: Date,
  bucketWidthMs: number,
): Promise<ArchiveSeriesPoint[]> => {
  const result =
    axis.kind === "system"
      ? await commands.getDataArchiveSeries(
          axis.hardwareType,
          "avg",
          start.toISOString(),
          end.toISOString(),
          bucketWidthMs,
          "start",
        )
      : await commands.getGpuArchiveSeries(
          axis.dataType,
          "avg",
          axis.gpuName,
          start.toISOString(),
          end.toISOString(),
          bucketWidthMs,
          "start",
        );
  if (isError(result)) {
    throw new Error(
      `Failed to fetch archived hardware series: ${result.error}`,
    );
  }

  return result.data;
};

export const getProcessStatsInPeriod = async (
  start: Date,
  end: Date,
): Promise<ProcessStat[]> => {
  const result = await commands.getProcessStatsInPeriod(
    start.toISOString(),
    end.toISOString(),
  );
  if (isError(result)) {
    throw new Error(`Failed to fetch process stats in period: ${result.error}`);
  }

  return result.data.map(toProcessStat);
};
