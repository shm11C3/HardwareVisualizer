import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Area, AreaChart, CartesianGrid, XAxis, YAxis } from "recharts";
import type { CurveType } from "recharts/types/shape/Curve";
import {
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
} from "@/components/ui/chart";
import { chartConfig } from "@/consts/chart";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import { cn } from "@/lib/utils";
import type { LineGraphType } from "@/rspc/bindings";

export type GpuClockMetric = "core" | "memory";

const curveTypes = {
  default: "monotone",
  step: "step",
  linear: "linear",
  basis: "basis",
} satisfies Record<LineGraphType, CurveType>;

/** The hues the GPU Insights clock charts use for the same two metrics. */
const metricRgb = {
  core: "168, 85, 247",
  memory: "20, 184, 166",
} as const satisfies Record<GpuClockMetric, string>;

/** The axis top is rounded up to this, so it does not move with every sample. */
const AXIS_STEP_MHZ = 500;

const formatMhz = (value: unknown) =>
  typeof value === "number" ? `${value} MHz` : "—";

/** One clock of one GPU over the short window. Missing samples stay gaps. */
export const GpuClockChart = ({
  metric,
  history,
}: {
  metric: GpuClockMetric;
  history: (number | null)[];
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const label = t(`pages.performance.gpuClocks.${metric}`);
  const color = `rgb(${metricRgb[metric]})`;
  const data = useMemo(
    () =>
      Array.from({ length: chartConfig.historyLengthSec }, (_, index) => ({
        second: index - chartConfig.historyLengthSec + 1,
        clock: history.at(index - chartConfig.historyLengthSec) ?? null,
      })),
    [history],
  );
  const yMax =
    Math.ceil(
      Math.max(1, ...history.map((value) => value ?? 0)) / AXIS_STEP_MHZ,
    ) * AXIS_STEP_MHZ;

  return (
    <section
      className="flex h-40 min-w-0 flex-col"
      aria-label={label}
      data-testid={`performance-gpu-clock-${metric}`}
    >
      <p className="mb-1 flex items-center gap-1.5 font-mono text-[11px] text-muted-foreground tabular-nums">
        <i className="size-2 rounded-sm" style={{ backgroundColor: color }} />
        {label}
        <strong className="text-foreground">{formatMhz(history.at(-1))}</strong>
      </p>
      <ChartContainer
        config={{ clock: { label, color } }}
        className={cn(
          "aspect-auto min-h-0 w-full flex-1",
          settings.lineGraphBorder &&
            "rounded-xl border-2 border-slate-400 py-2 dark:border-zinc-600",
        )}
      >
        <AreaChart
          data={data}
          margin={{ top: 4, right: 8, bottom: 0, left: 0 }}
        >
          <CartesianGrid
            horizontal={settings.lineGraphShowScale}
            vertical={false}
          />
          <XAxis
            dataKey="second"
            hide={!settings.lineGraphShowScale}
            tickFormatter={(value) =>
              value === 0
                ? t("pages.performance.now")
                : t("pages.performance.secondsAgo", { seconds: -value })
            }
            ticks={[-chartConfig.historyLengthSec + 1, -30, 0]}
          />
          <YAxis
            domain={[0, yMax]}
            hide={!settings.lineGraphShowScale}
            width={48}
          />
          {settings.lineGraphShowTooltip && (
            <ChartTooltip
              content={
                <ChartTooltipContent
                  hideLabel
                  formatter={(value) => (
                    <div className="flex min-w-32 items-center justify-between gap-4">
                      <span className="text-muted-foreground">{label}</span>
                      <span className="font-mono font-medium tabular-nums">
                        {formatMhz(value)}
                      </span>
                    </div>
                  )}
                />
              }
            />
          )}
          <Area
            type={curveTypes[settings.lineGraphType]}
            dataKey="clock"
            stroke={color}
            strokeWidth={2}
            fill={
              settings.lineGraphFill
                ? `rgba(${metricRgb[metric]},0.12)`
                : "none"
            }
            connectNulls={false}
            isAnimationActive={false}
          />
        </AreaChart>
      </ChartContainer>
    </section>
  );
};
