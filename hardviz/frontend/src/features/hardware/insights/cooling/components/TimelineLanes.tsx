import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Area,
  Bar,
  CartesianGrid,
  ComposedChart,
  Line,
  ReferenceArea,
  ReferenceLine,
  XAxis,
  YAxis,
} from "recharts";
import {
  type ChartConfig,
  ChartContainer,
  ChartTooltip,
} from "@/components/ui/chart";
import type { AmbientLaneRow } from "@/features/hardware/insights/cooling/model/ambientTimeline";
import type { TimelineBaselines } from "@/features/hardware/insights/cooling/model/baselinePeriods";
import {
  type FanLaneRow,
  type FanSeries,
  fanColor,
  fanDataKey,
} from "@/features/hardware/insights/cooling/model/fanTimeline";
import type { HardwareChangeMarker } from "@/features/hardware/insights/cooling/model/hardwareChanges";
import {
  type BaselineBand,
  hasRecordedLoad,
  type ThermalTimelineRow,
} from "@/features/hardware/insights/cooling/model/thermalTimeline";
import type {
  HardwareChange_Serialize as HardwareChange,
  TemperatureUnit,
} from "@/rspc/bindings";
import {
  HardwareChangeLabels,
  hardwareChangeMarkerLines,
  MARKER_LABEL_SPACE,
  type MarkerCopy,
} from "./HardwareChangeMarkers";

/**
 * What the lower lane shows, which differs by period because the two data
 * sources answer different questions:
 * - `usage`: the archive's bucket-average CPU usage (24h/7d/30d).
 * - `composition`: how the day was split across the four load bands, from
 *   the daily rollup's per-band sample minutes (90d/1y). The rollup has no
 *   intra-day usage series, so a daily "average load" line cannot be drawn
 *   from it without inventing one.
 */
export type LoadLaneMode = "usage" | "composition";

/**
 * What the top lane needs to label the Hardware Change markers. The rows'
 * keys are the shared axis, so a marker's line is drawn at its row's key in
 * every lane.
 */
type MarkerLabelling = {
  copy: MarkerCopy;
  onSelect: (change: HardwareChange) => void;
  /** The labelled lane's margin, with room for every tier of labels. */
  margin: ReturnType<typeof labelledLaneMargin>;
  /**
   * How much taller the labelled lane grows for the tiers beyond the first,
   * so the labels never take height from the plot.
   */
  extraHeight: number;
  onTierCountChange: (tiers: number) => void;
};

/** Every lane shares this id so Recharts keeps their cursors in step. */
const TIMELINE_SYNC_ID = "cooling-thermal-timeline";

/** The shared readout must paint above the later-rendered sibling lanes. */
const SHARED_TOOLTIP_WRAPPER_STYLE = { zIndex: 10 };

/** Identical on both charts so the two plot areas line up horizontally. */
const LANE_MARGIN = { top: 8, right: 8, bottom: 0, left: 0 } as const;
/**
 * The top lane's margin while it carries Hardware Change labels: room for
 * every tier of labels above the plot area.
 */
const labelledLaneMargin = (tiers: number) => ({
  ...LANE_MARGIN,
  top: LANE_MARGIN.top + tiers * MARKER_LABEL_SPACE,
});
/**
 * The labelled lane's height when its labels need tiers beyond the first:
 * its class height (`spacing` units of the theme spacing) plus `extra`
 * pixels, or the class height alone.
 */
const labelledLaneHeight = (extra: number, spacing: number) =>
  extra > 0
    ? { height: `calc(var(--spacing) * ${spacing} + ${extra}px)` }
    : undefined;
const AXIS_WIDTH = 44;

const LOAD_LANE_DOMAIN: [number, number] = [0, 100];

/**
 * The X scale every lane shares. The composition lane draws one stacked bar
 * per day, which needs a band scale, and a line lane on a band scale draws at
 * the center of the band, where the bar is. Left to choose for itself,
 * Recharts gives only the lane with bars a band scale, and the same day then
 * sits up to half a band apart between lanes (#2970).
 */
type LaneXScale = "band" | "point";
const laneXScale = (loadMode: LoadLaneMode): LaneXScale =>
  loadMode === "composition" ? "band" : "point";

const chartConfig = {
  temperatureRange: {
    label: "range",
    color: "hsl(var(--chart-1))",
  },
  temperatureAvg: {
    label: "avg",
    color: "hsl(var(--chart-1))",
  },
  idleTemperature: {
    label: "idle",
    color: "hsl(var(--chart-2))",
  },
  cpuUsage: {
    label: "cpu",
    color: "hsl(var(--chart-4))",
  },
  // `--chart-1` stays reserved for the temperature series, so the load
  // bands take the remaining tokens rather than reusing the lane color that
  // already means "temperature" one lane above.
  loadIdle: {
    label: "idle",
    color: "hsl(var(--chart-2))",
  },
  loadLow: {
    label: "low",
    color: "hsl(var(--chart-3))",
  },
  loadMid: {
    label: "mid",
    color: "hsl(var(--chart-4))",
  },
  loadHigh: {
    label: "high",
    color: "hsl(var(--chart-5))",
  },
  // `--chart-1` means temperature and `--chart-4` already means CPU load
  // in the lane directly above, so power takes the remaining token rather
  // than borrowing a meaning the reader has already learned.
  powerRange: {
    label: "range",
    color: "hsl(var(--chart-3))",
  },
  powerAvg: {
    label: "avg",
    color: "hsl(var(--chart-3))",
  },
  // Shares the temperature lane's token rather than taking a new one: the
  // two lanes are the pair the Thermal Delta is drawn from, and one color
  // across both says so. Each lane is labeled and they are separated by
  // three others, so there is no question which reading is which - while
  // `--chart-2`, the nearest unused token, is what the fan lane's first
  // line takes, and two identical green lines in adjacent lanes would be a
  // real ambiguity.
  ambient: {
    label: "ambient",
    color: "hsl(var(--chart-1))",
  },
} satisfies ChartConfig;

type SeriesKey = keyof typeof chartConfig;

/**
 * The config's own theme token, not ChartStyle's `--color-<key>`: that
 * variable exists only inside the chart's `[data-chart]` element, and each
 * lane's legend renders beside its chart, where it would resolve to
 * nothing and leave the label without its sample (#2310).
 */
const seriesColor = (key: SeriesKey) => chartConfig[key].color;

const LOAD_BAND_SERIES = [
  { key: "loadIdle", band: "idle" },
  { key: "loadLow", band: "low" },
  { key: "loadMid", band: "mid" },
  { key: "loadHigh", band: "high" },
] as const satisfies readonly { key: SeriesKey; band: string }[];

const LegendSwatch = ({
  label,
  color,
  variant = "line",
}: {
  label: string;
  color: string;
  variant?: "line" | "band" | "bar" | "dashed";
}) => (
  <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
    <span
      data-testid="cooling-legend-swatch"
      data-variant={variant}
      className={
        variant === "band"
          ? "h-2.5 w-3.5 rounded-[2px] opacity-30"
          : variant === "bar"
            ? "h-2.5 w-2.5 rounded-[2px]"
            : variant === "dashed"
              ? "h-0 w-3.5 border-t-2 border-dashed"
              : "h-0.5 w-3.5 rounded-full"
      }
      style={
        variant === "dashed"
          ? { borderColor: color }
          : { backgroundColor: color }
      }
    />
    {label}
  </span>
);

type TooltipRenderProps = {
  active?: boolean;
  payload?: { payload?: ThermalTimelineRow }[];
};

/**
 * The one shared tooltip. Both lanes are driven by the same rows, so the
 * temperature lane renders the whole story for the hovered period and the
 * load lane only draws the synchronized cursor.
 */
const TimelineTooltipContent = ({
  active,
  payload,
  unitSuffix,
  baselineByRowKey,
  loadMode,
  fanSeries,
  fanValuesByRowKey,
  ambientByRowKey,
}: TooltipRenderProps & {
  unitSuffix: string;
  /**
   * The baseline each row is compared against: its own Baseline Period's
   * (#2544), so a row from before a Hardware Change is never compared with
   * the baseline of the configuration that replaced it.
   */
  baselineByRowKey: ReadonlyMap<string, BaselineBand>;
  loadMode: LoadLaneMode;
  fanSeries: readonly FanSeries[];
  /**
   * The ambient lane's readings, looked up by the hovered row's key for
   * the same reason the fan values are: the lane is driven by its own row
   * array, and only the owning lane renders this tooltip.
   */
  ambientByRowKey: ReadonlyMap<string, AmbientLaneRow>;
  /**
   * The fan lane's readings, looked up by the hovered row's key rather
   * than read off the payload: the fan lane is driven by its own row
   * array (the fan count is configuration-dependent, so it cannot live on
   * the closed timeline row type), and only the owning lane renders this
   * tooltip.
   */
  fanValuesByRowKey: ReadonlyMap<string, Record<string, number | null>>;
}) => {
  const { t } = useTranslation();

  if (!active || !payload?.length) {
    return null;
  }

  const row = payload[0]?.payload;
  if (!row) {
    return null;
  }

  const fanValues = fanValuesByRowKey.get(row.key);
  const ambient = ambientByRowKey.get(row.key);
  const rpm = (value: number | null | undefined) =>
    value == null ? null : `${Math.round(value)} rpm`;

  const temperature = (value: number | null) =>
    value == null ? null : `${value.toFixed(1)}${unitSuffix}`;
  const percent = (value: number | null) =>
    value == null ? null : `${value.toFixed(0)}%`;
  const watts = (value: number | null) =>
    value == null ? null : `${value.toFixed(1)} W`;

  const baseline = baselineByRowKey.get(row.key);
  const baselineDelta =
    baseline == null || row.idleTemperature == null
      ? null
      : row.idleTemperature - baseline.value;

  const hasAnyValue =
    row.temperatureAvg != null ||
    row.temperatureRange != null ||
    row.idleTemperature != null ||
    row.cpuUsage != null ||
    row.loadIdle != null ||
    row.powerAvg != null ||
    ambient?.ambient != null ||
    fanSeries.some((fan) => fanValues?.[fan.key] != null);

  const entries: { label: string; value: string }[] = [];
  const push = (label: string, value: string | null) => {
    if (value != null) {
      entries.push({ label, value });
    }
  };

  push(
    t("pages.insights.cooling.timeline.tooltip.average"),
    temperature(row.temperatureAvg),
  );
  push(
    t("pages.insights.cooling.timeline.tooltip.range"),
    row.temperatureRange == null
      ? null
      : `${row.temperatureRange[0].toFixed(1)} - ${row.temperatureRange[1].toFixed(1)}${unitSuffix}`,
  );
  push(
    t("pages.insights.cooling.timeline.tooltip.idle"),
    temperature(row.idleTemperature),
  );
  push(
    t("pages.insights.cooling.timeline.tooltip.baselineDelta"),
    baselineDelta == null
      ? null
      : `${baselineDelta >= 0 ? "+" : ""}${baselineDelta.toFixed(1)}${unitSuffix}`,
  );

  // Beside the CPU temperature rows above, since those two readings are
  // what the Thermal Delta is drawn from. The delta itself is Core's
  // paired value, never this tooltip's own subtraction of the two rows: a
  // bucket's ambient and CPU averages cover different sample sets, so
  // subtracting them would answer for no minute that was ever observed.
  push(
    t("pages.insights.cooling.timeline.tooltip.ambient"),
    temperature(ambient?.ambient ?? null),
  );
  push(
    t("pages.insights.cooling.timeline.tooltip.thermalDelta"),
    temperature(ambient?.delta ?? null),
  );

  if (loadMode === "usage") {
    push(
      t("pages.insights.cooling.timeline.tooltip.cpuUsage"),
      percent(row.cpuUsage),
    );
  } else {
    for (const series of LOAD_BAND_SERIES) {
      push(
        t(`pages.insights.cooling.loadBands.${series.band}`),
        percent(row[series.key]),
      );
    }
  }

  push(t("pages.insights.cooling.timeline.tooltip.power"), watts(row.powerAvg));
  push(
    t("pages.insights.cooling.timeline.tooltip.powerRange"),
    row.powerRange == null
      ? null
      : `${row.powerRange[0].toFixed(1)} - ${row.powerRange[1].toFixed(1)} W`,
  );

  // Each fan is labeled by its own source rather than folded into one
  // "fan" entry: which fan spun up is the reading, so collapsing them
  // would answer a question nobody asked.
  for (const fan of fanSeries) {
    push(fan.source, rpm(fanValues?.[fan.key]));
  }

  return (
    <div className="grid min-w-[10rem] gap-1 rounded-lg border border-neutral-200/50 bg-white px-2.5 py-1.5 text-xs shadow-xl dark:border-neutral-800/50 dark:bg-neutral-950">
      <div className="font-medium">{row.label}</div>
      {hasAnyValue ? (
        entries.map((entry) => (
          <div
            key={entry.label}
            className="flex items-center justify-between gap-3"
          >
            <span className="text-neutral-500 dark:text-neutral-400">
              {entry.label}
            </span>
            <span className="font-mono font-medium tabular-nums">
              {entry.value}
            </span>
          </div>
        ))
      ) : (
        <span className="text-neutral-500 dark:text-neutral-400">
          {t("pages.insights.cooling.timeline.tooltip.noRecording")}
        </span>
      )}
    </div>
  );
};

/**
 * The synchronized thermal timeline: a tall temperature lane over a short
 * CPU-load lane on one shared category axis.
 *
 * Both charts read the same `rows`, carry the same `syncId` and X scale, and
 * reserve the same axis width, so the cursor, the x positions, and the gaps
 * line up. No series uses `connectNulls`, so an unrecorded period is a gap in
 * both lanes instead of a line drawn straight through it.
 */
const TemperatureLaneChart = ({
  rows,
  domain,
  baselines,
  temperatureUnit,
  loadMode,
  fanSeries,
  fanValuesByRowKey,
  ambientByRowKey,
  markers,
  markerLabelling,
}: {
  markers: readonly HardwareChangeMarker[];
  markerLabelling: MarkerLabelling;
  rows: ThermalTimelineRow[];
  domain: [number, number];
  baselines: TimelineBaselines;
  temperatureUnit: TemperatureUnit;
  loadMode: LoadLaneMode;
  fanSeries: readonly FanSeries[];
  fanValuesByRowKey: ReadonlyMap<string, Record<string, number | null>>;
  ambientByRowKey: ReadonlyMap<string, AmbientLaneRow>;
}) => {
  const xScale = laneXScale(loadMode);
  const unitSuffix = temperatureUnit === "C" ? "°C" : "°F";
  const hasIdleSeries = rows.some((row) => row.idleTemperature != null);

  return (
    <ChartContainer
      className="aspect-auto h-50 w-full"
      style={labelledLaneHeight(
        markers.length > 0 ? markerLabelling.extraHeight : 0,
        50,
      )}
      config={chartConfig}
      data-testid="cooling-temperature-lane"
    >
      <ComposedChart
        data={rows}
        syncId={TIMELINE_SYNC_ID}
        margin={markers.length > 0 ? markerLabelling.margin : LANE_MARGIN}
      >
        <CartesianGrid horizontal vertical={false} />
        <XAxis dataKey="key" scale={xScale} hide />
        <YAxis
          domain={domain}
          width={AXIS_WIDTH}
          tickLine={false}
          axisLine={false}
          tickCount={6}
          allowDecimals={false}
          unit={unitSuffix}
        />
        {/* One band per Baseline Period the window shows (#2544), each over
            its own rows. */}
        {baselines.segments.map((segment) => (
          <ReferenceArea
            key={`area-${segment.x1}`}
            x1={segment.x1}
            x2={segment.x2}
            y1={segment.band.lower}
            y2={segment.band.upper}
            fill="var(--muted-foreground)"
            fillOpacity={0.12}
            ifOverflow="hidden"
          />
        ))}
        {baselines.segments.map((segment) => (
          <ReferenceLine
            key={`line-${segment.x1}`}
            segment={[
              { x: segment.x1, y: segment.band.value },
              { x: segment.x2, y: segment.band.value },
            ]}
            stroke="var(--muted-foreground)"
            strokeDasharray="4 4"
            ifOverflow="hidden"
          />
        ))}
        {hardwareChangeMarkerLines(markers)}
        <HardwareChangeLabels
          markers={markers}
          copy={markerLabelling.copy}
          onSelect={markerLabelling.onSelect}
          onTierCountChange={markerLabelling.onTierCountChange}
        />
        <ChartTooltip
          filterNull={false}
          wrapperStyle={SHARED_TOOLTIP_WRAPPER_STYLE}
          content={
            <TimelineTooltipContent
              unitSuffix={unitSuffix}
              baselineByRowKey={baselines.byRowKey}
              loadMode={loadMode}
              fanSeries={fanSeries}
              fanValuesByRowKey={fanValuesByRowKey}
              ambientByRowKey={ambientByRowKey}
            />
          }
        />
        <Area
          dataKey="temperatureRange"
          stroke={seriesColor("temperatureRange")}
          strokeOpacity={0.4}
          strokeWidth={1}
          fill={seriesColor("temperatureRange")}
          fillOpacity={0.18}
          isAnimationActive={false}
          activeDot={false}
        />
        <Line
          dataKey="temperatureAvg"
          type="monotone"
          stroke={seriesColor("temperatureAvg")}
          strokeWidth={2}
          dot={false}
          isAnimationActive={false}
        />
        {hasIdleSeries && (
          <Line
            dataKey="idleTemperature"
            type="monotone"
            stroke={seriesColor("idleTemperature")}
            strokeWidth={1.5}
            dot={false}
            isAnimationActive={false}
          />
        )}
      </ComposedChart>
    </ChartContainer>
  );
};

/**
 * The third lane: CPU package power draw, in watts.
 *
 * Deliberately shorter than the load lane. It answers "how much electrical
 * input produced the temperature above", which is context for the
 * temperature lane rather than a reading to scrub in its own right - and a
 * third full-height lane would push the load-band comparison below the
 * fold.
 *
 * Only mounted when the period actually recorded power (see
 * `hasPowerReadings`): rendering an empty axis on a machine with no CPU
 * power source would read as a measured flat zero.
 */
const PowerLaneChart = ({
  rows,
  domain,
  xScale,
  showsSharedAxis,
  markers,
  formatTick,
}: {
  rows: ThermalTimelineRow[];
  domain: [number, number];
  xScale: LaneXScale;
  showsSharedAxis: boolean;
  markers: readonly HardwareChangeMarker[];
  formatTick: (key: string) => string;
}) => {
  const hasRangeSeries = rows.some((row) => row.powerRange != null);

  return (
    <ChartContainer
      className="aspect-auto h-24 w-full"
      config={chartConfig}
      data-testid="cooling-power-lane"
    >
      <ComposedChart data={rows} syncId={TIMELINE_SYNC_ID} margin={LANE_MARGIN}>
        {/* The shared time axis is labeled on whichever lane is last, so
            it reads as the stack's axis rather than a divider between
            two lanes. */}
        {showsSharedAxis ? (
          <XAxis
            dataKey="key"
            scale={xScale}
            tickFormatter={formatTick}
            tickLine={false}
            axisLine={false}
            minTickGap={32}
            height={18}
          />
        ) : (
          <XAxis dataKey="key" scale={xScale} hide />
        )}
        <YAxis
          domain={domain}
          width={AXIS_WIDTH}
          tickLine={false}
          axisLine={false}
          tickCount={3}
          allowDecimals={false}
          unit="W"
        />
        {hardwareChangeMarkerLines(markers)}
        {/* Cursor only - the shared tooltip is rendered by the temperature lane. */}
        <ChartTooltip filterNull={false} content={() => null} />
        {hasRangeSeries && (
          <Area
            dataKey="powerRange"
            stroke={seriesColor("powerRange")}
            strokeOpacity={0.4}
            strokeWidth={1}
            fill={seriesColor("powerRange")}
            fillOpacity={0.18}
            isAnimationActive={false}
            activeDot={false}
          />
        )}
        <Line
          dataKey="powerAvg"
          type="monotone"
          stroke={seriesColor("powerAvg")}
          strokeWidth={1.5}
          dot={false}
          isAnimationActive={false}
        />
      </ComposedChart>
    </ChartContainer>
  );
};

/**
 * The bottom lane: motherboard fan speed, in RPM, one line per fan.
 *
 * Compact like the power lane, and for the same reason: it is context for
 * the temperature above rather than a reading to scrub in its own right.
 *
 * One line per fan rather than one aggregate: which fan is spinning up is
 * exactly what makes the lane worth reading, and averaging a case fan with
 * a CPU fan would hide it. The lines are drawn without a min-max band -
 * six banded series would overplot into noise.
 *
 * Only mounted when the period actually recorded a fan (see `fanDomain`):
 * an empty axis on a machine with no readable fan would read as a measured
 * flat zero, which is a real Inactive Fan Reading and must not be faked.
 */
const FanLaneChart = ({
  rows,
  domain,
  xScale,
  series,
  showsSharedAxis,
  markers,
  formatTick,
}: {
  rows: FanLaneRow[];
  domain: [number, number];
  xScale: LaneXScale;
  series: readonly FanSeries[];
  showsSharedAxis: boolean;
  markers: readonly HardwareChangeMarker[];
  formatTick: (key: string) => string;
}) => (
  <ChartContainer
    className="aspect-auto h-24 w-full"
    config={chartConfig}
    data-testid="cooling-fan-lane"
  >
    <ComposedChart data={rows} syncId={TIMELINE_SYNC_ID} margin={LANE_MARGIN}>
      {showsSharedAxis ? (
        <XAxis
          dataKey="key"
          scale={xScale}
          tickFormatter={formatTick}
          tickLine={false}
          axisLine={false}
          minTickGap={32}
          height={18}
        />
      ) : (
        <XAxis dataKey="key" scale={xScale} hide />
      )}
      <YAxis
        domain={domain}
        width={AXIS_WIDTH}
        tickLine={false}
        axisLine={false}
        tickCount={3}
        allowDecimals={false}
      />
      {hardwareChangeMarkerLines(markers)}
      {/* Cursor only - the shared tooltip is rendered by the lane above. */}
      <ChartTooltip filterNull={false} content={() => null} />
      {series.map((fan, index) => (
        <Line
          key={fan.key}
          dataKey={fanDataKey(fan)}
          type="monotone"
          stroke={fanColor(index)}
          strokeWidth={1.5}
          dot={false}
          isAnimationActive={false}
        />
      ))}
    </ComposedChart>
  </ChartContainer>
);

/**
 * The last lane: ambient temperature, in the display unit.
 *
 * Compact like the power and fan lanes, and placed below them rather than
 * beside the CPU temperature it explains: the room is context for every
 * lane above it, and a second full-height temperature lane would compete
 * with the reading this view is actually about.
 *
 * The Thermal Delta is not drawn as a series of its own - it is the
 * distance between this lane and the temperature lane, which the shared
 * cursor already shows, and the tooltip reports Core's paired value for
 * the hovered period.
 *
 * Only mounted when the period actually recorded ambient (see
 * `computeAmbientDomain`): an empty axis on a machine with no
 * environmental sensor would read as a measured room temperature.
 */
const AmbientLaneChart = ({
  rows,
  domain,
  xScale,
  unitSuffix,
  markers,
  formatTick,
}: {
  rows: AmbientLaneRow[];
  domain: [number, number];
  xScale: LaneXScale;
  unitSuffix: string;
  markers: readonly HardwareChangeMarker[];
  formatTick: (key: string) => string;
}) => (
  <ChartContainer
    className="aspect-auto h-24 w-full"
    config={chartConfig}
    data-testid="cooling-ambient-lane"
  >
    <ComposedChart data={rows} syncId={TIMELINE_SYNC_ID} margin={LANE_MARGIN}>
      <XAxis
        dataKey="key"
        scale={xScale}
        tickFormatter={formatTick}
        tickLine={false}
        axisLine={false}
        minTickGap={32}
        height={18}
      />
      <YAxis
        domain={domain}
        width={AXIS_WIDTH}
        tickLine={false}
        axisLine={false}
        tickCount={3}
        allowDecimals={false}
        unit={unitSuffix}
      />
      {hardwareChangeMarkerLines(markers)}
      {/* Cursor only - the shared tooltip is rendered by a lane above. */}
      <ChartTooltip filterNull={false} content={() => null} />
      <Line
        dataKey="ambient"
        type="monotone"
        stroke={seriesColor("ambient")}
        strokeWidth={1.5}
        dot={false}
        isAnimationActive={false}
      />
    </ComposedChart>
  </ChartContainer>
);

export const TimelineLanes = ({
  rows,
  domain,
  powerDomain,
  fanRows,
  fanSeries,
  fanDomain,
  ambientRows,
  ambientDomain,
  baselines,
  loadMode,
  temperatureUnit,
  markers,
  onSelectMarker,
}: {
  rows: ThermalTimelineRow[];
  /**
   * The Hardware Changes inside this window, each on the row that holds its
   * date. Drawn across every lane; the top lane labels them.
   */
  markers: readonly HardwareChangeMarker[];
  /** Opens a marker's record. */
  onSelectMarker: (change: HardwareChange) => void;
  /**
   * `null` when the period recorded no temperature at all: the
   * temperature lane then degrades to an honest notice while the load
   * lane below keeps rendering - archived CPU usage without a working
   * temperature sensor is still useful partial data (DP-02).
   */
  domain: [number, number] | null;
  /**
   * `null` when the period recorded no CPU package power - either the
   * machine has no such source, or none was archived yet. The power lane
   * is then not rendered at all rather than degrading to a notice: unlike
   * temperature it is not what this view is primarily about, so its
   * absence belongs in the sensor-status note, not in the timeline.
   */
  powerDomain: [number, number] | null;
  /**
   * The fan lane's own rows, projected onto the same keys and labels as
   * `rows` so the synchronized cursor lands on the same period in both.
   */
  fanRows: FanLaneRow[];
  fanSeries: readonly FanSeries[];
  /**
   * `null` when the period recorded no fan - either the machine has no
   * readable fan, or none was archived yet. Like the power lane the fan
   * lane is then not rendered at all: its absence belongs in the
   * sensor-status note, not in a lane pinned at a fabricated 0 RPM.
   */
  fanDomain: [number, number] | null;
  /**
   * The ambient lane's own rows, projected onto the same keys and labels
   * as `rows` so the synchronized cursor lands on the same period in both.
   */
  ambientRows: AmbientLaneRow[];
  /**
   * `null` when the routed period carries no ambient temperature - either
   * the machine has no environmental sensor, or the route reads a source
   * that has none (the long-range rollup). Like power and fan the lane is
   * then not rendered at all rather than pinned at a fabricated reading.
   */
  ambientDomain: [number, number] | null;
  /**
   * The baseline of each Baseline Period the window shows, over its own
   * rows (#2544); empty while no period has one.
   */
  baselines: TimelineBaselines;
  loadMode: LoadLaneMode;
  temperatureUnit: TemperatureUnit;
}) => {
  const { t } = useTranslation();
  const unitSuffix = temperatureUnit === "C" ? "°C" : "°F";
  const hasIdleSeries = rows.some((row) => row.idleTemperature != null);
  const hasLoadSeries = hasRecordedLoad(rows);
  const showsPowerLane = powerDomain != null;
  const showsFanLane = fanDomain != null;
  const showsAmbientLane = ambientDomain != null;
  const xScale = laneXScale(loadMode);
  // The shared time axis is labeled on whichever lane is last, so it reads
  // as the stack's axis rather than as a divider between two lanes.
  const lastLane = showsAmbientLane
    ? "ambient"
    : showsFanLane
      ? "fan"
      : showsPowerLane
        ? "power"
        : "load";
  const fanValuesByRowKey = useMemo(
    () => new Map(fanRows.map((row) => [row.key, row.values])),
    [fanRows],
  );
  const ambientByRowKey = useMemo(
    () => new Map(ambientRows.map((row) => [row.key, row])),
    [ambientRows],
  );
  // The temperature lane carries the shared tooltip whenever it renders;
  // the load lane is always mounted, so it is the fallback owner.
  const ownsSharedTooltip = domain == null;

  // The axis is the rows' keys, which are unique where labels repeat (a
  // 7-day window labels every hourly bucket of a day alike), so a marker
  // lands on exactly its row. The ticks still read as the labels.
  const labelByKey = useMemo(
    () => new Map(rows.map((row) => [row.key, row.label])),
    [rows],
  );
  const formatTick = (key: string) => labelByKey.get(key) ?? "";
  const markerCopy = useMemo<MarkerCopy>(
    () => ({
      partName: (part) =>
        t(`pages.insights.cooling.hardwareChange.parts.${part}`),
      partCount: (count) =>
        t("pages.insights.cooling.hardwareChange.marker.partCount", {
          count,
        }),
      describe: (change, date, parts) =>
        change.note == null
          ? t("pages.insights.cooling.hardwareChange.marker.describe", {
              date,
              parts,
            })
          : t("pages.insights.cooling.hardwareChange.marker.describeWithNote", {
              date,
              parts,
              note: change.note,
            }),
    }),
    [t],
  );
  // How many tiers the labels took in the last layout; the labelled lane
  // keeps room for that many above its plot (#2969).
  const [labelTiers, setLabelTiers] = useState(1);
  const markerLabelling = useMemo<MarkerLabelling>(
    () => ({
      copy: markerCopy,
      onSelect: onSelectMarker,
      margin: labelledLaneMargin(labelTiers),
      extraHeight: (labelTiers - 1) * MARKER_LABEL_SPACE,
      onTierCountChange: setLabelTiers,
    }),
    [markerCopy, onSelectMarker, labelTiers],
  );

  return (
    <div className="space-y-2" data-testid="cooling-timeline-lanes">
      {domain == null ? (
        <p
          className="text-sm text-muted-foreground"
          data-testid="cooling-temperature-lane-unavailable"
        >
          {/* Pointing at the load lane is only true when it has something
              to show. An ambient-only window reaches this notice with an
              empty load lane below it (#2046), and offering it there would
              describe a chart the reader cannot find. */}
          {t(
            hasLoadSeries
              ? "pages.insights.cooling.timeline.temperatureUnavailable"
              : "pages.insights.cooling.timeline.temperatureUnavailableAlone",
          )}
        </p>
      ) : (
        <>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
            <span className="text-sm font-medium">
              {t("pages.insights.cooling.timeline.temperatureLane", {
                unit: unitSuffix,
              })}
            </span>
            <LegendSwatch
              label={t("pages.insights.cooling.timeline.legend.average")}
              color={seriesColor("temperatureAvg")}
            />
            <LegendSwatch
              label={t("pages.insights.cooling.timeline.legend.range")}
              color={seriesColor("temperatureRange")}
              variant="band"
            />
            {hasIdleSeries && (
              <LegendSwatch
                label={t("pages.insights.cooling.timeline.legend.idle")}
                color={seriesColor("idleTemperature")}
              />
            )}
            {baselines.segments.length > 0 && (
              <LegendSwatch
                label={t("pages.insights.cooling.timeline.legend.baseline")}
                color="var(--muted-foreground)"
                variant="dashed"
              />
            )}
          </div>

          <TemperatureLaneChart
            rows={rows}
            domain={domain}
            baselines={baselines}
            temperatureUnit={temperatureUnit}
            loadMode={loadMode}
            fanSeries={fanSeries}
            fanValuesByRowKey={fanValuesByRowKey}
            ambientByRowKey={ambientByRowKey}
            markers={markers}
            markerLabelling={markerLabelling}
          />
        </>
      )}

      <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
        <span className="text-xs font-medium text-muted-foreground">
          {t(
            loadMode === "usage"
              ? "pages.insights.cooling.timeline.loadLaneUsage"
              : "pages.insights.cooling.timeline.loadLaneComposition",
          )}
        </span>
        {loadMode === "composition" &&
          LOAD_BAND_SERIES.map((series) => (
            <LegendSwatch
              key={series.key}
              label={t(`pages.insights.cooling.loadBands.${series.band}`)}
              color={seriesColor(series.key)}
              variant="bar"
            />
          ))}
      </div>

      <ChartContainer
        className="aspect-auto h-22 w-full"
        style={labelledLaneHeight(
          ownsSharedTooltip && markers.length > 0
            ? markerLabelling.extraHeight
            : 0,
          22,
        )}
        config={chartConfig}
        data-testid="cooling-load-lane"
      >
        <ComposedChart
          data={rows}
          syncId={TIMELINE_SYNC_ID}
          margin={
            ownsSharedTooltip && markers.length > 0
              ? markerLabelling.margin
              : LANE_MARGIN
          }
        >
          {lastLane !== "load" ? (
            <XAxis dataKey="key" scale={xScale} hide />
          ) : (
            <XAxis
              dataKey="key"
              scale={xScale}
              tickFormatter={formatTick}
              tickLine={false}
              axisLine={false}
              minTickGap={32}
              height={18}
            />
          )}
          <YAxis
            domain={LOAD_LANE_DOMAIN}
            width={AXIS_WIDTH}
            tick={false}
            tickLine={false}
            axisLine={false}
          />
          {/* Labelled here only when the temperature lane is not shown,
              the same rule as the shared tooltip. */}
          {hardwareChangeMarkerLines(markers)}
          {ownsSharedTooltip && (
            <HardwareChangeLabels
              markers={markers}
              copy={markerLabelling.copy}
              onSelect={markerLabelling.onSelect}
              onTierCountChange={markerLabelling.onTierCountChange}
            />
          )}
          {/* The shared tooltip belongs to the topmost lane that is
              actually mounted. Normally that is the temperature lane
              above; when the period recorded no temperature at all it is
              this one, so the load, power and fan readings stay
              inspectable instead of silently losing their readout
              (DP-02). */}
          <ChartTooltip
            filterNull={false}
            wrapperStyle={SHARED_TOOLTIP_WRAPPER_STYLE}
            content={
              ownsSharedTooltip ? (
                <TimelineTooltipContent
                  unitSuffix={unitSuffix}
                  baselineByRowKey={baselines.byRowKey}
                  loadMode={loadMode}
                  fanSeries={fanSeries}
                  fanValuesByRowKey={fanValuesByRowKey}
                  ambientByRowKey={ambientByRowKey}
                />
              ) : (
                () => null
              )
            }
          />
          {loadMode === "usage" ? (
            <Area
              dataKey="cpuUsage"
              type="monotone"
              stroke={seriesColor("cpuUsage")}
              strokeWidth={1.5}
              fill={seriesColor("cpuUsage")}
              fillOpacity={0.25}
              isAnimationActive={false}
              activeDot={false}
            />
          ) : (
            LOAD_BAND_SERIES.map((series) => (
              <Bar
                key={series.key}
                dataKey={series.key}
                stackId="load"
                fill={seriesColor(series.key)}
                isAnimationActive={false}
              />
            ))
          )}
        </ComposedChart>
      </ChartContainer>

      {showsPowerLane && (
        <>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
            <span className="text-xs font-medium text-muted-foreground">
              {t("pages.insights.cooling.timeline.powerLane")}
            </span>
            <LegendSwatch
              label={t("pages.insights.cooling.timeline.legend.average")}
              color={seriesColor("powerAvg")}
            />
            <LegendSwatch
              label={t("pages.insights.cooling.timeline.legend.range")}
              color={seriesColor("powerRange")}
              variant="band"
            />
          </div>
          <PowerLaneChart
            rows={rows}
            domain={powerDomain}
            xScale={xScale}
            showsSharedAxis={lastLane === "power"}
            markers={markers}
            formatTick={formatTick}
          />
        </>
      )}

      {showsFanLane && (
        <>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
            <span className="text-xs font-medium text-muted-foreground">
              {t("pages.insights.cooling.timeline.fanLane")}
            </span>
            {fanSeries.map((fan, index) => (
              <LegendSwatch
                key={fan.key}
                label={fan.source}
                color={fanColor(index)}
              />
            ))}
          </div>
          <FanLaneChart
            rows={fanRows}
            domain={fanDomain}
            xScale={xScale}
            series={fanSeries}
            showsSharedAxis={lastLane === "fan"}
            markers={markers}
            formatTick={formatTick}
          />
        </>
      )}

      {showsAmbientLane && (
        <>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
            <span className="text-xs font-medium text-muted-foreground">
              {t("pages.insights.cooling.timeline.ambientLane", {
                unit: unitSuffix,
              })}
            </span>
            <LegendSwatch
              label={t("pages.insights.cooling.timeline.legend.ambient")}
              color={seriesColor("ambient")}
            />
          </div>
          <AmbientLaneChart
            rows={ambientRows}
            domain={ambientDomain}
            xScale={xScale}
            unitSuffix={unitSuffix}
            markers={markers}
            formatTick={formatTick}
          />
        </>
      )}
    </div>
  );
};
