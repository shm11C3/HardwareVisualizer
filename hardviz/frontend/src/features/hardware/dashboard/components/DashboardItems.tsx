import { platform } from "@tauri-apps/plugin-os";
import { useAtomValue } from "jotai";
import { RefreshCw } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { tv } from "tailwind-variants";
import {
  StorageBarChart,
  type StorageBarChartData,
} from "@/components/charts/Bar";
import { DoughnutChart } from "@/components/charts/DoughnutChart";
import { InfoTable } from "@/components/InfoTable";
import { LoadFailure } from "@/components/LoadFailure";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { minOpacity } from "@/consts/style";
import {
  buildStorageHealthSummary,
  formatStorageHealthMetricValue,
  type StorageHealthDeviceViewModel,
  type StorageHealthMetric,
  type StorageHealthSummaryViewModel,
} from "@/features/hardware/dashboard/model/storageHealthSummary";
import {
  findInventoryGpu,
  findLiveGpuId,
  liveGpuSelection,
} from "@/features/hardware/gpuIdentity";
import { gpuMemorySizeLabelKey } from "@/features/hardware/gpuMemorySizeLabel";
import { useGpuAdapters } from "@/features/hardware/hooks/useGpuAdapters";
import { useHardwareInfoAtom } from "@/features/hardware/hooks/useHardwareInfoAtom";
import { useProcessInfo } from "@/features/hardware/hooks/useProcessInfo";
import { useSelectedStorageDevice } from "@/features/hardware/hooks/useSelectedStorageDevice";
import {
  gpuDedicatedMemoryKbMapAtom,
  gpuNamesAtom,
  gpuTempAtom,
  gpuUsageSourceAtom,
  graphicUsageHistoryAtom,
} from "@/features/hardware/store/gpu";
import {
  memoryDetailLoadingAtom,
  memoryDimmTemperatureAtom,
} from "@/features/hardware/store/hardwareInfo";
import {
  cpuUsageHistoryAtom,
  memoryUsageHistoryAtom,
  processorCountAtom,
} from "@/features/hardware/store/liveUsage";
import {
  cpuTempAtom,
  hasMotherboardSensorsAtom,
  motherboardFanSpeedsAtom,
  motherboardTempsAtom,
  sensorTempsAtom,
} from "@/features/hardware/store/sensors";
import type {
  FanSpeedStatus,
  NameValues,
} from "@/features/hardware/types/hardwareDataType";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import { useTauriStore } from "@/hooks/tauri/useTauriStore";
import { useWindowSize } from "@/hooks/window/useWindowSize";
import { formatBytes } from "@/lib/formatter";
import { cn } from "@/lib/utils";
import { startVisiblePolling } from "@/lib/visiblePolling";
import type {
  LiveStorageHealth_Serialize as LiveStorageHealth,
  StorageHealthRecord_Serialize as StorageHealthRecord,
  StorageInfo,
  SysInfo_Serialize as SysInfo,
} from "@/rspc/bindings";
import { commands } from "@/rspc/bindings";
import { isError } from "@/types/result";
import { MiniLineChart } from "./MiniLineChart";
import { StorageHealthStatusIcon } from "./StorageHealthStatusIcon";

/**
 * The live and static halves of each card are separate components on purpose.
 *
 * The live readings (doughnuts, current values, mini charts) re-render with
 * every 1 Hz sample; the specification tables, tooltips and buttons around
 * them do not depend on it. Keeping the two apart means a sample re-renders
 * only the readings, instead of every Radix tree and table in the card
 * (subscription granularity, #1638).
 */
export const CPUInfo = () => {
  return (
    <>
      <CpuLiveReadings />
      <CpuSpecifications />
      <CpuThermalSensors />
    </>
  );
};

const CpuLiveReadings = () => {
  const cpuUsageHistory = useAtomValue(cpuUsageHistoryAtom);
  const cpuTemp = useAtomValue(cpuTempAtom);
  const cpuTemperature = cpuTemp[0]?.value;

  return (
    <div className="flex h-[100px] justify-around xl:h-[200px]">
      <DoughnutChart
        chartValue={cpuUsageHistory[cpuUsageHistory.length - 1]}
        dataType={"usage"}
      />
      {/** Temperature is only available on supported platforms (Windows thermal zones) */}
      {cpuTemperature != null ? (
        <DoughnutChart chartValue={cpuTemperature} dataType={"temp"} />
      ) : (
        <MiniLineChart hardwareType="cpu" usage={cpuUsageHistory} />
      )}
    </div>
  );
};

const CpuSpecifications = () => {
  const { t } = useTranslation();
  const { hardwareInfo, inventoryLoadFailed, init } = useHardwareInfoAtom();
  const { processes } = useProcessInfo();
  // The count, not the per-second history it is read from.
  const processorCount = useAtomValue(processorCountAtom);

  if (hardwareInfo.cpu) {
    return (
      <InfoTable
        data={{
          [t("shared.name")]: hardwareInfo.cpu.name,
          [t("shared.vendor")]: hardwareInfo.cpu.vendor,
          [t("shared.coreCount")]: hardwareInfo.cpu.coreCount,
          [t("shared.threadCount")]: processorCount,
          [t("shared.defaultClockSpeed")]:
            `${hardwareInfo.cpu.clock} ${hardwareInfo.cpu.clockUnit}`,
          [t("shared.processCount")]: processes.length,
        }}
      />
    );
  }

  return inventoryLoadFailed ? (
    <LoadFailure
      className="h-[188px]"
      message={t("pages.dashboard.systemSpecifications.inventoryLoadFailed")}
      onRetry={() => void init()}
    />
  ) : (
    <Skeleton className="h-[188px] w-full rounded-md" />
  );
};

const CpuThermalSensors = () => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const sensorTemps = useAtomValue(sensorTempsAtom);
  const temperatureUnit = settings.temperatureUnit === "C" ? "°C" : "°F";

  if (sensorTemps.length === 0) {
    return null;
  }

  return (
    <div className="mt-2 ml-2">
      <h4 className="md:text-md text-sm font-bold">
        {t("shared.thermalSensors")}
      </h4>
      <InfoTable
        data={Object.fromEntries(
          sensorTemps.map((sensor) => [
            sensor.name,
            `${sensor.value} ${temperatureUnit}`,
          ]),
        )}
      />
    </div>
  );
};

export const GPUInfo = () => {
  const { t } = useTranslation();
  const { effectiveGpuId, selection, selectInventoryGpu } = useGpuAdapters();
  const { hardwareInfo, inventoryLoadFailed, init } = useHardwareInfoAtom();
  // Stable between samples: it changes only when an adapter appears,
  // disappears or is renamed.
  const gpuNames = useAtomValue(gpuNamesAtom);

  const gpus = hardwareInfo.gpus ?? [];
  // The live resolver owns fallback after a selected adapter is retired. The
  // stored selection remains untouched, while this surface follows the same
  // effective adapter as the readings it renders.
  //
  // Before the first live sample, an unresolved inventory id (restored from
  // an older version, or clicked here) can still resolve directly. Ambiguous
  // name joins continue to refuse identity rather than labelling one adapter
  // with another's values.
  const target =
    effectiveGpuId != null ? liveGpuSelection(effectiveGpuId) : selection;
  const targetGpu =
    target != null
      ? (findInventoryGpu(gpus, gpuNames, target) ?? null)
      : (gpus[0] ?? null);
  const hasMultipleGpus = gpus.length > 1;

  return (
    <>
      {hasMultipleGpus && targetGpu && (
        <TooltipProvider>
          <div
            role="tablist"
            aria-label={t("pages.dashboard.gpuSelector.label")}
            className="mb-3 flex justify-end gap-1"
          >
            {gpus.map((gpu, i) => {
              const isSelected = gpu.id === targetGpu.id;
              return (
                <Tooltip key={gpu.id}>
                  <TooltipTrigger asChild>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={isSelected}
                      aria-label={gpu.name}
                      onClick={() => selectInventoryGpu(gpu)}
                      className={cn(
                        "min-w-7 rounded-md border px-2 py-0.5 font-mono text-xs transition-colors focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none",
                        isSelected
                          ? "border-primary bg-primary text-primary-foreground"
                          : "border-border bg-transparent text-muted-foreground hover:bg-muted",
                      )}
                    >
                      #{i + 1}
                    </button>
                  </TooltipTrigger>
                  <TooltipContent>{gpu.name}</TooltipContent>
                </Tooltip>
              );
            })}
          </div>
        </TooltipProvider>
      )}
      <GpuLiveReadings
        targetGpuName={targetGpu?.name ?? null}
        inventoryGpuCount={gpus.length}
      />

      {hardwareInfo.gpus ? (
        hardwareInfo.gpus.map((gpu, index, arr) => (
          <div
            className={index !== 0 ? "py-3" : arr.length > 1 ? "pb-3" : ""}
            key={gpu.id}
          >
            {hasMultipleGpus && (
              <div className="mb-1 flex items-center px-4">
                <span
                  className={cn(
                    "rounded-md px-2 py-0.5 font-mono text-xs",
                    gpu.id === targetGpu?.id
                      ? "bg-primary text-primary-foreground"
                      : "bg-muted text-muted-foreground",
                  )}
                >
                  #{index + 1}
                </span>
              </div>
            )}
            {/* The live dedicated-memory figure only ever replaces a size the
                inventory could not report. Every other row is static, so only
                a row with `N/A` subscribes to it. */}
            {gpu.memorySize === "N/A" ? (
              <SharedMemoryGpuSpecifications
                gpu={gpu}
                // The name join has to be unique on BOTH sides. `findLiveGpuId`
                // only checks the live side, so two identically named
                // inventory rows would each resolve to the one reporting
                // adapter and show its usage twice (ADR 0016).
                inventoryTwin={
                  gpus.filter((entry) => entry.name === gpu.name).length > 1
                }
              />
            ) : (
              <GpuSpecifications gpu={gpu} dedicatedMemoryKb={null} />
            )}
          </div>
        ))
      ) : inventoryLoadFailed ? (
        <LoadFailure
          className="h-[188px]"
          message={t(
            "pages.dashboard.systemSpecifications.inventoryLoadFailed",
          )}
          onRetry={() => void init()}
        />
      ) : (
        <Skeleton className="h-[188px] w-full rounded-md" />
      )}
    </>
  );
};

/** The temperature that belongs to the target adapter, if it can be told. */
const findTargetTemperature = (
  temperatures: NameValues,
  targetGpuName: string | null,
  inventoryGpuCount: number,
) => {
  if (targetGpuName == null || temperatures.length === 0) return undefined;
  // Prefer an exact name match for the currently selected GPU.
  const matched = temperatures.find((x) => x.name === targetGpuName);
  if (matched) return matched.value;
  // If there is exactly one GPU and one metric entry, allow a safe fallback.
  if (inventoryGpuCount === 1 && temperatures.length === 1) {
    return temperatures[0]?.value;
  }
  // Otherwise, avoid showing potentially incorrect metrics.
  return undefined;
};

/**
 * The GPU card's live half: the usage and temperature doughnuts and the usage
 * source badge. Takes the target adapter as plain props so nothing static
 * above it has to follow the sample rate.
 */
const GpuLiveReadings = ({
  targetGpuName,
  inventoryGpuCount,
}: {
  targetGpuName: string | null;
  inventoryGpuCount: number;
}) => {
  const graphicUsageHistory = useAtomValue(graphicUsageHistoryAtom);
  const gpuTemp = useAtomValue(gpuTempAtom);
  const gpuUsageSource = useAtomValue(gpuUsageSourceAtom);
  const { isBreak } = useWindowSize();
  const [showGpuUsageSource] = useTauriStore("showGpuUsageSource", false);

  const targetTemperature = findTargetTemperature(
    gpuTemp,
    targetGpuName,
    inventoryGpuCount,
  );

  return (
    <div className="relative" data-testid="dashboard-gpu-readings">
      <div
        className={cn(
          "flex justify-around",
          !isBreak("md") && targetTemperature
            ? "h-[150px] lg:h-[100px] xl:h-[200px]"
            : "h-[100px] xl:h-[200px]",
        )}
      >
        <DoughnutChart
          chartValue={graphicUsageHistory[graphicUsageHistory.length - 1]}
          dataType={"usage"}
        />
        {targetTemperature && (
          <DoughnutChart
            chartValue={targetTemperature}
            dataType={"temp"}
            className={!isBreak("md") ? "mt-12" : ""}
          />
        )}
      </div>
      {showGpuUsageSource && gpuUsageSource && (
        <span className="absolute top-0 right-0 rounded-sm bg-muted/80 px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground">
          {gpuUsageSource}
        </span>
      )}
    </div>
  );
};

type InventoryGpu = NonNullable<SysInfo["gpus"]>[number];

/** One inventory adapter's specification table. Static unless `dedicatedMemoryKb` moves. */
const GpuSpecifications = ({
  gpu,
  dedicatedMemoryKb,
}: {
  gpu: InventoryGpu;
  dedicatedMemoryKb: number | null;
}) => {
  const { t } = useTranslation();
  const os = useMemo(() => platform(), []);

  const hasMemorySize = gpu.memorySize !== "N/A";
  const hasMemoryUsage = dedicatedMemoryKb != null;
  const formattedMemoryUsage = hasMemoryUsage
    ? (() => {
        const [value, unit] = formatBytes(dedicatedMemoryKb * 1024);
        return `${value} ${unit}`;
      })()
    : null;
  const memorySizeDisplay = hasMemorySize
    ? gpu.memorySize
    : hasMemoryUsage
      ? (formattedMemoryUsage ?? "N/A")
      : "N/A";
  const memorySizeLabel = hasMemorySize
    ? t(gpuMemorySizeLabelKey(os))
    : hasMemoryUsage
      ? t("shared.memorySizeSharedUsage")
      : t("shared.memorySize");

  const showCoreCount = gpu.memorySizeDedicated === "N/A" && os === "macos";
  const dedicatedMemoryDisplay = showCoreCount
    ? (gpu.coreCount ?? "N/A")
    : gpu.memorySizeDedicated;
  const dedicatedMemoryLabel = showCoreCount
    ? t("shared.coreCount")
    : t("shared.memorySizeDedicated");

  return (
    <InfoTable
      data={{
        [t("shared.name")]: gpu.name,
        [t("shared.vendor")]: gpu.vendorName,
        [memorySizeLabel]: memorySizeDisplay,
        [dedicatedMemoryLabel]: dedicatedMemoryDisplay,
      }}
    />
  );
};

/**
 * The specification table of an adapter whose memory size the inventory could
 * not report, which shows the live dedicated-memory usage instead. The only
 * part of the GPU card's specifications that follows the sample rate.
 */
const SharedMemoryGpuSpecifications = ({
  gpu,
  inventoryTwin,
}: {
  gpu: InventoryGpu;
  inventoryTwin: boolean;
}) => {
  const gpuNames = useAtomValue(gpuNamesAtom);
  const gpuDedicatedMemoryKbMap = useAtomValue(gpuDedicatedMemoryKbMapAtom);

  // gpu.id is an inventory id; the map is keyed by live ids. The branded
  // types surfaced this: the old direct index could never match, so this row
  // always showed the total without usage.
  const liveId = findLiveGpuId(gpu, gpuNames);
  const dedicatedMemoryKb = inventoryTwin
    ? null
    : liveId != null
      ? (gpuDedicatedMemoryKbMap[liveId] ?? null)
      : null;

  return <GpuSpecifications gpu={gpu} dedicatedMemoryKb={dedicatedMemoryKb} />;
};

export const MemoryInfo = () => {
  return (
    <>
      <MemoryLiveReadings />
      <MemorySpecifications />
    </>
  );
};

const MemoryLiveReadings = () => {
  const memoryUsageHistory = useAtomValue(memoryUsageHistoryAtom);
  const { hardwareInfo } = useHardwareInfoAtom();

  const {
    memoryCurrentUsage,
    memoryCurrentUsageUnit,
  }:
    | {
        memoryCurrentUsage: number;
        memoryCurrentUsageUnit: "GB" | "MB";
      }
    | {
        memoryCurrentUsage: null;
        memoryCurrentUsageUnit: null;
      } = useMemo(() => {
    const current = memoryUsageHistory[memoryUsageHistory.length - 1];
    const [total, unit] = hardwareInfo.memory?.size.split(" ") || [null, null];

    if (total === null || unit === null || current == null) {
      return {
        memoryCurrentUsage: null,
        memoryCurrentUsageUnit: null,
      };
    }

    const currentUsage = (current / 100) * Number.parseFloat(total);
    const currentUsageUnit = unit === "GB" ? "GB" : "MB";
    return {
      memoryCurrentUsage: Number(currentUsage.toFixed(0)),
      memoryCurrentUsageUnit: currentUsageUnit,
    };
  }, [memoryUsageHistory, hardwareInfo.memory]);

  return (
    <div className="flex h-[100px] justify-around xl:h-[200px]">
      {memoryCurrentUsage ? (
        <DoughnutChart
          chartValue={memoryCurrentUsage}
          usagePercentage={
            memoryUsageHistory[memoryUsageHistory.length - 1] ?? 0
          }
          dataType={"memoryUsageValue"}
          unit={memoryCurrentUsageUnit}
        />
      ) : (
        <DoughnutChart
          chartValue={memoryUsageHistory[memoryUsageHistory.length - 1]}
          dataType={"usage"}
        />
      )}
      {/**  TODO If temperature can be retrieved here, display temperature instead of `MiniLineChart`  */}
      <MiniLineChart hardwareType="memory" usage={memoryUsageHistory} />
    </div>
  );
};

const MemorySpecifications = () => {
  const { t } = useTranslation();
  const { hardwareInfo, inventoryLoadFailed, init } = useHardwareInfoAtom();

  if (hardwareInfo.memory) {
    return (
      <div className="space-y-2">
        <InfoTable
          data={
            // On Linux, detailed information can only be obtained with pkexec,
            // so initially display memory.size and load button
            hardwareInfo.memory.isDetailed
              ? {
                  [t("shared.memoryType")]: hardwareInfo.memory.memoryType,
                  [t("shared.totalMemory")]: hardwareInfo.memory.size,
                  ...(hardwareInfo.memory.totalSlots > 0
                    ? {
                        [t("shared.memoryCount")]:
                          `${hardwareInfo.memory.memoryCount}/${hardwareInfo.memory.totalSlots}`,
                      }
                    : {}),
                  ...(hardwareInfo.memory.clock > 0
                    ? {
                        [t("shared.memoryClockSpeed")]:
                          `${hardwareInfo.memory.clock} ${hardwareInfo.memory.clockUnit}`,
                      }
                    : {}),
                }
              : {
                  [t("shared.memoryType")]: hardwareInfo.memory.memoryType,
                  [t("shared.totalMemory")]: hardwareInfo.memory.size,
                }
          }
        />
        <MemoryDetailControls isDetailed={hardwareInfo.memory.isDetailed} />
      </div>
    );
  }

  return inventoryLoadFailed ? (
    <LoadFailure
      className="h-[188px]"
      message={t("pages.dashboard.systemSpecifications.inventoryLoadFailed")}
      onRetry={() => void init()}
    />
  ) : (
    <Skeleton className="h-[188px] w-full rounded-md" />
  );
};

export const MemoryDetailControls = ({
  isDetailed,
}: {
  isDetailed: boolean;
}) => {
  const { t } = useTranslation();
  const loading = useAtomValue(memoryDetailLoadingAtom);
  const reading = useAtomValue(memoryDimmTemperatureAtom);
  const [failed, setFailed] = useState(false);
  const { fetchMemoryInfoDetail } = useHardwareInfoAtom();
  const os = platform();

  if (
    os === "macos" ||
    (isDetailed && (os !== "linux" || reading?.status === "unsupported"))
  ) {
    return null;
  }

  const handleLoadDetail = async () => {
    setFailed(false);
    const loaded = await fetchMemoryInfoDetail();
    setFailed(!loaded);
  };

  return (
    <div className="space-y-2">
      {reading?.status === "available" && (
        <InfoTable
          className="grid-cols-1 pb-2"
          data={{
            [t("shared.dimmTemperatureAt", {
              locator: reading.locator,
            })]: `${Number(reading.temperature.toFixed(2))} °${reading.temperatureUnit}`,
          }}
        />
      )}
      {reading?.status === "unavailable" && (
        <InfoTable
          className="grid-cols-1 pb-2"
          data={{ [t("shared.dimmTemperature")]: t("shared.notAvailable") }}
        />
      )}
      <div className="flex flex-wrap items-center justify-end gap-3 px-4">
        {failed && (
          <span
            role="alert"
            data-testid="memory-detail-load-failure"
            className="text-sm text-destructive"
          >
            {t("shared.loadFailed")}
          </span>
        )}
        <Button
          className="h-auto min-h-10 max-w-full whitespace-normal"
          onClick={handleLoadDetail}
          disabled={loading}
        >
          {t(
            isDetailed
              ? "shared.refreshMemoryDetails"
              : "shared.loadDetailedInfo",
          )}
        </Button>
      </div>
    </div>
  );
};

const storageDataInfoGridVariants = tv({
  base: "grid grid-cols-1 gap-4",
  variants: {
    isWindows: {
      true: "2xl:grid-cols-2",
      false: "3xl:grid-cols-2",
    },
  },
});

export const StorageDataInfo = () => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const { hardwareInfo, inventoryLoadFailed, init } = useHardwareInfoAtom();
  const os = useMemo(() => platform(), []);
  const storageHealthRecordsVersionRef = useRef(0);
  const storageHealthRequestIdRef = useRef(0);
  const liveStorageHealthRequestIdRef = useRef(0);
  const storageHealthEnabled = settings.storageHealth.enabled ?? true;
  const { selectedStorageDeviceId, selectStorageDevice } =
    useSelectedStorageDevice();
  const [storageHealthRecords, setStorageHealthRecords] = useState<
    StorageHealthRecord[]
  >([]);
  const [liveStorageHealth, setLiveStorageHealth] = useState<
    LiveStorageHealth[]
  >([]);
  const [storageHealthRefreshing, setStorageHealthRefreshing] = useState(false);
  const [storageHealthRefreshError, setStorageHealthRefreshError] = useState<
    string | null
  >(null);
  // A failed read is its own state, not an empty record list: the overview
  // renders a failure line with a retry instead of the "unavailable" look.
  const [storageHealthRecordsFailed, setStorageHealthRecordsFailed] =
    useState(false);
  const [liveStorageHealthFailed, setLiveStorageHealthFailed] = useState(false);

  // Sort by drive name
  const sortedStorage = hardwareInfo.storage.sort((a, b) =>
    a.name.localeCompare(b.name),
  );

  const chartData: StorageBarChartData[] = useMemo(() => {
    return sortedStorage
      ? sortedStorage.reduce(
          (acc: StorageBarChartData[], storage: StorageInfo) => {
            const used = storage.size - storage.free;
            const free = storage.free;
            acc.push({
              label: storage.name,
              used,
              free,
            });
            return acc;
          },
          [],
        )
      : [];
  }, [sortedStorage]);

  const storageHealthSummary =
    useMemo<StorageHealthSummaryViewModel | null>(() => {
      if (!storageHealthEnabled) return null;

      return buildStorageHealthSummary(storageHealthRecords, new Date(), {
        liveSignals: liveStorageHealth,
        selectedDeviceId: selectedStorageDeviceId,
      });
    }, [
      storageHealthEnabled,
      storageHealthRecords,
      liveStorageHealth,
      selectedStorageDeviceId,
    ]);

  // Stable loaders: the effects poll them and the failure line's retry calls
  // them directly. A request-id guard drops answers a newer read superseded.
  const loadStorageHealthRecords = useCallback(async () => {
    const requestId = storageHealthRequestIdRef.current + 1;
    storageHealthRequestIdRef.current = requestId;
    const recordsVersionAtRequest = storageHealthRecordsVersionRef.current;
    const result = await commands.getStorageHealthLatestRecords();
    if (storageHealthRequestIdRef.current !== requestId) return;
    if (recordsVersionAtRequest !== storageHealthRecordsVersionRef.current) {
      return;
    }

    if (isError(result)) {
      console.error(
        "Failed to fetch storage health dashboard records",
        result.error,
      );
      setStorageHealthRecords([]);
      setStorageHealthRecordsFailed(true);
      return;
    }

    setStorageHealthRecordsFailed(false);
    setStorageHealthRecords(result.data);
  }, []);

  const loadLiveStorageHealth = useCallback(async () => {
    const requestId = liveStorageHealthRequestIdRef.current + 1;
    liveStorageHealthRequestIdRef.current = requestId;
    const result = await commands.getLiveStorageHealth();
    if (liveStorageHealthRequestIdRef.current !== requestId) return;

    if (isError(result)) {
      console.error("Failed to fetch live storage health", result.error);
      setLiveStorageHealth([]);
      setLiveStorageHealthFailed(true);
      return;
    }

    setLiveStorageHealthFailed(false);
    setLiveStorageHealth(result.data);
  }, []);

  useEffect(() => {
    if (!storageHealthEnabled) {
      setStorageHealthRecordsFailed(false);
      setStorageHealthRecords([]);
      setStorageHealthRefreshError(null);
      setStorageHealthRefreshing(false);
      return;
    }

    const stopPolling = startVisiblePolling(loadStorageHealthRecords, 60_000);

    return () => {
      storageHealthRequestIdRef.current += 1;
      stopPolling();
    };
  }, [storageHealthEnabled, loadStorageHealthRecords]);

  useEffect(() => {
    if (!storageHealthEnabled) {
      setLiveStorageHealthFailed(false);
      setLiveStorageHealth([]);
      return;
    }

    const stopPolling = startVisiblePolling(loadLiveStorageHealth, 10_000);

    return () => {
      liveStorageHealthRequestIdRef.current += 1;
      stopPolling();
    };
  }, [storageHealthEnabled, loadLiveStorageHealth]);

  const retryStorageHealthReads = () => {
    void loadStorageHealthRecords();
    void loadLiveStorageHealth();
  };

  const refreshStorageDevices = async () => {
    if (!storageHealthEnabled || storageHealthRefreshing) return;

    setStorageHealthRefreshing(true);
    setStorageHealthRefreshError(null);

    const result = await commands.refreshStorageDevices();

    if (isError(result)) {
      console.error("Failed to refresh storage devices", result.error);
      // User-triggered, so the failure belongs next to the refresh control.
      // The Rust error stays in the console; the copy is translated.
      setStorageHealthRefreshError(
        t("pages.dashboard.storageHealth.errors.refresh"),
      );
      setStorageHealthRefreshing(false);
      return;
    }

    storageHealthRecordsVersionRef.current += 1;
    setStorageHealthRecords(result.data);
    // Fresh records supersede an earlier failed read; keeping its failure
    // line beside them would contradict the data on screen.
    setStorageHealthRecordsFailed(false);
    setStorageHealthRefreshError(null);
    setStorageHealthRefreshing(false);
  };

  return (
    <div className="pt-2">
      <StorageHealthOverview
        summary={storageHealthSummary}
        onRefresh={storageHealthEnabled ? refreshStorageDevices : undefined}
        onSelectDevice={selectStorageDevice}
        refreshError={storageHealthRefreshError}
        refreshing={storageHealthRefreshing}
        loadFailure={
          storageHealthRecordsFailed
            ? "records"
            : liveStorageHealthFailed
              ? "live"
              : null
        }
        onRetryLoad={retryStorageHealthReads}
      />
      <div
        className={storageDataInfoGridVariants({ isWindows: os === "windows" })}
      >
        <div>
          {sortedStorage.length > 0 ? (
            sortedStorage.map((storage) => {
              return (
                <div key={storage.name} className="mt-4 ml-2">
                  <h4 className="md:text-md text-sm font-bold">
                    {storage.name}
                    <span className="ml-2 text-xs font-normal text-gray-500 md:text-sm dark:text-gray-400">
                      ({storage.size} {storage.sizeUnit})
                    </span>
                  </h4>
                  <InfoTable
                    data={{
                      [t("shared.driveFileSystem")]: storage.fileSystem,
                      [t("shared.driveType")]: {
                        hdd: "HDD",
                        ssd: "SSD",
                        other: t("shared.other"),
                      }[storage.storageType],
                    }}
                  />
                </div>
              );
            })
          ) : inventoryLoadFailed ? (
            <LoadFailure
              className="h-[188px]"
              message={t(
                "pages.dashboard.systemSpecifications.inventoryLoadFailed",
              )}
              onRetry={() => void init()}
            />
          ) : (
            <Skeleton className="h-[188px] rounded-md" />
          )}
        </div>
        <div className="mt-8">
          {sortedStorage.length > 0 ? (
            <StorageBarChart
              chartData={chartData}
              unit={sortedStorage[0].sizeUnit}
            />
          ) : inventoryLoadFailed ? null : (
            <>
              <Skeleton className="ml-6 h-[88px] rounded-md" />
              <Skeleton className="mt-3 ml-6 h-[88px] rounded-md" />
            </>
          )}
        </div>
      </div>
    </div>
  );
};

const storageHealthMetricLabelKeys = {
  temperatureCelsius: "pages.dashboard.storageHealth.metrics.temperature",
  percentageUsed: "pages.dashboard.storageHealth.metrics.wear",
  availableSparePercent: "pages.dashboard.storageHealth.metrics.spare",
  powerOnHours: "pages.dashboard.storageHealth.metrics.powerOn",
  reallocatedSectorCount:
    "pages.dashboard.storageHealth.metrics.reallocatedSectors",
  currentPendingSectorCount:
    "pages.dashboard.storageHealth.metrics.pendingSectors",
  offlineUncorrectableCount:
    "pages.dashboard.storageHealth.metrics.uncorrectableSectors",
  mediaErrors: "pages.dashboard.storageHealth.metrics.mediaErrors",
  errorLogEntries: "pages.dashboard.storageHealth.metrics.errorLogEntries",
  unsafeShutdownCount: "pages.dashboard.storageHealth.metrics.unsafeShutdowns",
} as const satisfies Record<StorageHealthMetric["type"], string>;

const formatStorageHealthTimestamp = (value: string) => {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  return date.toLocaleString();
};

const StorageHealthOverview = ({
  onRefresh,
  onSelectDevice,
  refreshError,
  refreshing = false,
  summary,
  loadFailure = null,
  onRetryLoad,
}: {
  onRefresh?: (() => void) | undefined;
  onSelectDevice?: ((deviceId: string) => void) | undefined;
  refreshError?: string | null;
  refreshing?: boolean;
  summary: StorageHealthSummaryViewModel | null;
  /** Which automatic read failed. Distinct from "no records yet". */
  loadFailure?: "records" | "live" | null;
  onRetryLoad?: (() => void) | undefined;
}) => {
  const { t } = useTranslation();

  if (!summary || (summary.driveCount === 0 && !onRefresh)) return null;

  return (
    <div
      className={cn(
        "mb-3 space-y-2 border-b border-border/60 pb-3",
        summary.isStale && "opacity-70",
      )}
    >
      <div className="flex items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-2">
          <StorageHealthStatusIcon status={summary.status} size={17} />
          <span className="shrink-0 text-sm font-medium">
            {t("pages.dashboard.storageHealth.title")}
          </span>
          {summary.isStale && (
            <span className="rounded-sm bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground">
              {t("pages.dashboard.storageHealth.stale")}
            </span>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {summary.latestDate && (
            <span className="text-[10px] text-muted-foreground">
              {t("pages.dashboard.storageHealth.lastRecorded", {
                date: summary.latestDate,
              })}
            </span>
          )}
          {onRefresh && (
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  aria-label={t("pages.dashboard.storageHealth.refresh")}
                  className="size-7 rounded-sm p-0"
                  disabled={refreshing}
                  onClick={onRefresh}
                  type="button"
                  variant="ghost"
                >
                  <RefreshCw
                    className={cn("size-3.5", refreshing && "animate-spin")}
                  />
                </Button>
              </TooltipTrigger>
              <TooltipContent>
                {t("pages.dashboard.storageHealth.refresh")}
              </TooltipContent>
            </Tooltip>
          )}
        </div>
      </div>

      {summary.devices.length > 1 && (
        <StorageDeviceHealthOverview
          devices={summary.devices}
          selectedDeviceId={summary.focusDevice?.deviceId ?? null}
          onSelect={onSelectDevice}
        />
      )}

      {loadFailure != null && (
        <LoadFailure
          className="h-auto flex-row justify-between gap-2 text-left"
          message={t(
            loadFailure === "records"
              ? "pages.dashboard.storageHealth.errors.fetchLatest"
              : "pages.dashboard.storageHealth.errors.fetchLive",
          )}
          onRetry={onRetryLoad}
        />
      )}

      {refreshError && (
        <p
          role="alert"
          data-testid="storage-health-refresh-error"
          className="truncate text-xs text-destructive"
          title={refreshError}
        >
          {refreshError}
        </p>
      )}

      {summary.metrics.length > 0 && (
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
          {summary.metrics.map((metric) => (
            <div
              key={metric.type}
              className="min-w-0 rounded-sm bg-muted/40 px-2 py-1"
            >
              <div className="truncate text-[10px] text-muted-foreground">
                {t(storageHealthMetricLabelKeys[metric.type])}
              </div>
              <StorageHealthMetricValue metric={metric} />
            </div>
          ))}
        </div>
      )}

      {summary.reasons.length > 0 && (
        <ul className="space-y-0.5 text-xs text-amber-600 dark:text-amber-400">
          {summary.reasons.map((reason) => (
            <li key={reason} className="truncate" title={reason}>
              {reason}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
};

const StorageHealthMetricValue = ({
  metric,
}: {
  metric: StorageHealthMetric;
}) => {
  const { t } = useTranslation();
  const value = formatStorageHealthMetricValue(metric);

  if (metric.type !== "temperatureCelsius") {
    return <div className="truncate font-mono text-xs">{value}</div>;
  }

  const tooltip = t(
    `pages.dashboard.storageHealth.temperatureSources.${metric.source}`,
    {
      datetime: formatStorageHealthTimestamp(metric.collectedAt),
    },
  );

  return (
    <Tooltip>
      <TooltipTrigger className="block max-w-full truncate border-0 bg-transparent p-0 text-left font-mono text-xs text-inherit outline-none focus-visible:ring-1 focus-visible:ring-ring">
        {value}
      </TooltipTrigger>
      <TooltipContent>{tooltip}</TooltipContent>
    </Tooltip>
  );
};

const StorageDeviceHealthOverview = ({
  devices,
  selectedDeviceId,
  onSelect,
}: {
  devices: StorageHealthDeviceViewModel[];
  selectedDeviceId?: string | null;
  onSelect?: ((deviceId: string) => void) | undefined;
}) => {
  const { t } = useTranslation();

  if (devices.length === 0) return null;

  const usesCompactTabs = devices.length > 2;
  const selectedDevice =
    devices.find((device) => device.deviceId === selectedDeviceId) ??
    devices[0];

  return (
    <div className="space-y-1">
      <div
        role="tablist"
        aria-label={t("pages.dashboard.storageHealth.deviceSelector")}
        aria-orientation="horizontal"
        className={cn(
          "max-w-full gap-1 pb-1",
          usesCompactTabs
            ? "flex overflow-x-auto overflow-y-hidden"
            : "grid grid-cols-2 overflow-visible",
        )}
      >
        {devices.map((device) => {
          const isSelected = device.deviceId === selectedDeviceId;
          const tabTitle = formatStorageDeviceTabTitle(device);
          return (
            <button
              key={device.deviceId}
              type="button"
              role="tab"
              aria-selected={isSelected}
              onClick={() => onSelect?.(device.deviceId)}
              title={tabTitle}
              className={cn(
                "grid grid-cols-[1rem_minmax(0,1fr)_auto] items-center gap-1.5 rounded-sm px-1 text-left transition-colors focus-visible:ring-1 focus-visible:ring-ring/50 focus-visible:outline-none",
                usesCompactTabs
                  ? "h-6 w-44 shrink-0"
                  : "min-h-6 min-w-0 py-0.5",
                isSelected
                  ? "bg-muted text-foreground"
                  : "text-muted-foreground hover:bg-muted/60",
              )}
            >
              <StorageHealthStatusIcon status={device.status} size={15} />
              <span
                className={cn(
                  "min-w-0 text-xs leading-4",
                  usesCompactTabs ? "truncate" : "break-all",
                )}
              >
                {device.label}
              </span>
              <StorageDeviceProtocolBadge
                className="justify-self-end"
                protocolLabel={device.protocolLabel}
              />
            </button>
          );
        })}
      </div>
      {usesCompactTabs && selectedDevice && (
        <div
          className="flex min-w-0 items-center gap-1.5 px-1 text-xs text-muted-foreground"
          title={formatStorageDeviceTabTitle(selectedDevice)}
        >
          <span className="min-w-0 leading-4 break-all">
            {selectedDevice.label}
          </span>
          <StorageDeviceProtocolBadge
            className="shrink-0"
            protocolLabel={selectedDevice.protocolLabel}
          />
        </div>
      )}
    </div>
  );
};

const formatStorageDeviceTabTitle = (device: StorageHealthDeviceViewModel) =>
  device.protocolLabel
    ? `${device.label} (${device.protocolLabel})`
    : device.label;

const StorageDeviceProtocolBadge = ({
  className,
  protocolLabel,
}: {
  className?: string;
  protocolLabel: string | null;
}) => {
  if (!protocolLabel) return null;

  return (
    <span
      className={cn(
        "truncate rounded-[2px] border border-border/60 bg-background/70 px-1 font-mono text-[9px] leading-4 text-muted-foreground",
        className,
      )}
      title={protocolLabel}
    >
      {protocolLabel}
    </span>
  );
};

export const MotherboardDataInfo = () => {
  const { t } = useTranslation();
  const { hardwareInfo } = useHardwareInfoAtom();
  const hasLiveSensors = useAtomValue(hasMotherboardSensorsAtom);
  const mb = hardwareInfo.motherboard;

  if (!mb && !hasLiveSensors) {
    return <Skeleton className="h-[188px] w-full rounded-md" />;
  }

  return (
    <>
      {mb && (
        <InfoTable
          data={{
            [t("shared.manufacturer")]: mb.manufacturer,
            [t("shared.product")]: mb.product,
            ...(mb.version ? { [t("shared.version")]: mb.version } : {}),
            [t("shared.serialNumber")]: mb.serialNumber,
            [t("shared.biosVendor")]: mb.biosVendor,
            [t("shared.biosVersion")]: mb.biosVersion,
            ...(mb.biosReleaseDate
              ? { [t("shared.biosReleaseDate")]: mb.biosReleaseDate }
              : {}),
          }}
        />
      )}

      {hasLiveSensors && <MotherboardLiveSensors hasInventory={mb != null} />}
    </>
  );
};

/** The motherboard card's live half: Super I/O temperatures and fan speeds. */
const MotherboardLiveSensors = ({
  hasInventory,
}: {
  hasInventory: boolean;
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const motherboardTemps = useAtomValue(motherboardTempsAtom);
  const motherboardFanSpeeds = useAtomValue(motherboardFanSpeedsAtom);
  const temperatureUnit = settings.temperatureUnit === "C" ? "°C" : "°F";
  const sensorSource =
    motherboardTemps[0]?.source ?? motherboardFanSpeeds[0]?.source;
  const fanStatusLabel = (status: FanSpeedStatus) => {
    switch (status) {
      case "active":
        return t("pages.dashboard.motherboardSensors.status.active");
      case "inactive":
        return t("pages.dashboard.motherboardSensors.status.inactive");
      case "invalid":
        return t("pages.dashboard.motherboardSensors.status.invalid");
    }
  };

  return (
    <div className={cn("space-y-3", hasInventory && "mt-3")}>
      <div className="ml-2 flex items-center gap-2">
        <h4 className="md:text-md text-sm font-bold">
          {t("pages.dashboard.motherboardSensors.title")}
        </h4>
        {sensorSource && (
          <span className="rounded-sm bg-muted/80 px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground">
            {sensorSource}
          </span>
        )}
      </div>

      {motherboardTemps.length > 0 && (
        <div className="ml-2">
          <h5 className="mb-1 text-xs font-medium text-muted-foreground">
            {t("pages.dashboard.motherboardSensors.temperatures")}
          </h5>
          <InfoTable
            data={Object.fromEntries(
              motherboardTemps.map((sensor) => [
                sensor.name,
                `${sensor.value} ${temperatureUnit}`,
              ]),
            )}
          />
        </div>
      )}

      {motherboardFanSpeeds.length > 0 && (
        <div className="ml-2">
          <h5 className="mb-1 text-xs font-medium text-muted-foreground">
            {t("pages.dashboard.motherboardSensors.fanSpeeds")}
          </h5>
          <InfoTable
            data={Object.fromEntries(
              motherboardFanSpeeds.map((fan) => [
                fan.name,
                fan.rpm != null
                  ? `${fan.rpm} RPM (${fanStatusLabel(fan.status)})`
                  : `${t("shared.notAvailable")} (${fanStatusLabel(fan.status)})`,
              ]),
            )}
          />
        </div>
      )}
    </div>
  );
};

export const NetworkInfo = ({
  showUnavailableState = false,
}: {
  showUnavailableState?: boolean;
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const { networkInfo, networkLoadFailed, initNetwork } = useHardwareInfoAtom();
  const [isLoading, setIsLoading] = useState(showUnavailableState);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `initNetwork` is a stable function
  useEffect(() => {
    let isMounted = true;

    void initNetwork().finally(() => {
      if (isMounted && showUnavailableState) {
        setIsLoading(false);
      }
    });

    return () => {
      isMounted = false;
    };
  }, []);

  if (isLoading) {
    return (
      <Skeleton
        className="h-24 w-full rounded-md"
        data-testid="network-info-loading"
      />
    );
  }

  // A failed read is not "this machine has no network adapter", and it must
  // show wherever the panel is mounted, not only where the empty copy is.
  if (networkLoadFailed && networkInfo.length === 0) {
    return (
      <LoadFailure
        className="h-auto px-4 pb-4"
        message={t("pages.dashboard.systemSpecifications.networkLoadFailed")}
        onRetry={() => void initNetwork()}
      />
    );
  }

  if (showUnavailableState && networkInfo.length === 0) {
    return (
      <p className="px-4 pb-4 text-sm text-muted-foreground">
        {t("pages.dashboard.systemSpecifications.networkUnavailable")}
      </p>
    );
  }

  return (
    <>
      {networkInfo.map((network) => {
        return (
          <div
            key={network.macAddress}
            className="mt-4 mb-2 rounded-md bg-card px-4 pt-2 pb-2 text-foreground shadow-md"
            style={{
              opacity:
                settings.selectedBackgroundImg != null
                  ? Math.max(
                      (1 - settings.backgroundImgOpacity / 100) ** 2,
                      minOpacity,
                    )
                  : 1,
            }}
          >
            <Accordion type="single" collapsible className="w-full">
              <AccordionItem value="item-1" className="border-none">
                <AccordionTrigger>
                  <div className="flex w-full items-center justify-between">
                    <p className="text-xs md:text-sm xl:text-base">
                      {network.description ?? "No description"}
                    </p>
                    {/**  Display network usage in this section */}
                    <p className="mr-2 w-24 text-left text-xs text-gray-500 lg:text-sm dark:text-gray-400">
                      {network.ipv4[0] ?? "No IP Address"}
                    </p>
                  </div>
                </AccordionTrigger>
                <AccordionContent>
                  <table className="w-full text-left text-base">
                    <tbody className="text-sm xl:text-base">
                      <tr>
                        <th className="py-2 pr-4 dark:text-gray-400">
                          {t("shared.macAddress")}
                        </th>
                        <td className="py-2">
                          {network.macAddress ?? "No MAC Address"}
                        </td>
                      </tr>
                      <tr>
                        <th className="py-2 pr-4 dark:text-gray-400">
                          {t("shared.ipv4")}
                        </th>
                        <td className="py-2">
                          {network.ipv4.map((ip) => (
                            <p key={ip}>{ip}</p>
                          ))}
                        </td>
                      </tr>
                      <tr>
                        <th className="py-2 pr-4 dark:text-gray-400">
                          {t("shared.ipv4")} {t("shared.subnetMask")}
                        </th>
                        <td className="py-2">
                          {network.ipSubnet.map((subnet) => (
                            <p key={subnet}>{subnet}</p>
                          ))}
                        </td>
                      </tr>
                      <tr className="border-gray-700">
                        <th className="py-2 pr-4 dark:text-gray-400">
                          {t("shared.ipv4")} {t("shared.gateway")}
                        </th>
                        <td className="py-2">
                          {network.defaultIpv4Gateway.map((gateway) => (
                            <p key={gateway}>{gateway}</p>
                          ))}
                        </td>
                      </tr>
                      {network.ipv6.length > 0 && (
                        <tr className="border-gray-700">
                          <th className="py-2 pr-4 dark:text-gray-400">
                            {t("shared.ipv6")}
                          </th>
                          <td className="py-2">
                            {network.ipv6.map((ip) => (
                              <p className="text-xs xl:text-base" key={ip}>
                                {ip}
                              </p>
                            ))}
                          </td>
                        </tr>
                      )}
                      {network.linkLocalIpv6.length > 0 && (
                        <tr>
                          <th className="py-2 pr-4 dark:text-gray-400">
                            {t("shared.linkLocal")} {t("shared.ipv6")}{" "}
                            {t("shared.address")}
                          </th>
                          <td className="py-2">
                            {network.linkLocalIpv6.map((ip) => (
                              <p key={ip}>{ip}</p>
                            ))}
                          </td>
                        </tr>
                      )}
                      {network.defaultIpv6Gateway.length > 0 && (
                        <tr>
                          <th className="py-2 pr-4 dark:text-gray-400">
                            {t("shared.ipv6")} {t("shared.gateway")}
                          </th>
                          <td className="py-2">
                            {network.defaultIpv6Gateway.map((gateway) => (
                              <p key={gateway}>{gateway}</p>
                            ))}
                          </td>
                        </tr>
                      )}
                    </tbody>
                  </table>
                </AccordionContent>
              </AccordionItem>
            </Accordion>
          </div>
        );
      })}
    </>
  );
};
