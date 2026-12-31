import {
  CpuIcon,
  GraphicsCardIcon,
  type Icon,
  MemoryIcon,
} from "@phosphor-icons/react";
import { useAtomValue } from "jotai";
import { memo, type ReactNode, useEffect, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { DoughnutChart } from "@/components/charts/DoughnutChart";
import { useGpuAdapters } from "@/features/hardware/hooks/useGpuAdapters";
import { useHardwareInfoAtom } from "@/features/hardware/hooks/useHardwareInfoAtom";
import {
  gpuClockLimitsAtom,
  gpuClocksAtom,
  gpuDedicatedMemoryKbAtom,
  gpuFanSpeedValueAtom,
  gpuTemperatureValueAtom,
  graphicUsageHistoryAtom,
} from "@/features/hardware/store/gpu";
import {
  cpuUsageHistoryAtom,
  latestProcessorCountAtom,
  memoryUsageHistoryAtom,
} from "@/features/hardware/store/liveUsage";
import { cpuTempAtom } from "@/features/hardware/store/sensors";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import { useWindowSize } from "@/hooks/window/useWindowSize";
import { cn } from "@/lib/utils";
import type { GpuClockLimitReason } from "@/rspc/bindings";
import { GpuAdapterSelector } from "./GpuAdapterSelector";
import { Sparkline } from "./Sparkline";

export const toCssColor = (value: string) =>
  value.startsWith("rgb(") ? value : `rgb(${value})`;

/**
 * Format a live temperature reading that the backend window adapter already
 * converted into the user's selected unit.
 */
export const formatTemperature = (
  value: number | null | undefined,
  unit: "C" | "F",
) => {
  if (value == null) {
    return undefined;
  }

  return `${Math.round(value)}°${unit}`;
};

type Substat = { key: string; text: string };

/**
 * The limit reasons worth a line. The driver also reports reasons that say
 * nothing about a problem: a GeForce RTX 5080 reports a reliability limit
 * continuously while nearly idle, far below its maximum clock.
 */
const SHOWN_CLOCK_LIMIT_REASONS = [
  "powerLimit",
  "thermal",
  "hardwareSlowdown",
] as const satisfies readonly GpuClockLimitReason[];

/**
 * A metric's card icon. Memoized because the instruments re-render with every
 * sample while the icon only changes with the user's color setting.
 */
const MetricIcon = memo(({ Glyph, rgb }: { Glyph: Icon; rgb: string }) => (
  <Glyph size={22} color={`rgb(${rgb})`} />
));

const MetricInstrument = memo(
  ({
    label,
    metricId,
    history,
    color,
    badge,
    identity,
    note,
    substats,
    gauges,
    icon,
    staggered = false,
  }: {
    label: string;
    metricId: "cpu" | "memory" | "gpu";
    history: (number | null)[];
    color: string;
    badge?: string | undefined;
    /** Names the physical device the readings came from, e.g. the GPU adapter. */
    identity?: ReactNode;
    /** Added below the substats when the device reports nothing. */
    note?: string | undefined;
    substats: Substat[];
    /** Classic Hardware Dashboard card icon, colored per metric hue. */
    icon: ReactNode;
    /** Classic Hardware Dashboard doughnut charts (usage plus optional temp). */
    gauges: ReactNode;
    /** Classic narrow-width trick: taller row for diagonally shifted gauges. */
    staggered?: boolean;
  }) => (
    <article
      className="relative min-w-0 overflow-hidden rounded-2xl bg-card p-4 pb-3"
      data-testid={`performance-metric-${metricId}`}
    >
      <div className="flex min-w-0 items-center gap-2">
        {icon}
        <p className="shrink-0 text-xs font-semibold tracking-[0.18em] text-muted-foreground uppercase">
          {label}
        </p>
        {badge != null && (
          <p className="ml-auto rounded-full bg-muted px-2 py-0.5 font-mono text-xs tabular-nums">
            {badge}
          </p>
        )}
        {identity != null && <div className="ml-auto min-w-0">{identity}</div>}
      </div>
      {/* Two side-by-side doughnuts must fit a one-third-width card, so the
          xl row stays below the classic 200px dashboard height. */}
      <div
        className={cn(
          "mt-2 flex justify-around",
          staggered ? "h-[150px]" : "h-[100px] xl:h-[160px]",
        )}
      >
        {gauges}
      </div>
      <div className="mt-2 text-muted-foreground">
        <Sparkline values={history} color={color} />
      </div>
      {substats.length > 0 && (
        <div className="mt-1.5 flex flex-wrap gap-x-3 gap-y-0.5 font-mono text-[11px] text-muted-foreground tabular-nums">
          {substats.map((substat) => (
            <span key={substat.key}>{substat.text}</span>
          ))}
        </div>
      )}
      {/* Additive, never a replacement: the note says what is missing, so it
          must not take the place of whatever the device did report. */}
      {note != null && (
        <p className="mt-1.5 text-[11px] text-muted-foreground">{note}</p>
      )}
    </article>
  ),
);

/**
 * Fixed live header of the Performance panels view: one hue-coded instrument
 * per top-level metric, reusing the classic Hardware Dashboard doughnut
 * charts (usage plus a temperature doughnut where the platform reports one).
 * Secondary readings render only when the platform actually reports them.
 */
export const InstrumentStrip = ({ className }: { className?: string }) => {
  const { t } = useTranslation();
  const cpuHistory = useAtomValue(cpuUsageHistoryAtom);
  const memoryHistory = useAtomValue(memoryUsageHistoryAtom);
  const gpuHistory = useAtomValue(graphicUsageHistoryAtom);
  const cpuTemperatures = useAtomValue(cpuTempAtom);
  const gpuTemperature = useAtomValue(gpuTemperatureValueAtom);
  const gpuDedicatedMemoryKb = useAtomValue(gpuDedicatedMemoryKbAtom);
  const gpuFanSpeed = useAtomValue(gpuFanSpeedValueAtom);
  const gpuClocks = useAtomValue(gpuClocksAtom);
  const gpuClockLimits = useAtomValue(gpuClockLimitsAtom);
  const threadCount = useAtomValue(latestProcessorCountAtom);
  const {
    adapters: gpuAdapters,
    effectiveGpuId,
    effectiveAdapter: effectiveGpuAdapter,
    hasNoReadings: gpuHasNoReadings,
    selectGpu: setSelectedGpuId,
  } = useGpuAdapters();
  const { settings } = useSettingsAtom();
  const { hardwareInfo, init } = useHardwareInfoAtom();
  const { isBreak } = useWindowSize();
  // Classic GPUInfo narrow-width trick: when the three-column strip leaves a
  // card too narrow for two side-by-side doughnuts, shift the temperature
  // gauge down so the pair overlaps diagonally instead of clipping.
  const staggerGauges = isBreak("md") && !isBreak("lg");

  // biome-ignore lint/correctness/useExhaustiveDependencies: one-time static-fact fetch
  useEffect(() => {
    void init();
  }, []);

  const cpuTemperature = cpuTemperatures[0]?.value;

  const cpuSubstats = useMemo<Substat[]>(() => {
    if (hardwareInfo.cpu == null) {
      return [];
    }

    return [
      {
        key: "clock",
        text: `${hardwareInfo.cpu.clock} ${hardwareInfo.cpu.clockUnit}`,
      },
      {
        key: "cores",
        text:
          threadCount > 0
            ? `${hardwareInfo.cpu.coreCount}C/${threadCount}T`
            : `${hardwareInfo.cpu.coreCount}C`,
      },
    ];
  }, [hardwareInfo.cpu, threadCount]);

  const memoryReadings = useMemo(() => {
    const current = memoryHistory.at(-1);
    const [total, unit] = hardwareInfo.memory?.size.split(" ") ?? [null, null];
    if (current == null || total == null || unit == null) {
      return { badge: undefined, usedValue: null, usedUnit: null };
    }

    const used = Number(
      ((current / 100) * Number.parseFloat(total)).toFixed(0),
    );
    return {
      badge: `${used} / ${total} ${unit}`,
      usedValue: used,
      // Report the unit the platform gave rather than assuming MB for
      // anything that is not GB.
      usedUnit: unit,
    };
  }, [memoryHistory, hardwareInfo.memory]);

  const memorySubstats = useMemo<Substat[]>(() => {
    if (hardwareInfo.memory == null) {
      return [];
    }

    const substats: Substat[] = [
      { key: "type", text: hardwareInfo.memory.memoryType },
    ];
    if (hardwareInfo.memory.isDetailed && hardwareInfo.memory.clock > 0) {
      substats.push({
        key: "clock",
        text: `${hardwareInfo.memory.clock} ${hardwareInfo.memory.clockUnit}`,
      });
    }
    return substats;
  }, [hardwareInfo.memory]);

  const gpuSubstats = useMemo<Substat[]>(() => {
    const substats: Substat[] = [];
    if (gpuClocks?.coreMhz != null) {
      substats.push({
        key: "coreClock",
        text: t("pages.performance.substats.gpuCoreClock", {
          value: gpuClocks.coreMhz,
        }),
      });
    }
    if (gpuClocks?.memoryMhz != null) {
      substats.push({
        key: "memoryClock",
        text: t("pages.performance.substats.gpuMemoryClock", {
          value: gpuClocks.memoryMhz,
        }),
      });
    }
    if (gpuClocks?.support === "unsupported") {
      substats.push({
        key: "clockUnsupported",
        text: t("pages.performance.substats.gpuClockUnsupported"),
      });
    }
    const clockLimitReasons = SHOWN_CLOCK_LIMIT_REASONS.filter((reason) =>
      gpuClockLimits?.reasons.includes(reason),
    );
    if (clockLimitReasons.length > 0) {
      substats.push({
        key: "clockLimit",
        text: t("pages.performance.substats.gpuClockLimit", {
          reasons: clockLimitReasons
            .map((reason) =>
              t(`pages.performance.substats.gpuClockLimitReasons.${reason}`),
            )
            .join(", "),
        }),
      });
    }
    // Both readings are the effective adapter's own, and null when there is
    // no effective adapter.
    if (gpuDedicatedMemoryKb != null) {
      // Matched by name, not id: the inventory and the live samples use
      // different id namespaces (see `gpuNamesAtom`), so an id lookup here
      // always misses and silently drops the total. Two identical cards
      // make the name ambiguous, and a total attributed to the wrong one
      // of them is worse than no total, so the denominator is dropped.
      // Both sides have to be unambiguous, not just the live one: the
      // inventory can hold two identically named cards while only one of
      // them reports, and `.find()` would then pick a capacity at random.
      const inventoryMatches =
        effectiveGpuAdapter == null
          ? []
          : (hardwareInfo.gpus?.filter(
              (gpu) => gpu.name === effectiveGpuAdapter.name,
            ) ?? []);
      const totalLabel =
        effectiveGpuAdapter != null &&
        !effectiveGpuAdapter.isNameAmbiguous &&
        inventoryMatches.length === 1
          ? inventoryMatches[0].memorySizeDedicated
          : undefined;
      const kibPerUnit = totalLabel?.endsWith(" MB") ? 1024 : 1024 * 1024;
      const used = (gpuDedicatedMemoryKb / kibPerUnit).toFixed(1);
      substats.push({
        key: "vram",
        text:
          totalLabel != null && totalLabel !== "N/A"
            ? `VRAM ${used}/${totalLabel}`
            : `VRAM ${used} GB`,
      });
    }

    if (gpuFanSpeed != null) {
      substats.push({
        key: "fan",
        // VRAM stays an acronym in every supported language; "fan" is a
        // word, so it comes from the language files.
        text: t("pages.performance.substats.fan", {
          value: Math.round(gpuFanSpeed),
        }),
      });
    }
    return substats;
  }, [
    gpuClocks,
    gpuClockLimits,
    gpuDedicatedMemoryKb,
    gpuFanSpeed,
    effectiveGpuAdapter,
    hardwareInfo.gpus,
    t,
  ]);

  const currentMemoryUsage = memoryHistory.at(-1) ?? null;

  return (
    <section
      className={cn("grid gap-3 md:grid-cols-3", className)}
      aria-label={t("pages.performance.currentValues")}
      data-testid="performance-current-values"
    >
      <MetricInstrument
        metricId="cpu"
        label={t("pages.performance.metrics.cpu")}
        history={cpuHistory}
        color={toCssColor(settings.lineGraphColor.cpu)}
        substats={cpuSubstats}
        icon={<MetricIcon Glyph={CpuIcon} rgb={settings.lineGraphColor.cpu} />}
        staggered={staggerGauges && cpuTemperature != null}
        gauges={
          <>
            <DoughnutChart
              chartValue={cpuHistory.at(-1) ?? null}
              dataType="usage"
            />
            {cpuTemperature != null && (
              <DoughnutChart
                chartValue={cpuTemperature}
                dataType="temp"
                className={staggerGauges ? "mt-12" : ""}
              />
            )}
          </>
        }
      />
      <MetricInstrument
        metricId="memory"
        label={t("pages.performance.metrics.memory")}
        history={memoryHistory}
        color={toCssColor(settings.lineGraphColor.memory)}
        badge={memoryReadings.badge}
        substats={memorySubstats}
        icon={
          <MetricIcon Glyph={MemoryIcon} rgb={settings.lineGraphColor.memory} />
        }
        gauges={
          memoryReadings.usedValue != null &&
          memoryReadings.usedUnit != null ? (
            <DoughnutChart
              chartValue={memoryReadings.usedValue}
              usagePercentage={currentMemoryUsage ?? 0}
              dataType="memoryUsageValue"
              unit={memoryReadings.usedUnit}
            />
          ) : (
            <DoughnutChart chartValue={currentMemoryUsage} dataType="usage" />
          )
        }
      />
      <MetricInstrument
        metricId="gpu"
        label={t("pages.performance.metrics.gpu")}
        history={gpuHistory}
        color={toCssColor(settings.lineGraphColor.gpu)}
        substats={gpuSubstats}
        note={
          gpuHasNoReadings
            ? t("pages.performance.gpuNoLiveReadings")
            : undefined
        }
        identity={
          <GpuAdapterSelector
            adapters={gpuAdapters}
            selectedId={effectiveGpuId}
            onSelect={setSelectedGpuId}
          />
        }
        icon={
          <MetricIcon
            Glyph={GraphicsCardIcon}
            rgb={settings.lineGraphColor.gpu}
          />
        }
        staggered={staggerGauges && gpuTemperature != null}
        gauges={
          <>
            <DoughnutChart
              chartValue={gpuHistory.at(-1) ?? null}
              dataType="usage"
            />
            {gpuTemperature != null && (
              <DoughnutChart
                chartValue={gpuTemperature}
                dataType="temp"
                className={staggerGauges ? "mt-12" : ""}
              />
            )}
          </>
        }
      />
    </section>
  );
};
