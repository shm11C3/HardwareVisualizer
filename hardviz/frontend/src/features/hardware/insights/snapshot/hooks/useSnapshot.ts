import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useHardwareInfoAtom } from "@/features/hardware/hooks/useHardwareInfoAtom";
import { useSnapshotPeriodRequest } from "@/features/hardware/insights/hooks/useSnapshotPeriodRequest";
import {
  defaultSnapshotAxis,
  displaySnapshotValue,
  type SnapshotAxis,
} from "@/features/hardware/insights/model/snapshotAxis";
import {
  getArchivedRecord,
  getProcessStatsInPeriod,
} from "@/features/hardware/insights/snapshot/hooks/snapshotReads";
import type {
  SnapshotPeriod,
  UsageRange,
} from "@/features/hardware/insights/snapshot/types/snapshotType";
import type { ProcessStat } from "@/features/hardware/insights/types/processStats";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import type { ArchiveSeriesPoint_Serialize as ArchiveSeriesPoint } from "@/rspc/bindings";

export const useSnapshot = () => {
  const { hardwareInfo } = useHardwareInfoAtom();
  const { settings } = useSettingsAtom();

  // Calculate total memory in MB
  const totalMemoryMB = useMemo(() => {
    const memorySize = hardwareInfo.memory?.size;
    if (!memorySize) return 32768; // Default 32GB

    const [total, unit] = memorySize.split(" ");
    const totalNum = Number.parseFloat(total);

    if (unit === "GB") {
      return Math.ceil(totalNum * 1024); // Convert GB to MB
    }
    if (unit === "MB") {
      return Math.ceil(totalNum);
    }

    return 32768; // Default 32GB
  }, [hardwareInfo.memory]);

  // Another tab (a Workload Period) can ask for the period to show. It is
  // taken once: on mount through the initial state, or, while Snapshot is
  // already mounted, by the effect below.
  const { request, clearRequest } = useSnapshotPeriodRequest();
  const [period, setPeriod] = useState<SnapshotPeriod>(
    () =>
      request ?? {
        start: new Date(Date.now() - 24 * 60 * 60 * 1000).toISOString(),
        end: new Date().toISOString(),
      },
  );
  useEffect(() => {
    if (request != null) {
      setPeriod(request);
      clearRequest();
    }
  }, [request, clearRequest]);
  const [cpuRange, setCpuRange] = useState<UsageRange>({
    type: "cpu",
    value: [0, 100],
  });
  const [axis, setAxis] = useState<SnapshotAxis>(defaultSnapshotAxis);
  // The points keep the axis they were read for, so a chart never converts
  // one axis's points in another axis's unit while the next read is pending.
  const [archived, setArchived] = useState<{
    axis: SnapshotAxis;
    points: ArchiveSeriesPoint[];
  }>({ axis: defaultSnapshotAxis, points: [] });
  const [processData, setProcessData] = useState<ProcessStat[]>([]);
  const [hasError, setHasError] = useState(false);
  const [memoryMaxOption, setMemoryMaxOption] = useState<
    "128MB" | "256MB" | "512MB" | "1GB" | "2GB" | "8GB" | "device"
  >("device");

  // Actual memory max based on selected option
  const selectedMemoryMaxMB = useMemo(() => {
    switch (memoryMaxOption) {
      case "128MB":
        return 128;
      case "256MB":
        return 256;
      case "512MB":
        return 512;
      case "1GB":
        return 1024;
      case "2GB":
        return 2048;
      case "8GB":
        return 8192;
      default:
        return totalMemoryMB; // Device total memory
    }
  }, [memoryMaxOption, totalMemoryMB]);

  const [memoryRange, setMemoryRange] = useState<UsageRange>({
    type: "memory",
    value: [0, selectedMemoryMaxMB],
  });

  // The range max follows the selected max (a user choice, or the device total
  // arriving later) but stays user-adjustable in between, so it is state rather
  // than derived. Adjusting it during render avoids an extra effect pass.
  const [syncedMemoryMaxMB, setSyncedMemoryMaxMB] =
    useState(selectedMemoryMaxMB);
  if (syncedMemoryMaxMB !== selectedMemoryMaxMB) {
    setSyncedMemoryMaxMB(selectedMemoryMaxMB);
    setMemoryRange({
      ...memoryRange,
      value: [memoryRange.value[0], selectedMemoryMaxMB],
    });
  }

  /** Maximum number of data points to display in the chart. */
  const BUCKET_COUNT = 100;

  const step = useMemo(() => {
    const startTime = new Date(period.start).getTime();
    const endTime = new Date(period.end).getTime();
    const diff = endTime - startTime;

    return Math.ceil(Math.max(diff / BUCKET_COUNT, 60000));
  }, [period]);

  const requestIdRef = useRef(0);

  const load = useCallback(async () => {
    // A superseded read (new period/data type, retry, unmount) must not flip
    // the state of the read that replaced it.
    const requestId = requestIdRef.current + 1;
    requestIdRef.current = requestId;

    const startDate = new Date(period.start);
    const endDate = new Date(period.end);

    try {
      const archivedResult = await getArchivedRecord(
        axis,
        startDate,
        endDate,
        step,
      );
      // Get process data
      const processResult = await getProcessStatsInPeriod(startDate, endDate);
      if (requestIdRef.current !== requestId) {
        return;
      }
      setArchived({ axis, points: archivedResult });
      setProcessData(processResult);
      setHasError(false);
    } catch (err) {
      console.error(err);
      if (requestIdRef.current === requestId) {
        setArchived({ axis, points: [] });
        setProcessData([]);
        setHasError(true);
      }
    }
  }, [period, axis, step]);

  useEffect(() => {
    void load();

    return () => {
      requestIdRef.current += 1;
    };
  }, [load]);

  const retry = useCallback(() => {
    void load();
  }, [load]);

  const dateFormatter = useMemo(() => {
    const periodMinutes =
      (new Date(period.end).getTime() - new Date(period.start).getTime()) /
      (1000 * 60);

    // Define display options (same conditions as useInsightChart)
    const dateTimeFormatOptions: Intl.DateTimeFormatOptions = (() => {
      const options: Intl.DateTimeFormatOptions = {};

      // Show year if 1440 minutes or more
      if (periodMinutes >= 1440) {
        options.year = "numeric";
      }
      // Show month and day if 180 minutes or more
      if (periodMinutes >= 180) {
        options.month = "numeric";
        options.day = "2-digit";
      }
      // Show time (hours and minutes) if less than 10080 minutes
      if (periodMinutes < 10080) {
        options.hour = "2-digit";
        options.minute = "2-digit";
      }
      return options;
    })();

    // Create and cache Intl.DateTimeFormat instance
    return new Intl.DateTimeFormat(undefined, dateTimeFormatOptions);
  }, [period]);

  // Range filtering for process data
  const filteredProcessData = useMemo(() => {
    if (!processData || !Array.isArray(processData)) {
      return [];
    }
    return processData.filter((process) => {
      const cpuUsage = process.avg_cpu_usage || 0;
      const memoryUsageKB = process.avg_memory_usage || 0;
      const memoryUsageMB = memoryUsageKB / 1024; // Convert KB to MB

      // CPU usage range check (percentage)
      const cpuInRange =
        cpuUsage >= cpuRange.value[0] && cpuUsage <= cpuRange.value[1];

      // Memory usage range check (MB)
      // memoryRange.value[0] and value[1] represent range in MB
      const memoryInRange =
        memoryUsageMB >= memoryRange.value[0] &&
        memoryUsageMB <= memoryRange.value[1];

      return cpuInRange && memoryInRange;
    });
  }, [processData, cpuRange, memoryRange]);

  const { filledLabels, filledChartData } = useMemo(() => {
    const startAt = new Date(period.start);
    const endAt = new Date(period.end);

    // Return empty data if start time is after end time
    if (startAt.getTime() >= endAt.getTime()) {
      return { filledLabels: [], filledChartData: [] };
    }

    return {
      filledLabels: archived.points.map((point) =>
        dateFormatter.format(new Date(point.timestamp)),
      ),
      filledChartData: archived.points.map((point) =>
        point.value == null
          ? null
          : Math.round(
              displaySnapshotValue(
                archived.axis,
                point.value,
                settings.temperatureUnit,
              ) * 100,
            ) / 100,
      ),
    };
  }, [archived, period, dateFormatter, settings.temperatureUnit]);

  return {
    period,
    setPeriod,
    cpuRange,
    setCpuRange,
    memoryRange,
    setMemoryRange,
    axis,
    setAxis,
    // The axis the chart data was read for, which trails `axis` while a read
    // is pending.
    chartAxis: archived.axis,
    filledLabels,
    filledChartData,
    processData,
    filteredProcessData,
    totalMemoryMB,
    memoryMaxOption,
    setMemoryMaxOption,
    selectedMemoryMaxMB,
    hasError,
    retry,
  };
};
