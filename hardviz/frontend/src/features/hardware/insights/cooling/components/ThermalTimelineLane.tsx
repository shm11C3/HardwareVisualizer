import { useAtomValue } from "jotai";
import { useCallback, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { LoadFailure } from "@/components/LoadFailure";
import { Skeleton } from "@/components/ui/skeleton";
import { useCoolingArchiveRefresh } from "@/features/hardware/insights/cooling/hooks/useCoolingArchiveRefresh";
import {
  useRetryCoolingArchive,
  useRetryCoolingDailyTrend,
} from "@/features/hardware/insights/cooling/hooks/useCoolingReadRetry";
import { useOpenHardwareChangeDialog } from "@/features/hardware/insights/cooling/hooks/useHardwareChangeDialog";
import {
  buildAmbientLaneRows,
  computeAmbientDomain,
} from "@/features/hardware/insights/cooling/model/ambientTimeline";
import {
  currentChangeDate,
  localDateOf,
  placeTimelineBaselines,
} from "@/features/hardware/insights/cooling/model/baselinePeriods";
import {
  buildFanLaneRows,
  computeFanDomain,
  resolveFanSeries,
  toArchiveFanSeries,
  toDailyFanSeries,
} from "@/features/hardware/insights/cooling/model/fanTimeline";
import { placeHardwareChangeMarkers } from "@/features/hardware/insights/cooling/model/hardwareChanges";
import {
  buildArchiveTimelineRows,
  buildDailyTimelineRows,
  collectPowerDomainValues,
  collectTemperatureDomainValues,
  computeAdaptiveTemperatureDomain,
  computePowerDomain,
  EMPTY_ARCHIVE_TIMELINE_SERIES,
  hasRecordedLoad,
  type ThermalTimelineRow,
} from "@/features/hardware/insights/cooling/model/thermalTimeline";
import { coolingPeriodRouteAtom } from "@/features/hardware/store/coolingPeriod";
import {
  coolingArchiveAtom,
  coolingBaselineDeltaAtom,
  coolingBaselinePeriodsAtom,
  coolingDailyTrendAtom,
  coolingFanTrendAtom,
} from "@/features/hardware/store/coolingReads";
import { hardwareChangesAtom } from "@/features/hardware/store/hardwareChanges";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import type {
  FanArchiveSeries_Serialize as FanArchiveSeries,
  HardwareChange_Serialize as HardwareChange,
} from "@/rspc/bindings";
import { type LoadLaneMode, TimelineLanes } from "./TimelineLanes";

// Day keys are UTC-midnight anchored (`${isoDate}T00:00:00Z`); the labels
// must be formatted in UTC too, or a negative local offset would label
// every row with the previous local day.
const dailyDateFormatOptions = (days: number): Intl.DateTimeFormatOptions =>
  days > 90
    ? { year: "numeric", month: "numeric", day: "2-digit", timeZone: "UTC" }
    : { month: "numeric", day: "2-digit", timeZone: "UTC" };

/** Same axis-label density `useInsightChart` uses for the archive periods. */
const archiveDateFormatOptions = (
  minutes: number,
): Intl.DateTimeFormatOptions => {
  const options: Intl.DateTimeFormatOptions = {};
  if (minutes >= 1440) {
    options.year = "numeric";
  }
  if (minutes >= 180) {
    options.month = "numeric";
    options.day = "2-digit";
  }
  if (minutes < 10080) {
    options.hour = "2-digit";
    options.minute = "2-digit";
  }
  return options;
};

const NO_FAN_SERIES: readonly FanArchiveSeries[] = [];
const NO_HARDWARE_CHANGES: readonly HardwareChange[] = [];

/**
 * Zone (2) of the Cooling Insight layout: the synchronized thermal timeline.
 *
 * Both periods feed the same two lanes, from the two sources that can
 * actually answer for them:
 * - 24h/7d/30d read the archive buckets, so the load lane is bucket-average
 *   CPU usage.
 * - 90d/1y read the daily rollup, which stores per-band sample minutes but
 *   no intra-day usage series, so the load lane shows how each day was split
 *   across the load bands instead of inventing a daily average.
 */
export const ThermalTimelineLane = () => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const temperatureUnit = settings.temperatureUnit;

  const route = useAtomValue(coolingPeriodRouteAtom);
  const baselineState = useAtomValue(coolingBaselineDeltaAtom);
  // Without the periods (still read, or the read failed) the timeline draws
  // only the current period's baseline, over the days after its change.
  const baselinePeriodsState = useAtomValue(coolingBaselinePeriodsAtom);
  const dailyTrendState = useAtomValue(coolingDailyTrendAtom);
  // The fan rollup, the archive and the baseline are shared reads rather
  // than this lane's own: the sensor-status note beside the timeline reads
  // the same power and fan sources to decide whether to keep naming them,
  // and a second fetch to answer that would double the round trips.
  const fanTrendState = useAtomValue(coolingFanTrendAtom);
  const archiveState = useAtomValue(coolingArchiveAtom);
  const retryDailyTrend = useRetryCoolingDailyTrend();
  const retryArchive = useRetryCoolingArchive();
  // The archive is re-read every minute for as long as this lane is mounted.
  useCoolingArchiveRefresh();
  // Hardware Changes are drawn as markers only once they are read; while
  // they load, fail or need the native database the lanes stay as they are
  // and the notice below the timeline says why.
  const hardwareChangesState = useAtomValue(hardwareChangesAtom);
  const openHardwareChange = useOpenHardwareChangeDialog();

  const baseline =
    baselineState.kind === "ready" ? baselineState.data.baseline : null;
  const baselinePeriods =
    baselinePeriodsState.kind === "ready" ? baselinePeriodsState.data : null;
  const dailyTrend =
    dailyTrendState.kind === "ready" ? dailyTrendState.data : null;
  const fanTrend =
    fanTrendState.kind === "ready" ? fanTrendState.data.series : null;
  const archive = archiveState.kind === "ready" ? archiveState.data : null;
  const series = archive?.series ?? EMPTY_ARCHIVE_TIMELINE_SERIES;
  const archiveFanSeries = archive?.fanSeries ?? NO_FAN_SERIES;
  const ambientSeries = archive?.ambientSeries ?? null;
  const stepMs = archive?.stepMs ?? 0;

  // Ambient reaches the timeline only through the archive routes: the
  // daily rollup stores the per-band Thermal Delta but no ambient
  // temperature, so 90d/1y has no series to draw and claims nothing.
  const routedAmbientSeries = route.kind === "archive" ? ambientSeries : null;

  const rows = useMemo<ThermalTimelineRow[]>(() => {
    if (route.kind === "archive") {
      const formatter = new Intl.DateTimeFormat(
        undefined,
        archiveDateFormatOptions(route.minutes),
      );
      return buildArchiveTimelineRows(
        series,
        stepMs,
        temperatureUnit,
        (timestamp) => formatter.format(new Date(timestamp)),
        // The ambient archive is written independently of the hardware
        // one, so a window where only the room was measured must still
        // produce rows for its lane to draw on.
        routedAmbientSeries?.buckets.map((bucket) => bucket.timestamp) ?? [],
      );
    }

    const points = dailyTrend ?? [];
    if (points.length === 0) {
      return [];
    }
    // Anchor the daily grid to the latest summarized local day Core
    // returned - its trailing window ends yesterday in the machine's
    // local timezone, so anchoring on the frontend's own clock would
    // shift the whole grid by a day (dropping the oldest returned day
    // and appending a false empty one), and further across timezone
    // boundaries. "YYYY-MM-DD" sorts lexicographically as chronologically.
    const latestDate = points.reduce(
      // biome-ignore lint/complexity/useMathMinMax: Compares date strings; Math.max would return NaN.
      (max, point) => (point.date > max ? point.date : max),
      points[0].date,
    );
    const formatter = new Intl.DateTimeFormat(
      undefined,
      dailyDateFormatOptions(route.days),
    );
    return buildDailyTimelineRows(
      points,
      route.days,
      new Date(`${latestDate}T00:00:00Z`),
      temperatureUnit,
      (isoDate) => formatter.format(new Date(`${isoDate}T00:00:00Z`)),
    );
  }, [route, series, stepMs, dailyTrend, temperatureUnit, routedAmbientSeries]);

  // The change the current Baseline Period follows: `null` with no records
  // (or no native database), `undefined` while the records are not known.
  const currentChange = useMemo(() => {
    if (hardwareChangesState.kind !== "ready") {
      return undefined;
    }
    const answer = hardwareChangesState.data;
    return answer.kind === "available"
      ? currentChangeDate(answer.changes, answer.latestDate)
      : null;
  }, [hardwareChangesState]);

  // Each Baseline Period's baseline over its own rows (#2544). A row's date
  // is its key on the daily grid, and the local date its archive bucket
  // starts on otherwise.
  const baselines = useMemo(
    () =>
      placeTimelineBaselines(
        rows,
        route.kind === "archive"
          ? (key) => localDateOf(Number(key) - stepMs)
          : (key) => key,
        baselinePeriods,
        currentChange,
        baseline,
        temperatureUnit,
      ),
    [
      rows,
      route.kind,
      stepMs,
      baselinePeriods,
      currentChange,
      baseline,
      temperatureUnit,
    ],
  );

  const domain = useMemo(
    () =>
      computeAdaptiveTemperatureDomain(
        collectTemperatureDomainValues(
          rows,
          baselines.segments.flatMap(({ band }) => [band.lower, band.upper]),
        ),
      ),
    [rows, baselines],
  );

  // Null here is the power lane's capability gate: no recorded watts in
  // the window means no lane, not a lane pinned at zero.
  const powerDomain = useMemo(
    () => computePowerDomain(collectPowerDomainValues(rows)),
    [rows],
  );

  // The fan lane is driven by its own rows because the fan count is
  // configuration-dependent, but it is projected onto `rows` above, so
  // both lanes keep identical labels, length and gaps.
  const fanTimelineSeries = useMemo(
    () =>
      route.kind === "archive"
        ? toArchiveFanSeries(archiveFanSeries)
        : toDailyFanSeries(fanTrend ?? []),
    [route.kind, archiveFanSeries, fanTrend],
  );
  const fanSeries = useMemo(
    () => resolveFanSeries(fanTimelineSeries.map((entry) => entry.source)),
    [fanTimelineSeries],
  );
  const fanRows = useMemo(
    () => buildFanLaneRows(rows, fanTimelineSeries, fanSeries),
    [rows, fanTimelineSeries, fanSeries],
  );
  // The fan lane's capability gate, same contract as `powerDomain`.
  const fanDomain = useMemo(() => computeFanDomain(fanRows), [fanRows]);

  const ambientRows = useMemo(
    () => buildAmbientLaneRows(rows, routedAmbientSeries, temperatureUnit),
    [rows, routedAmbientSeries, temperatureUnit],
  );
  const ambientDomain = useMemo(
    () => computeAmbientDomain(ambientRows),
    [ambientRows],
  );

  const hardwareChanges =
    hardwareChangesState.kind === "ready" &&
    hardwareChangesState.data.kind === "available"
      ? hardwareChangesState.data.changes
      : NO_HARDWARE_CHANGES;
  const markers = useMemo(
    () =>
      placeHardwareChangeMarkers(
        hardwareChanges,
        rows,
        route.kind === "archive"
          ? { kind: "archive", stepMs }
          : { kind: "daily" },
      ),
    [hardwareChanges, rows, route.kind, stepMs],
  );
  const selectMarker = useCallback(
    (change: HardwareChange) => openHardwareChange({ mode: "edit", change }),
    [openHardwareChange],
  );

  const loadMode: LoadLaneMode =
    route.kind === "archive" ? "usage" : "composition";

  const hasLoadData = hasRecordedLoad(rows);

  return (
    <section
      className="rounded-2xl bg-card p-4"
      data-testid="cooling-thermal-timeline-lane"
    >
      <h3 className="mb-3 text-xs font-semibold tracking-[0.18em] text-muted-foreground uppercase">
        {t("pages.insights.cooling.timeline.title")}
      </h3>
      {route.kind === "archive" && archiveState.kind === "failed" ? (
        <LoadFailure
          className="h-50"
          message={t("pages.insights.cooling.timeline.loadFailed")}
          onRetry={retryArchive}
        />
      ) : route.kind === "dailyTrend" && dailyTrendState.kind === "failed" ? (
        <LoadFailure
          className="h-50"
          message={t("pages.insights.cooling.timeline.loadFailed")}
          onRetry={retryDailyTrend}
        />
      ) : (route.kind === "dailyTrend" && dailyTrend == null) ||
        (route.kind === "archive" && archive == null) ? (
        <Skeleton
          aria-busy="true"
          className="h-50 w-full"
          data-testid="cooling-timeline-loading"
        />
      ) : domain == null && !hasLoadData && ambientDomain == null ? (
        <p className="text-sm text-muted-foreground">
          {t("pages.insights.noDataForPeriod")}
        </p>
      ) : (
        // `domain == null` with load data still renders: archived CPU
        // usage without a working temperature sensor is useful partial
        // data, so only the temperature lane degrades (DP-02). Ambient
        // counts as such data on its own - its archive is written
        // independently of the hardware one, so a window that recorded
        // only the room is a real recording, not an empty period.
        <TimelineLanes
          rows={rows}
          domain={domain}
          powerDomain={powerDomain}
          fanRows={fanRows}
          fanSeries={fanSeries}
          fanDomain={fanDomain}
          ambientRows={ambientRows}
          ambientDomain={ambientDomain}
          baselines={baselines}
          loadMode={loadMode}
          temperatureUnit={temperatureUnit}
          markers={markers}
          onSelectMarker={selectMarker}
        />
      )}
    </section>
  );
};
