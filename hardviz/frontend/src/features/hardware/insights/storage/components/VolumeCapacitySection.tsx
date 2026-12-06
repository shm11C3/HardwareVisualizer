import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  CartesianGrid,
  Line,
  LineChart,
  ReferenceDot,
  XAxis,
  YAxis,
} from "recharts";
import { ActionFailure } from "@/components/ActionFailure";
import { LoadFailure } from "@/components/LoadFailure";
import { Button } from "@/components/ui/button";
import {
  type ChartConfig,
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
} from "@/components/ui/chart";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { useVolumeCapacityHistory } from "@/features/hardware/insights/storage/hooks/useVolumeCapacityHistory";
import {
  type CapacityChartRange,
  type CapacityVolume,
  chartPoints,
  isIsolatedPoint,
  latestUsedBytes,
  projectionEnd,
  rangeBounds,
  usedPercent,
} from "@/features/hardware/insights/storage/model/volumeCapacity";
import {
  type CapacityPeriod,
  capacityPeriodDays,
  capacityPeriods,
  isCapacityPeriod,
} from "@/features/hardware/insights/storage/types";
import {
  useDatabaseConversionSettings,
  useOffersDatabaseConversionSettings,
} from "@/hooks/navigation/useDatabaseConversionSettings";
import { useTauriStore } from "@/hooks/tauri/useTauriStore";
import { formatDecimalBytes } from "@/lib/formatter";

const DEFAULT_PERIOD: CapacityPeriod = "30d";
const CHART_HEIGHT = 140;
const CHART_MARGIN = { top: 4, right: 8, bottom: 0, left: 0 };
/**
 * The projected line is grey and dotted, so it does not read as recorded
 * data: the recorded line is broken into dashes wherever the PC slept.
 */
const PROJECTION_COLOR = "var(--muted-foreground)";
const PROJECTION_DASH = "0.5 5";

type DotProps = { cx?: number; cy?: number; index: number };

const formatDateKey = (time: number) =>
  new Date(time).toISOString().slice(0, 10);

/** A sample instant in local time, to the minute the sampler runs on. */
const formatInstant = (time: number) =>
  new Date(time).toLocaleString(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  });

/**
 * Sample instants read in local time; record points sit at their date's
 * UTC midnight, so they read back as the date.
 */
const axisFormatter = (range: CapacityChartRange) => {
  if (range.kind === "records") return formatDateKey;
  const withinOneDay = range.to - range.from <= 24 * 60 * 60 * 1000;
  return (time: number) =>
    new Date(time).toLocaleString(
      undefined,
      withinOneDay
        ? { hour: "2-digit", minute: "2-digit" }
        : { month: "numeric", day: "numeric" },
    );
};

const tooltipFormatter = (range: CapacityChartRange) =>
  range.kind === "records" ? formatDateKey : formatInstant;

/** The shown period, reaching past now when the volume draws a projection. */
const axisDomain = (
  range: CapacityChartRange,
  projected: boolean,
): [number, number] => {
  const [start, end] = rangeBounds(range);
  return [start, projected ? projectionEnd(range) : end];
};

const VolumeCapacityChart = ({
  volume,
  range,
}: {
  volume: CapacityVolume;
  range: CapacityChartRange;
}) => {
  const { t } = useTranslation();
  const config = {
    used: {
      label: t("pages.insights.storage.capacity.used"),
      color: "hsl(var(--chart-2))",
    },
    projected: {
      label: t("pages.insights.storage.capacity.projected"),
      color: PROJECTION_COLOR,
    },
  } satisfies ChartConfig;
  const { projection } = volume;
  const data = chartPoints(volume);

  return (
    <ChartContainer
      config={config}
      className="w-full"
      style={{ height: CHART_HEIGHT }}
    >
      <LineChart data={data} margin={CHART_MARGIN}>
        <CartesianGrid vertical={false} strokeDasharray="3 3" />
        <XAxis
          dataKey="time"
          type="number"
          scale="time"
          domain={axisDomain(range, projection != null)}
          tickFormatter={axisFormatter(range)}
          tickLine={false}
          minTickGap={48}
          fontSize={11}
        />
        <YAxis
          width={64}
          tickLine={false}
          fontSize={11}
          domain={[0, volume.totalBytes]}
          tickFormatter={(value: number) => formatDecimalBytes(value)}
        />
        <ChartTooltip
          content={
            <ChartTooltipContent
              labelFormatter={(_, payload) => {
                const time = payload[0]?.payload?.["time"];
                return typeof time === "number"
                  ? tooltipFormatter(range)(time)
                  : "";
              }}
              formatter={(value, name) => (
                <div className="flex w-full items-center justify-between gap-3">
                  <span className="text-muted-foreground">
                    {name === "projected"
                      ? config.projected.label
                      : config.used.label}
                  </span>
                  <span className="font-mono tabular-nums">
                    {formatDecimalBytes(Number(value))}
                  </span>
                </div>
              )}
            />
          }
        />
        <Line
          type="linear"
          dataKey="used"
          stroke="var(--color-used)"
          strokeWidth={1.75}
          dot={({ cx, cy, index }: DotProps) =>
            isIsolatedPoint(data, index) && cx != null && cy != null ? (
              <circle
                key={index}
                cx={cx}
                cy={cy}
                r={2}
                fill="var(--color-used)"
              />
            ) : (
              <g key={index} />
            )
          }
          connectNulls={false}
          isAnimationActive={false}
        />
        {projection != null && (
          <Line
            type="linear"
            dataKey="projected"
            stroke="var(--color-projected)"
            strokeWidth={2}
            strokeLinecap="round"
            strokeDasharray={PROJECTION_DASH}
            dot={false}
            connectNulls
            isAnimationActive={false}
          />
        )}
        {projection?.reachesTotal && (
          <ReferenceDot
            x={projection.to.time}
            y={projection.to.used}
            r={3}
            fill="var(--color-projected)"
            stroke="none"
            ifOverflow="visible"
          />
        )}
      </LineChart>
    </ChartContainer>
  );
};

/**
 * Names the dashed line a projection of the recent trend, never a
 * prediction, and the dot where it reaches the total size.
 */
const ProjectionLegend = ({ reachesTotal }: { reachesTotal: boolean }) => {
  const { t } = useTranslation();
  return (
    <div
      className="mt-1 flex flex-wrap gap-x-4 text-xs text-muted-foreground"
      data-testid="volume-capacity-projection-legend"
    >
      <span className="inline-flex items-center gap-1.5">
        <svg width="16" height="2" aria-hidden="true">
          <line
            x1="0"
            y1="1"
            x2="16"
            y2="1"
            stroke={PROJECTION_COLOR}
            strokeWidth="2"
            strokeLinecap="round"
            strokeDasharray={PROJECTION_DASH}
          />
        </svg>
        {t("pages.insights.storage.capacity.projected")}
      </span>
      {reachesTotal && (
        <span className="inline-flex items-center gap-1.5">
          <svg width="6" height="6" aria-hidden="true">
            <circle cx="3" cy="3" r="3" fill={PROJECTION_COLOR} />
          </svg>
          {t("pages.insights.storage.capacity.reachesTotal")}
        </span>
      )}
    </div>
  );
};

const lastRecordedText = (lastRecorded: CapacityVolume["lastRecorded"]) => {
  if (lastRecorded == null) return null;
  return lastRecorded.kind === "instant"
    ? formatInstant(Date.parse(lastRecorded.at))
    : lastRecorded.date;
};

const VolumeCapacityCard = ({
  volume,
  range,
}: {
  volume: CapacityVolume;
  range: CapacityChartRange;
}) => {
  const { t } = useTranslation();
  const used = latestUsedBytes(volume.points);
  const lastRecorded = lastRecordedText(volume.lastRecorded);

  return (
    <div className="rounded-xl border p-3" data-testid="volume-capacity-card">
      <div className="mb-1 flex flex-wrap items-baseline justify-between gap-x-3">
        <h4 className="text-sm font-medium">
          {volume.mountPoint}
          {!volume.isCurrent && lastRecorded != null && (
            <span className="ml-2 text-xs font-normal text-muted-foreground">
              {t("pages.insights.storage.capacity.lastRecorded", {
                date: lastRecorded,
              })}
            </span>
          )}
        </h4>
        {used != null && (
          <span className="text-sm text-muted-foreground tabular-nums">
            {t("pages.insights.storage.capacity.usedOfTotal", {
              used: formatDecimalBytes(used),
              total: formatDecimalBytes(volume.totalBytes),
              percent: usedPercent(used, volume.totalBytes),
            })}
          </span>
        )}
      </div>
      <VolumeCapacityChart volume={volume} range={range} />
      {volume.projection != null && (
        <ProjectionLegend reachesTotal={volume.projection.reachesTotal} />
      )}
    </div>
  );
};

// Its own component so conversion support is read only while this state shows.
const NeedsNativeDatabaseNotice = () => {
  const { t } = useTranslation();
  const openConversionSettings = useDatabaseConversionSettings();
  const offersConversion = useOffersDatabaseConversionSettings();

  return (
    <div
      className="flex flex-wrap items-center gap-x-3 text-sm text-muted-foreground"
      data-testid="volume-capacity-needs-native-database"
    >
      <span>{t("pages.insights.storage.capacity.needsNativeDatabase")}</span>
      {offersConversion && (
        <Button
          type="button"
          variant="link"
          className="h-auto p-0"
          onClick={openConversionSettings}
        >
          {t("pages.insights.storage.capacity.openSettings")}
        </Button>
      )}
    </div>
  );
};

/**
 * The Storage tab's capacity section: one chart of used space per fixed
 * volume, apart from the device rows because a volume is not a device.
 * Its period is its own, since capacity is sampled every 10 minutes and
 * reads 24 hours and 7 days that daily Storage Health Records cannot.
 */
export const VolumeCapacitySection = ({
  retentionDays,
}: {
  retentionDays: number;
}) => {
  const { t } = useTranslation();
  const [period, setPeriod, periodPending] = useTauriStore<CapacityPeriod>(
    "storageCapacityPeriod",
    DEFAULT_PERIOD,
  );
  const [periodSaveFailed, setPeriodSaveFailed] = useState(false);
  const selected = isCapacityPeriod(period) ? period : DEFAULT_PERIOD;
  const { state, retry } = useVolumeCapacityHistory(
    capacityPeriodDays(selected, retentionDays),
  );

  if (periodPending) return null;

  return (
    <section className="space-y-3" data-testid="volume-capacity-section">
      <div className="flex items-start justify-between gap-3">
        <div>
          <h3 className="text-base font-semibold">
            {t("pages.insights.storage.capacity.title")}
          </h3>
          <p className="text-xs text-muted-foreground">
            {t("pages.insights.storage.capacity.description")}
          </p>
        </div>
        <div className="flex flex-col items-end gap-1">
          <Select
            value={selected}
            onValueChange={(next) => {
              if (!isCapacityPeriod(next)) return;
              setPeriod(next)
                .then(() => setPeriodSaveFailed(false))
                .catch((error) => {
                  console.error(
                    "Failed to save the volume capacity period",
                    error,
                  );
                  setPeriodSaveFailed(true);
                });
            }}
          >
            <SelectTrigger
              className="w-[180px]"
              data-testid="volume-capacity-period-select"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {capacityPeriods.map((value) => (
                <SelectItem key={value} value={value}>
                  {t(`pages.insights.storage.capacity.periods.${value}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {periodSaveFailed && (
            <ActionFailure message={t("shared.settingWriteFailed")} />
          )}
        </div>
      </div>

      {state.status === "loading" && <Skeleton className="h-40 w-full" />}
      {state.status === "failed" && (
        <LoadFailure message={t("shared.loadFailed")} onRetry={retry} />
      )}
      {state.status === "needsNativeDatabase" && <NeedsNativeDatabaseNotice />}
      {state.status === "loaded" && state.volumes.length === 0 && (
        <p className="text-sm text-muted-foreground">
          {t("pages.insights.storage.capacity.noHistory")}
        </p>
      )}
      {state.status === "loaded" && state.volumes.length > 0 && (
        <div className="grid gap-3 lg:grid-cols-2">
          {state.volumes.map((volume) => (
            <VolumeCapacityCard
              key={volume.volumeId}
              volume={volume}
              range={state.range}
            />
          ))}
        </div>
      )}
    </section>
  );
};
