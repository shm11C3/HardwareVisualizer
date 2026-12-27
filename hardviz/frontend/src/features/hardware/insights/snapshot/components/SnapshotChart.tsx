import { DatabaseIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { SingleLineChart } from "@/components/charts/LineChart";
import { LoadFailure } from "@/components/LoadFailure";
import type { ChartConfig } from "@/components/ui/chart";
import { Skeleton } from "@/components/ui/skeleton";
import {
  type SnapshotAxis,
  snapshotAxisUnit,
} from "@/features/hardware/insights/model/snapshotAxis";
import type { ClientSettings_Serialize as ClientSettings } from "@/rspc/bindings";
import type { ChartDataType, GpuDataType } from "@/types/chart";
import { snapshotAxisLabel, snapshotAxisSeriesName } from "./snapshotAxisLabel";

interface SnapshotChartProps {
  labels: string[];
  chartData: (number | null)[];
  /** The axis `chartData` was read for. */
  axis: SnapshotAxis;
  settings: ClientSettings;
  loading?: boolean;
  /** The read failed. Distinct from an empty result. */
  hasError?: boolean;
  onRetry?: () => void;
}

type SeriesKey = ChartDataType | GpuDataType | "power";

/** The series colour key, matching the Hardware Insight charts' colours. */
const seriesKey = (axis: SnapshotAxis): SeriesKey => {
  if (axis.kind === "gpu") {
    return axis.dataType;
  }
  switch (snapshotAxisUnit(axis)) {
    case "temperature":
      return "temp";
    case "watt":
      return "power";
    default:
      return axis.hardwareType === "memory" ? "memory" : "cpu";
  }
};

const seriesColor = (key: SeriesKey, settings: ClientSettings): string => {
  switch (key) {
    case "cpu":
      return settings.lineGraphColor.cpu;
    case "memory":
      return settings.lineGraphColor.memory;
    case "gpu":
    case "usage":
      return "92, 193, 99";
    case "temp":
      return "254, 192, 57";
    case "power":
      return "245, 158, 11";
    case "dedicatedMemory":
      return "87, 151, 255";
    case "coreClock":
      return "168, 85, 247";
    case "memoryClock":
      return "20, 184, 166";
  }
};

/**
 * Percentages and temperatures keep the fixed scale the Hardware Insight
 * charts use; watts, gigabytes and megahertz have no fixed ceiling, so they
 * scale to the largest value shown.
 */
const valueRange = (
  axis: SnapshotAxis,
  chartData: (number | null)[],
  temperatureUnit: "C" | "F",
): [number, number] => {
  switch (snapshotAxisUnit(axis)) {
    case "percent":
      return [0, 100];
    case "temperature":
      return temperatureUnit === "C" ? [0, 100] : [0, 220];
    default: {
      const largest = Math.max(
        ...chartData.flatMap((value) => (value == null ? [] : [value])),
        0,
      );
      return [0, Math.max(1, Math.ceil(largest * 1.1))];
    }
  }
};

export const SnapshotChart = ({
  labels,
  chartData,
  axis,
  settings,
  loading = false,
  hasError = false,
  onRetry,
}: SnapshotChartProps) => {
  const { t } = useTranslation();

  if (loading) {
    return (
      <div className="flex h-[400px] items-center justify-center">
        <div className="w-full space-y-4 text-center">
          <Skeleton className="h-[300px] w-full" />
          <Skeleton className="mx-auto h-4 w-48" />
        </div>
      </div>
    );
  }

  if (hasError) {
    return (
      <LoadFailure
        className="h-[400px]"
        message={t("shared.loadFailed")}
        onRetry={onRetry}
      />
    );
  }

  if (!chartData.some((d) => d !== null)) {
    return (
      <div className="flex h-[400px] items-center justify-center">
        <div className="space-y-2 text-center">
          <DatabaseIcon className="mx-auto h-12 w-12 text-muted-foreground" />
          <p className="font-medium">No data available</p>
          <p className="text-sm text-muted-foreground">
            Try adjusting your time range or filters
          </p>
        </div>
      </div>
    );
  }

  const key = seriesKey(axis);
  const chartConfig = {
    [key]: {
      label: snapshotAxisLabel(axis, t),
      color: seriesColor(key, settings),
    },
  } satisfies ChartConfig;

  return (
    <SingleLineChart
      labels={labels}
      chartData={chartData}
      dataType={key}
      chartConfig={chartConfig}
      border={false}
      size="lg"
      lineGraphMix={false}
      lineGraphShowScale={true}
      lineGraphShowTooltip={true}
      lineGraphType={settings.lineGraphType}
      lineGraphShowLegend={false}
      dataKey={snapshotAxisSeriesName(axis, t, settings.temperatureUnit)}
      range={valueRange(axis, chartData, settings.temperatureUnit)}
    />
  );
};
