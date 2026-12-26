import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { SingleLineChart } from "@/components/charts/LineChart";
import { LoadFailure } from "@/components/LoadFailure";
import type { ChartConfig } from "@/components/ui/chart";
import type { archivePeriods } from "@/features/hardware/consts/chart";
import { useHardwareInfoAtom } from "@/features/hardware/hooks/useHardwareInfoAtom";
import { useInsightChart } from "@/features/hardware/insights/hooks/useInsightChart";
import type { DataStats } from "@/features/hardware/types/hardwareDataType";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import type { DataArchiveHardwareType } from "@/rspc/bindings";
import type { GpuDataType } from "@/types/chart";

export const InsightChart = ({
  hardwareType,
  period,
  dataStats,
  offset,
}: {
  hardwareType: DataArchiveHardwareType;
  period: (typeof archivePeriods)[number];
  dataStats: DataStats;
  offset: number;
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const { labels, chartData, hasData, hasError, retry } = useInsightChart({
    hardwareType,
    dataStats,
    period,
    offset,
  });

  const isTemperature = hardwareType === "cpuTemperature";
  const isPower = hardwareType.endsWith("Power");
  const powerLabels = {
    cpuPower: t("pages.performance.power.cpu"),
    gpuPower: t("pages.performance.power.gpu"),
    anePower: t("pages.performance.power.ane"),
    packagePower: t("pages.performance.power.package"),
  } as const;
  const powerLabel = isPower
    ? powerLabels[hardwareType as keyof typeof powerLabels]
    : powerLabels.packagePower;
  const dataType: "cpu" | "memory" | "temp" | "power" = isTemperature
    ? "temp"
    : isPower
      ? "power"
      : hardwareType === "cpu"
        ? "cpu"
        : "memory";
  const chartConfig: Record<
    "cpu" | "memory" | "temp" | "power",
    { label: string; color: string }
  > = {
    cpu: {
      label: "CPU",
      color: settings.lineGraphColor.cpu,
    },
    memory: {
      label: "RAM",
      color: settings.lineGraphColor.memory,
    },
    temp: {
      label: "CPU",
      color: "254, 192, 57",
    },
    power: {
      label: powerLabel,
      color: "245, 158, 11",
    },
  } satisfies ChartConfig;

  if (hasError) {
    return <LoadFailure message={t("shared.loadFailed")} onRetry={retry} />;
  }

  if ((isTemperature || isPower) && !hasData) {
    return (
      <div className="flex h-full w-full items-center justify-center">
        <span className="text-muted-foreground">
          {t("pages.insights.noDataForPeriod")}
        </span>
      </div>
    );
  }

  return (
    <div className="h-full w-full">
      <SingleLineChart
        className="mt-5"
        labels={labels}
        chartData={chartData}
        dataType={dataType}
        chartConfig={chartConfig}
        border={false}
        size="lg"
        lineGraphMix={false}
        lineGraphShowScale={true}
        lineGraphShowTooltip={true}
        lineGraphType={settings.lineGraphType}
        lineGraphShowLegend={false}
        dataKey={
          isTemperature
            ? `CPU ${t("shared.temperature.full")} (${settings.temperatureUnit === "C" ? "°C" : "°F"})`
            : isPower
              ? `${powerLabel} (W)`
              : `${t("shared.usage")} (%)`
        }
        range={
          isTemperature
            ? settings.temperatureUnit === "C"
              ? [0, 100]
              : [0, 220]
            : isPower
              ? [
                  0,
                  Math.max(
                    10,
                    Math.ceil(
                      Math.max(
                        ...chartData.flatMap((value) =>
                          value == null ? [] : [value],
                        ),
                        0,
                      ) * 1.1,
                    ),
                  ),
                ]
              : [0, 100]
        }
      />
    </div>
  );
};

export const GpuInsightChart = ({
  dataType,
  period,
  dataStats,
  offset,
  gpuName,
}: {
  dataType: GpuDataType;
  period: (typeof archivePeriods)[number];
  dataStats: DataStats;
  offset: number;
  gpuName: string;
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const { hardwareInfo } = useHardwareInfoAtom();
  const { labels, chartData, hasError, retry } = useInsightChart({
    hardwareType: "gpu",
    dataStats,
    dataType,
    period,
    offset,
    gpuName,
  });

  const chartConfig: Record<GpuDataType, { label: string; color: string }> = {
    usage: {
      label: "GPU",
      color: "92, 193, 99",
    },
    dedicatedMemory: {
      label: "GPU",
      color: "87, 151, 255",
    },
    temp: {
      label: "GPU",
      color: "254, 192, 57",
    },
    coreClock: {
      label: "GPU",
      color: "168, 85, 247",
    },
    memoryClock: {
      label: "GPU",
      color: "20, 184, 166",
    },
  } satisfies ChartConfig;

  const maxDedicatedGpuMemory = useMemo(() => {
    const max =
      hardwareInfo.gpus?.reduce((acc, gpu) => {
        const matches = [
          ...gpu.memorySizeDedicated.matchAll(/(\d+(\.\d+)?|\D+)/g),
        ];

        if (matches.length < 2) {
          return acc;
        }

        const value = Number.parseFloat(matches[0][0]);
        const unit = matches[1][0].trim();

        return Math.max(
          acc,
          Number.parseFloat(
            (
              value * (unit === "GB" ? 1 : unit === "MB" ? 0.001 : 0.000001)
            ).toFixed(1),
          ),
        );
      }, 0) ?? 0;

    // Treat less than 1 GB as 1GB
    if (max < 1) {
      return 1;
    }
    // Round up the maximum value to the nearest integer to ensure proper grid alignment in the chart.
    return Math.ceil(max);
  }, [hardwareInfo.gpus]);

  if (hasError) {
    return <LoadFailure message={t("shared.loadFailed")} onRetry={retry} />;
  }

  if (chartData.every((v) => v == null)) {
    return (
      <div className="flex h-full w-full items-center justify-center">
        <span className="text-muted-foreground">
          {t("pages.insights.noDataForPeriod")}
        </span>
      </div>
    );
  }

  return (
    <div className="h-full w-full">
      <SingleLineChart
        className="mt-5"
        labels={labels}
        chartData={chartData}
        dataType={dataType}
        chartConfig={chartConfig}
        border={false}
        size="lg"
        lineGraphMix={false}
        lineGraphShowScale={true}
        lineGraphShowTooltip={true}
        lineGraphType={settings.lineGraphType}
        lineGraphShowLegend={false}
        dataKey={
          {
            usage: `GPU ${t("shared.usage")} (%)`,
            temp: `GPU ${t("shared.temperature.full")} (${settings.temperatureUnit === "C" ? "°C" : "°F"})`,
            dedicatedMemory: `${t("shared.memorySizeDedicatedUsage")} (GB)`,
            coreClock: `${t("shared.coreClockSpeed")} (MHz)`,
            memoryClock: `${t("shared.memoryClockSpeed")} (MHz)`,
          }[dataType]
        }
        range={(() => {
          switch (dataType) {
            case "dedicatedMemory":
              return [0, maxDedicatedGpuMemory];
            case "coreClock":
            case "memoryClock": {
              // Clocks have no fixed ceiling, so scale to the shown values.
              const largest = Math.max(...chartData.map((v) => v ?? 0));
              return [0, Math.max(100, Math.ceil((largest * 1.1) / 100) * 100)];
            }
            case "temp":
              return settings.temperatureUnit === "C" ? [0, 100] : [0, 220];
            default:
              return [0, 100];
          }
        })()}
      />
    </div>
  );
};
