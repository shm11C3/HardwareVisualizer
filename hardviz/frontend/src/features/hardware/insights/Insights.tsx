import {
  ComputerTowerIcon,
  CpuIcon,
  GearIcon,
  GraphicsCardIcon,
  HardDrivesIcon,
  LightningIcon,
  MemoryIcon,
  ThermometerIcon,
} from "@phosphor-icons/react";
import { ChevronLeft, ChevronRight, ZapIcon } from "lucide-react";
import { type JSX, useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { tv } from "tailwind-variants";
import { LoadFailure } from "@/components/LoadFailure";
import { ScrollArea, ScrollBar } from "@/components/ui/scroll-area";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { archivePeriods } from "@/features/hardware/consts/chart";
import { useGpuNames } from "@/features/hardware/hooks/useGpuNames";
import { useHardwareInfoAtom } from "@/features/hardware/hooks/useHardwareInfoAtom";
import {
  GpuInsightChart,
  InsightChart,
} from "@/features/hardware/insights/components/InsightChart";
import { useArchivePeriodOptions } from "@/features/hardware/insights/hooks/useArchivePeriodOptions";
import { useRequestSnapshotPeriod } from "@/features/hardware/insights/hooks/useSnapshotPeriodRequest";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";
import type { DataStats } from "@/features/hardware/types/hardwareDataType";
import { useProductEvent } from "@/hooks/analytics/useProductEvent";
import { useTauriStore } from "@/hooks/tauri/useTauriStore";
import type { DataArchiveHardwareType, Insight } from "@/rspc/bindings";
import type { GpuDataType } from "@/types/chart";
import { InsightHelp } from "./components/InsightHelp";
import { RetentionNote } from "./components/RetentionNote";
import { SelectPeriod } from "./components/SelectPeriod";
import { CoolingInsightView } from "./cooling/CoolingInsightView";
import { SnapshotIcon } from "./icons/SnapshotIcon";
import { ProcessInsight } from "./process/ProcessInsight";
import { Snapshot } from "./snapshot/Snapshot";
import { StorageInsightView } from "./storage/StorageInsightView";
import type { InsightType } from "./types/insight";
import { WorkloadInsight } from "./workload/WorkloadInsight";

const arrowButtonVariants = tv({
  base: "h-40 cursor-pointer text-zinc-500 disabled:pointer-events-none disabled:opacity-50 dark:text-zinc-400",
});

const Border = ({ children }: { children: React.ReactNode }) => {
  return (
    <div className="rounded-2xl border border-zinc-400 p-4 dark:border-zinc-600">
      {children}
    </div>
  );
};

const MainInsights = () => {
  const [periodAvgCPU, setPeriodAvgCPU] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodAvgCPU", 60);
  const [periodAvgRAM, setPeriodAvgRAM] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodAvgRAM", 60);
  const [periodMaxCPU, setPeriodMaxCPU] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMaxCPU", 60);
  const [periodMaxRAM, setPeriodMaxRAM] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMaxRAM", 60);
  const [periodMinCPU, setPeriodMinCPU] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMinCPU", 60);
  const [periodMinRAM, setPeriodMinRAM] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMinRAM", 60);
  const [periodAvgCpuTemperature, setPeriodAvgCpuTemperature] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodAvgCpuTemperature", 60);
  const [periodMaxCpuTemperature, setPeriodMaxCpuTemperature] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMaxCpuTemperature", 60);
  const [periodMinCpuTemperature, setPeriodMinCpuTemperature] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMinCpuTemperature", 60);
  const options = useArchivePeriodOptions(archivePeriods);

  const selections = [
    periodAvgCPU,
    periodAvgRAM,
    periodMaxCPU,
    periodMaxRAM,
    periodMinCPU,
    periodMinRAM,
    periodAvgCpuTemperature,
    periodMaxCpuTemperature,
    periodMinCpuTemperature,
  ];

  const chartData: {
    type: DataArchiveHardwareType;
    stats: DataStats;
    period: [
      (typeof archivePeriods)[number] | null,
      (newValue: (typeof archivePeriods)[number]) => Promise<void>,
    ];
  }[] = [
    { type: "cpu", stats: "avg", period: [periodAvgCPU, setPeriodAvgCPU] },
    { type: "memory", stats: "avg", period: [periodAvgRAM, setPeriodAvgRAM] },
    { type: "cpu", stats: "max", period: [periodMaxCPU, setPeriodMaxCPU] },
    { type: "memory", stats: "max", period: [periodMaxRAM, setPeriodMaxRAM] },
    { type: "cpu", stats: "min", period: [periodMinCPU, setPeriodMinCPU] },
    { type: "memory", stats: "min", period: [periodMinRAM, setPeriodMinRAM] },
    {
      type: "cpuTemperature",
      stats: "avg",
      period: [periodAvgCpuTemperature, setPeriodAvgCpuTemperature],
    },
    {
      type: "cpuTemperature",
      stats: "max",
      period: [periodMaxCpuTemperature, setPeriodMaxCpuTemperature],
    },
    {
      type: "cpuTemperature",
      stats: "min",
      period: [periodMinCpuTemperature, setPeriodMinCpuTemperature],
    },
  ];

  return (
    <div className="pb-6">
      <div className="flex items-center justify-end">
        <SelectPeriod
          options={options}
          selected={
            selections.every((s) => s === selections[0]) ? periodAvgCPU : null
          }
          onChange={(v) => {
            setPeriodAvgCPU(v);
            setPeriodAvgRAM(v);
            setPeriodMaxCPU(v);
            setPeriodMaxRAM(v);
            setPeriodMinCPU(v);
            setPeriodMinRAM(v);
            setPeriodAvgCpuTemperature(v);
            setPeriodMaxCpuTemperature(v);
            setPeriodMinCpuTemperature(v);
          }}
          showDefaultOption={!selections.every((s) => s === selections[0])}
        />
      </div>
      <RetentionNote periods={selections} />

      <div className="mt-6 grid grid-cols-2 gap-6">
        {chartData.map((data) => {
          return (
            <ChartArea
              key={`${data.type}-${data.stats}-${data.period[0]}`}
              {...data}
              options={options}
            />
          );
        })}
      </div>
    </div>
  );
};

const GPUInsights = ({ gpuName }: { gpuName: string }) => {
  const [periodAvgGpuUsage, setPeriodAvgGpuUsage] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodAvgGpuUsage", 60);
  const [periodAvgGpuTemperature, setPeriodAvgGpuTemperature] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodAvgGpuTemperature", 60);
  const [periodMaxGpuUsage, setPeriodMaxGpuUsage] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMaxGpuUsage", 60);
  const [periodMaxGpuTemperature, setPeriodMaxGpuTemperature] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMaxGpuTemperature", 60);
  const [periodMinGpuUsage, setPeriodMinGpuUsage] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMinGpuUsage", 60);
  const [periodMinGpuTemperature, setPeriodMinGpuTemperature] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMinGpuTemperature", 60);
  const [periodAvgGpuDedicatedMemory, setPeriodAvgGpuDedicatedMemory] =
    useTauriStore<(typeof archivePeriods)[number]>(
      "periodAvgGpuDedicatedMemory",
      60,
    );
  const [periodMaxGpuDedicatedMemory, setPeriodMaxGpuDedicatedMemory] =
    useTauriStore<(typeof archivePeriods)[number]>(
      "periodMaxGpuDedicatedMemory",
      60,
    );
  const [periodMinGpuDedicatedMemory, setPeriodMinGpuDedicatedMemory] =
    useTauriStore<(typeof archivePeriods)[number]>(
      "periodMinGpuDedicatedMemory",
      60,
    );
  const [periodAvgGpuCoreClock, setPeriodAvgGpuCoreClock] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodAvgGpuCoreClock", 60);
  const [periodAvgGpuMemoryClock, setPeriodAvgGpuMemoryClock] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodAvgGpuMemoryClock", 60);
  const [periodMaxGpuCoreClock, setPeriodMaxGpuCoreClock] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMaxGpuCoreClock", 60);
  const [periodMaxGpuMemoryClock, setPeriodMaxGpuMemoryClock] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMaxGpuMemoryClock", 60);
  const [periodMinGpuCoreClock, setPeriodMinGpuCoreClock] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMinGpuCoreClock", 60);
  const [periodMinGpuMemoryClock, setPeriodMinGpuMemoryClock] = useTauriStore<
    (typeof archivePeriods)[number]
  >("periodMinGpuMemoryClock", 60);

  const options = useArchivePeriodOptions(archivePeriods);

  const selections = [
    periodAvgGpuUsage,
    periodAvgGpuTemperature,
    periodMaxGpuUsage,
    periodMaxGpuTemperature,
    periodMinGpuUsage,
    periodMinGpuTemperature,
    periodAvgGpuDedicatedMemory,
    periodMaxGpuDedicatedMemory,
    periodMinGpuDedicatedMemory,
    periodAvgGpuCoreClock,
    periodAvgGpuMemoryClock,
    periodMaxGpuCoreClock,
    periodMaxGpuMemoryClock,
    periodMinGpuCoreClock,
    periodMinGpuMemoryClock,
  ];

  type GpuChart = {
    type: GpuDataType;
    stats: DataStats;
    period: [
      (typeof archivePeriods)[number] | null,
      (newValue: (typeof archivePeriods)[number]) => Promise<void>,
    ];
  };

  const chartData: GpuChart[] = [
    {
      type: "usage",
      stats: "avg",
      period: [periodAvgGpuUsage, setPeriodAvgGpuUsage],
    },
    {
      type: "dedicatedMemory",
      stats: "avg",
      period: [periodAvgGpuDedicatedMemory, setPeriodAvgGpuDedicatedMemory],
    },
    {
      type: "usage",
      stats: "max",
      period: [periodMaxGpuUsage, setPeriodMaxGpuUsage],
    },
    {
      type: "dedicatedMemory",
      stats: "max",
      period: [periodMaxGpuDedicatedMemory, setPeriodMaxGpuDedicatedMemory],
    },
    {
      type: "usage",
      stats: "min",
      period: [periodMinGpuUsage, setPeriodMinGpuUsage],
    },
    {
      type: "dedicatedMemory",
      stats: "min",
      period: [periodMinGpuDedicatedMemory, setPeriodMinGpuDedicatedMemory],
    },
    {
      type: "temp",
      stats: "avg",
      period: [periodAvgGpuTemperature, setPeriodAvgGpuTemperature],
    },
    {
      type: "temp",
      stats: "max",
      period: [periodMaxGpuTemperature, setPeriodMaxGpuTemperature],
    },

    {
      type: "temp",
      stats: "min",
      period: [periodMinGpuTemperature, setPeriodMinGpuTemperature],
    },
  ];

  const clockChartData: GpuChart[] = [
    {
      type: "coreClock",
      stats: "avg",
      period: [periodAvgGpuCoreClock, setPeriodAvgGpuCoreClock],
    },
    {
      type: "memoryClock",
      stats: "avg",
      period: [periodAvgGpuMemoryClock, setPeriodAvgGpuMemoryClock],
    },
    {
      type: "coreClock",
      stats: "max",
      period: [periodMaxGpuCoreClock, setPeriodMaxGpuCoreClock],
    },
    {
      type: "memoryClock",
      stats: "max",
      period: [periodMaxGpuMemoryClock, setPeriodMaxGpuMemoryClock],
    },
    {
      type: "coreClock",
      stats: "min",
      period: [periodMinGpuCoreClock, setPeriodMinGpuCoreClock],
    },
    {
      type: "memoryClock",
      stats: "min",
      period: [periodMinGpuMemoryClock, setPeriodMinGpuMemoryClock],
    },
  ];

  return (
    <div className="pb-6">
      <div className="flex items-center justify-end">
        <SelectPeriod
          options={options}
          selected={
            selections.every((s) => s === selections[0])
              ? periodAvgGpuUsage
              : null
          }
          onChange={(v) => {
            setPeriodAvgGpuUsage(v);
            setPeriodAvgGpuTemperature(v);
            setPeriodMaxGpuUsage(v);
            setPeriodMaxGpuTemperature(v);
            setPeriodMinGpuUsage(v);
            setPeriodMinGpuTemperature(v);
            setPeriodAvgGpuDedicatedMemory(v);
            setPeriodMaxGpuDedicatedMemory(v);
            setPeriodMinGpuDedicatedMemory(v);
            setPeriodAvgGpuCoreClock(v);
            setPeriodAvgGpuMemoryClock(v);
            setPeriodMaxGpuCoreClock(v);
            setPeriodMaxGpuMemoryClock(v);
            setPeriodMinGpuCoreClock(v);
            setPeriodMinGpuMemoryClock(v);
          }}
          showDefaultOption={!selections.every((s) => s === selections[0])}
        />
      </div>
      <RetentionNote periods={selections} />

      {/* A grid each, so every row pairs the core and memory clocks. */}
      {[chartData, clockChartData].map((charts) => (
        <div key={charts[0].type} className="mt-6 grid grid-cols-2 gap-6">
          {charts.map((data) => (
            <GpuChartArea
              key={`${data.type}-${data.stats}`}
              {...data}
              options={options}
              gpuName={gpuName}
            />
          ))}
        </div>
      ))}
    </div>
  );
};

const useOffsetScrub = () => {
  const [offset, setOffset] = useState(0);
  const intervalIdRef = useRef<ReturnType<typeof setInterval> | null>(null);

  const stopScrub = useCallback(() => {
    if (intervalIdRef.current !== null) {
      clearInterval(intervalIdRef.current);
      intervalIdRef.current = null;
    }
  }, []);

  useEffect(() => stopScrub, [stopScrub]);

  const startScrub = useCallback((increment: number) => {
    if (intervalIdRef.current !== null) return;
    intervalIdRef.current = setInterval(() => {
      setOffset((prev) => Math.max(0, prev + increment));
    }, 100);
  }, []);

  const stepOlder = useCallback(() => {
    setOffset((prev) => prev + 1);
  }, []);

  const stepNewer = useCallback(() => {
    setOffset((prev) => Math.max(0, prev - 1));
  }, []);

  return { offset, startScrub, stopScrub, stepOlder, stepNewer };
};

const ChartArea = (data: {
  type: DataArchiveHardwareType;
  stats: DataStats;
  period: [
    (typeof archivePeriods)[number] | null,
    (newValue: (typeof archivePeriods)[number]) => Promise<void>,
  ];
  options: { label: string; value: (typeof archivePeriods)[number] }[];
}) => {
  const { type, stats, period, options } = data;
  const [periodData, setPeriodData] = period;
  const { offset, startScrub, stopScrub, stepOlder, stepNewer } =
    useOffsetScrub();
  const { t } = useTranslation();
  const powerTitles: Partial<Record<DataArchiveHardwareType, string>> = {
    cpuPower: t("pages.performance.power.cpu"),
    gpuPower: t("pages.performance.power.gpu"),
    anePower: t("pages.performance.power.ane"),
    packagePower: t("pages.performance.power.package"),
  };
  const powerTitle = powerTitles[type];
  const title =
    type === "cpuTemperature"
      ? `CPU ${t("shared.temperature.full")}`
      : powerTitle
        ? `${powerTitle} (W)`
        : t(type === "cpu" ? "shared.cpuUsage" : "shared.memoryUsage");

  return (
    periodData && (
      <Border key={`${data.type}-${data.stats}`}>
        <div className="flex items-center justify-between">
          <h3 className="flex items-center py-3 text-2xl font-bold">
            {
              {
                cpu: <CpuIcon className="pr-1" />,
                cpuTemperature: <ThermometerIcon className="pr-1" />,
                cpuPower: <ZapIcon className="pr-1" />,
                gpuPower: <ZapIcon className="pr-1" />,
                anePower: <ZapIcon className="pr-1" />,
                packagePower: <ZapIcon className="pr-1" />,
                memory: <MemoryIcon className="pr-1" />,
              }[data.type]
            }
            {title} ({t(`shared.${data.stats}`)})
          </h3>
          <SelectPeriod
            options={options}
            selected={periodData}
            onChange={setPeriodData}
          />
        </div>

        <div className="flex items-center justify-between">
          <button
            type="button"
            className={arrowButtonVariants()}
            onClick={stepOlder}
            onMouseDown={() => startScrub(1)}
            onMouseUp={stopScrub}
            onMouseLeave={stopScrub}
            onTouchStart={() => startScrub(1)}
            onTouchEnd={stopScrub}
          >
            <ChevronLeft size={32} />
          </button>
          <InsightChart
            hardwareType={type}
            period={periodData}
            dataStats={stats}
            offset={offset}
          />
          <button
            type="button"
            className={arrowButtonVariants()}
            onClick={stepNewer}
            onMouseDown={() => startScrub(-1)}
            onMouseUp={stopScrub}
            onMouseLeave={stopScrub}
            onTouchStart={() => startScrub(-1)}
            onTouchEnd={stopScrub}
            disabled={offset <= 0}
          >
            <ChevronRight size={32} />
          </button>
        </div>
      </Border>
    )
  );
};

const GpuChartArea = (data: {
  type: GpuDataType;
  stats: DataStats;
  period: [
    (typeof archivePeriods)[number] | null,
    (newValue: (typeof archivePeriods)[number]) => Promise<void>,
  ];
  options: { label: string; value: (typeof archivePeriods)[number] }[];
  gpuName: string;
}) => {
  const { type, stats, period, options, gpuName } = data;

  const [periodData, setPeriodData] = period;
  const { offset, startScrub, stopScrub, stepOlder, stepNewer } =
    useOffsetScrub();
  const { t } = useTranslation();

  const dataType = {
    usage: "usage",
    temp: "temperature.full",
    dedicatedMemory: "memorySizeDedicatedUsage",
    coreClock: "coreClockSpeed",
    memoryClock: "memoryClockSpeed",
  } as const satisfies Record<GpuDataType, string>;

  const dataTypeKeys = dataType[data.type];

  return (
    periodData && (
      <Border>
        <div className="flex items-center justify-between">
          <h3 className="flex items-center py-3 text-2xl font-bold">
            <GraphicsCardIcon className="pr-1" />
            {t(`shared.${dataTypeKeys}`)} ({t(`shared.${data.stats}`)})
          </h3>
          <SelectPeriod
            options={options}
            selected={periodData}
            onChange={setPeriodData}
          />
        </div>

        <div className="flex items-center justify-between">
          <button
            type="button"
            className={arrowButtonVariants()}
            onClick={stepOlder}
            onMouseDown={() => startScrub(1)}
            onMouseUp={stopScrub}
            onMouseLeave={stopScrub}
            onTouchStart={() => startScrub(1)}
            onTouchEnd={stopScrub}
          >
            <ChevronLeft size={32} />
          </button>
          <GpuInsightChart
            dataType={type}
            period={periodData}
            dataStats={stats}
            offset={offset}
            gpuName={gpuName}
          />
          <button
            type="button"
            className={arrowButtonVariants()}
            onClick={stepNewer}
            onMouseDown={() => startScrub(-1)}
            onMouseUp={stopScrub}
            onMouseLeave={stopScrub}
            onTouchStart={() => startScrub(-1)}
            onTouchEnd={stopScrub}
            disabled={offset <= 0}
          >
            <ChevronRight size={32} />
          </button>
        </div>
      </Border>
    )
  );
};

const Icon = ({ type }: { type: InsightType }) => {
  const iconMap: Record<InsightType, JSX.Element> = {
    main: <ComputerTowerIcon size={32} />,
    cooling: <ThermometerIcon size={32} />,
    storage: <HardDrivesIcon size={32} />,
    gpu: <GraphicsCardIcon size={32} />,
    process: <GearIcon size={32} />,
    workload: <LightningIcon size={32} />,
    snapshot: <SnapshotIcon size={32} color="currentColor" />,
  };

  return iconMap[type];
};

/**
 * The Product Event's Insight for a tab: `main` is `hardware`, and every GPU
 * tab is one `gpu`.
 */
const productInsight = (type: InsightType): Insight =>
  type === "main" ? "hardware" : type;

export const Insights = () => {
  const { t } = useTranslation();
  const recordProductEvent = useProductEvent();
  const {
    gpuNames,
    hasError: gpuNamesHasError,
    settled: gpuNamesSettled,
    retry: retryGpuNames,
  } = useGpuNames();
  const { init } = useHardwareInfoAtom();
  const [displayTarget, setDisplayTarget, isPending] = useTauriStore<string>(
    "insightDisplayTarget",
    "main",
  );

  useEffect(() => {
    init();
  }, [init]);

  const snapshotRequest = useRequestSnapshotPeriod();
  // Snapshot takes the request when it mounts, so the request comes first. A
  // switch that fails withdraws it, so a later Snapshot visit does not take it,
  // and rejects, so the row that asked can say so.
  const openInSnapshot = useCallback(
    async (period: SnapshotPeriod) => {
      snapshotRequest.request(period);
      try {
        await setDisplayTarget("snapshot");
      } catch (error) {
        snapshotRequest.withdraw();
        throw error;
      }
    },
    [snapshotRequest, setDisplayTarget],
  );

  const insightsChild: {
    type: InsightType;
    name: string;
    element: JSX.Element;
  }[] = [
    { name: "main", type: "main", element: <MainInsights /> },
    {
      name: "cooling",
      type: "cooling",
      element: <CoolingInsightView />,
    },
    {
      name: "storage",
      type: "storage",
      element: <StorageInsightView />,
    },
    ...(gpuNames.length
      ? gpuNames.map(
          (
            v,
          ): {
            type: "gpu";
            name: string;
            element: JSX.Element;
          } => {
            return {
              type: "gpu",
              name: v,
              element: <GPUInsights gpuName={v} />,
            };
          },
        )
      : []),
    { type: "process", name: "process", element: <ProcessInsight /> },
    {
      type: "workload",
      name: "workload",
      element: <WorkloadInsight onOpenInSnapshot={openInSnapshot} />,
    },
    {
      type: "snapshot",
      name: "snapshot",
      element: <Snapshot />,
    },
  ];

  const activeChild = insightsChild.find((v) => v.name === displayTarget);
  const activeName = activeChild?.name ?? "main";
  const activeType = activeChild?.type ?? "main";

  // One event per resolved tab change, including the first resolved tab once
  // the stored selection and the GPU names have loaded (a stored GPU tab shows
  // as main until then); a rerender of the same tab records nothing.
  const lastRecordedTab = useRef<string | null>(null);
  useEffect(() => {
    if (
      isPending ||
      !gpuNamesSettled ||
      lastRecordedTab.current === activeName
    ) {
      return;
    }
    lastRecordedTab.current = activeName;
    recordProductEvent({
      capability: { insightOpened: productInsight(activeType) },
    });
  }, [isPending, gpuNamesSettled, activeName, activeType, recordProductEvent]);

  // The selected tab can be outside the scrolled range: a stored tab on the
  // first render, one moved when the GPU tabs load, or Snapshot opened from the
  // Workload tab.
  const activeTabRef = useRef<HTMLButtonElement>(null);
  const tabCount = insightsChild.length;
  // biome-ignore lint/correctness/useExhaustiveDependencies: a change of tab or tab count is what moves the selected tab.
  useEffect(() => {
    if (isPending) return;
    activeTabRef.current?.scrollIntoView({
      block: "nearest",
      inline: "nearest",
    });
  }, [isPending, activeName, tabCount]);

  return (
    !isPending && (
      <Tabs value={activeName}>
        {insightsChild.length > 1 && (
          // The scroll area wraps the list, so the scrollbar sits below the
          // tabs instead of inside their frame. Its space is reserved only while
          // the tabs overflow, which is when Radix renders the scrollbar.
          <div className="sticky top-[8px] z-50 ml-1 flex w-fit max-w-[calc(100%-0.25rem)] items-start gap-2">
            <ScrollArea
              type="auto"
              className="group/insight-tabs min-w-0 has-data-[slot=insight-tabs-scrollbar]:pb-3"
              viewportClassName="group-has-data-[slot=insight-tabs-scrollbar]/insight-tabs:scroll-fade-x"
              scrollbar={
                <ScrollBar
                  data-slot="insight-tabs-scrollbar"
                  orientation="horizontal"
                  className="h-1.5 border-t-0 p-0"
                />
              }
            >
              <TabsList>
                {insightsChild.map((child) => {
                  const { name, type } = child;
                  return (
                    <TabsTrigger
                      key={name}
                      ref={name === activeName ? activeTabRef : undefined}
                      className="scroll-mx-8"
                      value={name}
                      onClick={() => setDisplayTarget(name)}
                    >
                      <Icon type={type} />
                      {[
                        "main",
                        "cooling",
                        "storage",
                        "process",
                        "workload",
                        "snapshot",
                      ].includes(name)
                        ? t(`pages.insights.${name}.title`, {
                            defaultValue: name,
                          })
                        : name}
                    </TabsTrigger>
                  );
                })}
              </TabsList>
            </ScrollArea>
            {/* Outside the scroll area, so it stays in view for every tab. */}
            <InsightHelp type={activeType} />
          </div>
        )}
        {gpuNamesHasError && (
          // Without names there are no GPU tabs to select, so the failure
          // sits with the tab list instead of inside a tab.
          <LoadFailure
            className="mt-2 ml-1 h-auto flex-row justify-start gap-3 text-left"
            message={t("shared.loadFailed")}
            onRetry={retryGpuNames}
          />
        )}
        {insightsChild.map(({ name: key, element }) => (
          <TabsContent key={key} value={key}>
            {element}
          </TabsContent>
        ))}
      </Tabs>
    )
  );
};
