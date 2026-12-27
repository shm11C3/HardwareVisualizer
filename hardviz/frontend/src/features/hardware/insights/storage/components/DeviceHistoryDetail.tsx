import { type ReactNode, useMemo } from "react";
import { useTranslation } from "react-i18next";
import {
  Bar,
  BarChart,
  CartesianGrid,
  Line,
  LineChart,
  ReferenceDot,
  XAxis,
  YAxis,
} from "recharts";
import {
  type ChartConfig,
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
} from "@/components/ui/chart";
import {
  type CounterSignal,
  counterChange,
  counterSignals,
  currentValueSignals,
  type DailyPoint,
  dailySeries,
  dailyWrites,
  reportedSignals,
  type StorageSignal,
  signalValue,
  WEAR_LIMIT_PERCENT,
  type WearChart as WearChartModel,
  warningSince,
  wearChart,
  wearChartDomain,
} from "@/features/hardware/insights/storage/model/storageHistory";
import { cn } from "@/lib/utils";
import type {
  StorageHealthDeviceHistory_Serialize as StorageHealthDeviceHistory,
  StorageHealthRecord_Serialize as StorageHealthRecord,
  StorageWarningLevel,
} from "@/rspc/bindings";
import {
  PROJECTION_COLOR,
  PROJECTION_DASH,
  ProjectionLegend,
} from "./ProjectionLegend";

type Range = { since: string; until: string };

const BYTES_PER_GB = 1_000_000_000;
const BYTES_PER_TB = 1_000_000_000_000;

/**
 * Decimal units, the ones drive makers state endurance (TBW) in, so the
 * total reads against the drive's rating.
 */
export const formatWrittenBytes = (bytes: number) =>
  bytes >= BYTES_PER_TB
    ? `${(bytes / BYTES_PER_TB).toFixed(1)} TB`
    : `${Math.round(bytes / BYTES_PER_GB).toLocaleString()} GB`;

export const formatSignalValue = (signal: StorageSignal, value: number) => {
  switch (signal) {
    case "hostWritesBytes":
      return formatWrittenBytes(value);
    case "percentageUsed":
    case "availableSparePercent":
      return `${Math.round(value)}%`;
    case "powerOnHours":
      return `${Math.round(value).toLocaleString()} h`;
    default:
      return Math.round(value).toLocaleString();
  }
};

const warningCellClass: Record<StorageWarningLevel, string> = {
  none: "bg-emerald-500/70",
  unknown: "bg-zinc-400/60",
  warning: "bg-amber-500",
  critical: "bg-red-500",
};

/**
 * One cell per local date, coloured by that day's warning level. A date the
 * app did not run on stays an outlined empty cell, never a colour (DP-02).
 */
const StatusStrip = ({
  records,
  since,
  until,
}: { records: StorageHealthRecord[] } & Range) => {
  const { t } = useTranslation();
  const cells = useMemo(() => {
    const byDate = new Map(records.map((record) => [record.date, record]));
    return dailySeries(records, "percentageUsed", since, until).map(
      ({ date }) => ({ date, level: byDate.get(date)?.warningLevel ?? null }),
    );
  }, [records, since, until]);

  return (
    <div className="flex h-3 w-full overflow-hidden rounded-sm">
      {cells.map(({ date, level }) => (
        <div
          key={date}
          title={`${date}: ${
            level
              ? t(
                  `pages.dashboard.storageHealth.status.${level === "none" ? "good" : level}`,
                )
              : t("pages.insights.storage.noRecord")
          }`}
          className={cn(
            "h-full flex-1",
            level
              ? warningCellClass[level]
              : "border-y border-dashed border-zinc-400/50",
          )}
        />
      ))}
    </div>
  );
};

const ChartCard = ({
  title,
  value,
  children,
}: {
  title: string;
  value: string;
  children: ReactNode;
}) => (
  <div className="rounded-xl border p-3">
    <div className="mb-1 flex items-baseline justify-between">
      <h4 className="text-sm font-medium">{title}</h4>
      <span className="text-sm text-muted-foreground tabular-nums">
        {value}
      </span>
    </div>
    {children}
  </div>
);

const CHART_HEIGHT = 140;
const CHART_MARGIN = { top: 4, right: 8, bottom: 0, left: 0 };

type DotProps = { cx?: number; cy?: number; index: number };

/**
 * A day with a value between two days without one. A line has nothing to
 * join it to, so it is drawn as a dot or it would not show at all.
 */
const isIsolated = (data: DailyPoint[], index: number) =>
  data[index]?.value != null &&
  data[index - 1]?.value == null &&
  data[index + 1]?.value == null;

/**
 * Storage Wear is reported in whole percent, so the line steps rather than
 * slopes between the days it moved. The projected line is a straight fit, so
 * its values are shown to one decimal.
 */
const WearChart = ({ chart }: { chart: WearChartModel }) => {
  const { t } = useTranslation();
  const config = {
    value: {
      label: t("pages.insights.storage.signals.percentageUsed"),
      color: "hsl(var(--chart-1))",
    },
    projected: {
      label: t("pages.insights.storage.capacity.projected"),
      color: PROJECTION_COLOR,
    },
  } satisfies ChartConfig;
  const data = chart.points;
  return (
    <ChartContainer
      config={config}
      className="w-full"
      style={{ height: CHART_HEIGHT }}
    >
      <LineChart data={data} margin={CHART_MARGIN}>
        <CartesianGrid vertical={false} strokeDasharray="3 3" />
        <XAxis dataKey="date" tickLine={false} minTickGap={48} fontSize={11} />
        <YAxis
          width={44}
          tickLine={false}
          fontSize={11}
          domain={wearChartDomain(data)}
          allowDecimals={false}
          tickFormatter={(value: number) => `${value}%`}
        />
        <ChartTooltip
          content={
            <ChartTooltipContent
              formatter={(value, name) => (
                <div className="flex w-full items-center justify-between gap-3">
                  <span className="text-muted-foreground">
                    {name === "projected"
                      ? config.projected.label
                      : config.value.label}
                  </span>
                  <span className="font-mono tabular-nums">
                    {name === "projected"
                      ? `${Number(value).toFixed(1)}%`
                      : `${String(value)}%`}
                  </span>
                </div>
              )}
            />
          }
        />
        <Line
          type="stepAfter"
          dataKey="value"
          stroke="var(--color-value)"
          strokeWidth={1.75}
          dot={({ cx, cy, index }: DotProps) =>
            isIsolated(data, index) && cx != null && cy != null ? (
              <circle
                key={index}
                cx={cx}
                cy={cy}
                r={2}
                fill="var(--color-value)"
              />
            ) : (
              <g key={index} />
            )
          }
          connectNulls={false}
          isAnimationActive={false}
        />
        {chart.projected && (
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
        {chart.limitDate != null && (
          <ReferenceDot
            x={chart.limitDate}
            y={WEAR_LIMIT_PERCENT}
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

const DailyWritesChart = ({ data }: { data: DailyPoint[] }) => {
  const { t } = useTranslation();
  const config = {
    value: {
      label: t("pages.insights.storage.dailyWrites"),
      color: "hsl(var(--chart-2))",
    },
  } satisfies ChartConfig;
  return (
    <ChartContainer
      config={config}
      className="w-full"
      style={{ height: CHART_HEIGHT }}
    >
      <BarChart data={data} margin={CHART_MARGIN} barCategoryGap={0}>
        <CartesianGrid vertical={false} strokeDasharray="3 3" />
        <XAxis dataKey="date" tickLine={false} minTickGap={48} fontSize={11} />
        <YAxis
          width={52}
          tickLine={false}
          fontSize={11}
          tickFormatter={(value: number) => formatWrittenBytes(value)}
        />
        <ChartTooltip
          content={
            <ChartTooltipContent
              formatter={(value) =>
                typeof value === "number"
                  ? formatWrittenBytes(value)
                  : String(value)
              }
            />
          }
        />
        <Bar
          dataKey="value"
          fill="var(--color-value)"
          isAnimationActive={false}
        />
      </BarChart>
    </ChartContainer>
  );
};

/** The average over the days a daily amount is known for. */
const averageOf = (points: DailyPoint[]) => {
  const known = points.flatMap(({ value }) => (value == null ? [] : [value]));
  return known.length > 0
    ? known.reduce((sum, value) => sum + value, 0) / known.length
    : null;
};

const CounterRows = ({
  records,
  signals,
}: {
  records: StorageHealthRecord[];
  signals: CounterSignal[];
}) => {
  const { t } = useTranslation();
  return (
    <dl className="grid grid-cols-[minmax(0,1fr)_auto] gap-x-4 gap-y-1 text-sm">
      {signals.map((signal) => {
        const change = counterChange(records, signal);
        if (!change) return null;
        const rose = change.increaseDates.length > 0;
        return (
          <div key={signal} className="contents">
            <dt className="text-muted-foreground">
              {t(`pages.insights.storage.signals.${signal}`)}
              {rose && (
                <span
                  className="ml-2 text-xs text-red-500"
                  title={change.increaseDates.join(", ")}
                >
                  ▲ {change.increaseDates.at(-1)}
                </span>
              )}
            </dt>
            <dd
              className={cn(
                "text-right tabular-nums",
                rose && "text-red-600 dark:text-red-400",
              )}
            >
              {rose
                ? `${change.first.toLocaleString()} → ${change.last.toLocaleString()}`
                : change.last.toLocaleString()}
            </dd>
          </div>
        );
      })}
    </dl>
  );
};

/**
 * One device's history: daily status, how fast it wears and how much the
 * host writes to it, the latest values of the slow-moving signals, and its
 * counters. Only signals the device reports in the period are shown; the
 * rest are listed as not reported rather than drawn as zero.
 */
export const DeviceHistoryDetail = ({
  history,
  since,
  until,
}: {
  history: StorageHealthDeviceHistory;
} & Range) => {
  const { t } = useTranslation();
  const { records } = history;
  const reported = reportedSignals(records);
  const currentValues = currentValueSignals.filter((signal) =>
    reported.includes(signal),
  );
  const counters = counterSignals.filter((signal) => reported.includes(signal));
  const notReported = (
    ["percentageUsed", ...currentValueSignals, ...counterSignals] as const
  ).filter((signal) => !reported.includes(signal));
  const latest = records[records.length - 1];
  const latestValue = (signal: StorageSignal) =>
    [...records]
      .reverse()
      .map((record) => signalValue(record, signal))
      .find((value) => value != null) ?? null;
  const firstWarning = warningSince(records);
  const wear = reported.includes("percentageUsed")
    ? wearChart(
        dailySeries(records, "percentageUsed", since, until),
        history.isActive,
      )
    : null;
  const writes = reported.includes("hostWritesBytes")
    ? dailyWrites(records, since, until)
    : null;
  const averageWrites = writes ? averageOf(writes) : null;
  const latestWear = latestValue("percentageUsed");

  return (
    <div className="space-y-3">
      <div className="space-y-1">
        <p className="text-xs text-muted-foreground">
          {t("pages.insights.storage.dailyStatus")}
        </p>
        <StatusStrip records={records} since={since} until={until} />
        {latest.warningLevel !== "none" && latest.warningReasons.length > 0 && (
          <p className="text-xs text-amber-600 dark:text-amber-400">
            {firstWarning &&
              `${t("pages.insights.storage.since", { date: firstWarning.date })}: `}
            {latest.warningReasons.join(", ")}
          </p>
        )}
      </div>

      {(wear || writes) && (
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
          {wear && (
            <ChartCard
              title={t("pages.insights.storage.signals.percentageUsed")}
              value={latestWear != null ? `${Math.round(latestWear)}%` : "—"}
            >
              <WearChart chart={wear} />
              {wear.projected && (
                <ProjectionLegend
                  limitLabel={
                    wear.limitDate != null
                      ? t("pages.insights.storage.wearReachesLimit")
                      : null
                  }
                  testId="storage-wear-projection-legend"
                />
              )}
            </ChartCard>
          )}
          {writes && (
            <ChartCard
              title={t("pages.insights.storage.dailyWrites")}
              value={
                averageWrites != null
                  ? t("pages.insights.storage.averagePerDay", {
                      value: formatWrittenBytes(averageWrites),
                    })
                  : "—"
              }
            >
              <DailyWritesChart data={writes} />
            </ChartCard>
          )}
        </div>
      )}

      {currentValues.length > 0 && (
        <dl className="flex flex-wrap gap-x-6 gap-y-1 text-sm">
          {currentValues.map((signal) => {
            const value = latestValue(signal);
            return (
              <div key={signal} className="flex gap-2">
                <dt className="text-muted-foreground">
                  {t(`pages.insights.storage.signals.${signal}`)}
                </dt>
                <dd className="tabular-nums">
                  {value != null ? formatSignalValue(signal, value) : "—"}
                </dd>
              </div>
            );
          })}
        </dl>
      )}

      {counters.length > 0 && (
        <div className="rounded-xl border p-3">
          <div className="mb-2 flex items-baseline justify-between">
            <h4 className="text-sm font-medium">
              {t("pages.insights.storage.counters")}
            </h4>
            <span className="text-xs text-muted-foreground">
              <span className="text-red-500">▲</span>{" "}
              {t("pages.insights.storage.counterRose")}
            </span>
          </div>
          <CounterRows records={records} signals={counters} />
        </div>
      )}

      {notReported.length > 0 && (
        <p className="text-xs text-muted-foreground">
          {t("pages.insights.storage.notReported", {
            signals: notReported
              .map((signal) => t(`pages.insights.storage.signals.${signal}`))
              .join(", "),
          })}
        </p>
      )}
    </div>
  );
};
