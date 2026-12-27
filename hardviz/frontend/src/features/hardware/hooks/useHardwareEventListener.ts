import { useSetAtom } from "jotai";
import { useCallback, useEffect, useRef } from "react";
import { chartConfig } from "@/consts/chart";
import {
  asLiveGpuId,
  type LiveGpuId,
  liveGpuRecord,
  liveGpuSelection,
} from "@/features/hardware/gpuIdentity";
import {
  gpuClockHistoriesAtom,
  gpuClockLimitsMapAtom,
  gpuClocksMapAtom,
  gpuDedicatedMemoryKbMapAtom,
  gpuFanSpeedMapAtom,
  gpuNamesAtom,
  gpuTempMapAtom,
  gpuUsageHistoriesAtom,
  gpuUsageSourcesAtom,
} from "@/features/hardware/store/gpu";
import {
  cpuUsageHistoryAtom,
  memoryUsageHistoryAtom,
  processorsUsageHistoryAtom,
} from "@/features/hardware/store/liveUsage";
import {
  cpuPowerSupportAtom,
  powerDrawAtom,
  powerDrawAvailableAtom,
  powerDrawHistoryAtom,
} from "@/features/hardware/store/power";
import { selectedGpuIdAtom } from "@/features/hardware/store/selection";
import {
  cpuTempAtom,
  motherboardFanSpeedsAtom,
  motherboardFanSupportAtom,
  motherboardTempsAtom,
  sensorGuidanceAtom,
  sensorTempsAtom,
} from "@/features/hardware/store/sensors";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import { shallowEqualArray, shallowEqualRecord } from "@/lib/shallowEqual";
import {
  events,
  type HardwareMonitorUpdate_Serialize as HardwareMonitorUpdate,
  type TemperatureUnit,
} from "@/rspc/bindings";

const padHistory = (arr: (number | null)[]): (number | null)[] => {
  const padded = Array(Math.max(chartConfig.historyLengthSec - arr.length, 0))
    .fill(null)
    .concat(arr);
  return padded.slice(-chartConfig.historyLengthSec);
};

/**
 * Functional updates for values the listener rebuilds on every tick.
 *
 * Jotai skips notification when the written value is `Object.is`-equal, so
 * handing the previous reference back for an unchanged value is what stops
 * its subscribers from re-rendering once a second. Histories are not written
 * this way: they legitimately change on every sample.
 */
const keepRecord =
  <T extends object>(
    next: T,
    valueEqual?: (a: T[keyof T], b: T[keyof T]) => boolean,
  ) =>
  (previous: T): T =>
    shallowEqualRecord(previous, next, valueEqual) ? previous : next;

const keepArray =
  <T>(next: readonly T[], itemEqual?: (a: T, b: T) => boolean) =>
  (previous: T[]): T[] =>
    shallowEqualArray(previous, next, itemEqual) ? previous : [...next];

const MONITOR_SAMPLE_INTERVAL_MS = 1000;

const getMissingSampleCount = (elapsedMs: number): number =>
  Math.min(
    Math.max(Math.round(elapsedMs / MONITOR_SAMPLE_INTERVAL_MS) - 1, 0),
    chartConfig.historyLengthSec - 1,
  );

// One omitted sample can be a provider hiccup. Three consecutive visible
// samples establish that the adapter is no longer part of the live set while
// keeping unplug/fallback feedback within a few seconds at the 1 Hz cadence.
const GPU_RETIREMENT_MISSED_SAMPLES = 3;

/**
 * Listen for hardware monitor update events pushed from the backend.
 * Replaces the 4x useUsageUpdater polling hooks with a single event listener.
 */
export const useHardwareEventListener = () => {
  const gpuMissedSamples = useRef(new Map<LiveGpuId, number>());
  const lastVisibleUpdateAt = useRef<number | null>(null);
  const { settings } = useSettingsAtom();
  const lastTemperatureUnit = useRef<TemperatureUnit | null>(null);
  const setCpuHistory = useSetAtom(cpuUsageHistoryAtom);
  const setMemoryHistory = useSetAtom(memoryUsageHistoryAtom);
  const setGpuHistories = useSetAtom(gpuUsageHistoriesAtom);
  const setProcessorsHistory = useSetAtom(processorsUsageHistoryAtom);
  const setGpuTempMap = useSetAtom(gpuTempMapAtom);
  const setGpuNames = useSetAtom(gpuNamesAtom);
  const setGpuSources = useSetAtom(gpuUsageSourcesAtom);
  const setGpuMemoryMap = useSetAtom(gpuDedicatedMemoryKbMapAtom);
  const setGpuFanSpeedMap = useSetAtom(gpuFanSpeedMapAtom);
  const setGpuClocksMap = useSetAtom(gpuClocksMapAtom);
  const setGpuClockHistories = useSetAtom(gpuClockHistoriesAtom);
  const setGpuClockLimitsMap = useSetAtom(gpuClockLimitsMapAtom);
  const setSelectedGpuId = useSetAtom(selectedGpuIdAtom);
  const setCpuTemp = useSetAtom(cpuTempAtom);
  const setSensorTemps = useSetAtom(sensorTempsAtom);
  const setSensorGuidance = useSetAtom(sensorGuidanceAtom);
  const setMotherboardTemps = useSetAtom(motherboardTempsAtom);
  const setMotherboardFanSpeeds = useSetAtom(motherboardFanSpeedsAtom);
  const setMotherboardFanSupport = useSetAtom(motherboardFanSupportAtom);
  const setCpuPowerSupport = useSetAtom(cpuPowerSupportAtom);
  const setPowerDrawAvailable = useSetAtom(powerDrawAvailableAtom);
  const setPowerDraw = useSetAtom(powerDrawAtom);
  const setPowerDrawHistory = useSetAtom(powerDrawHistoryAtom);

  const handleHardwareUpdate = useCallback(
    (event: { payload: HardwareMonitorUpdate }) => {
      if (document.hidden) {
        return;
      }

      const updateReceivedAt = Date.now();
      // The App stops forwarding snapshots while the main window is hidden.
      // Keep the one-sample-per-second positions of the Power Draw and GPU
      // clock graphs honest when delivery resumes instead of presenting pre-hide values as recent.
      const missingSampleCount =
        lastVisibleUpdateAt.current == null
          ? 0
          : getMissingSampleCount(
              updateReceivedAt - lastVisibleUpdateAt.current,
            );
      lastVisibleUpdateAt.current = updateReceivedAt;
      const missingSamples = Array<number | null>(missingSampleCount).fill(
        null,
      );

      const {
        cpuUsage,
        memoryUsage,
        gpus,
        processorsUsage,
        cpuTemperature,
        sensorTemperatures,
        motherboardTemperatures,
        motherboardFanSpeeds,
        cpuPowerWatts,
        gpuPowerWatts,
        anePowerWatts,
        packagePowerWatts,
        cpuPowerSupport,
        motherboardFanSupport,
      } = event.payload;

      setSensorGuidance(
        keepArray(
          event.payload.externalComponentGuidanceCandidates.map(
            ({ key, component, usage }) => ({ key, component, usage }),
          ),
          shallowEqualRecord,
        ),
      );

      const currentGpuIds = gpus.map((gpu) => asLiveGpuId(gpu.gpuId));
      const currentGpuIdSet = new Set(currentGpuIds);
      const retiredGpuIds = new Set<LiveGpuId>();

      for (const gpuId of currentGpuIds) {
        gpuMissedSamples.current.set(gpuId, 0);
      }
      for (const [gpuId, missedSamples] of gpuMissedSamples.current) {
        if (currentGpuIdSet.has(gpuId)) {
          continue;
        }

        const nextMissedSamples = missedSamples + 1;
        if (nextMissedSamples >= GPU_RETIREMENT_MISSED_SAMPLES) {
          retiredGpuIds.add(gpuId);
          gpuMissedSamples.current.delete(gpuId);
        } else {
          gpuMissedSamples.current.set(gpuId, nextMissedSamples);
        }
      }
      const absentGpuIds = [...gpuMissedSamples.current.keys()].filter(
        (gpuId) => !currentGpuIdSet.has(gpuId),
      );

      setCpuHistory((prev) => padHistory([...prev, cpuUsage]));
      setMemoryHistory((prev) => padHistory([...prev, memoryUsage]));

      // CPU temperature (Windows thermal zones; null where unsupported)
      setCpuTemp(
        keepArray(
          cpuTemperature != null
            ? [{ name: "CPU", value: cpuTemperature }]
            : [],
          shallowEqualRecord,
        ),
      );

      // All named temperature sensors (thermal zones)
      setSensorTemps(keepArray(sensorTemperatures, shallowEqualRecord));
      setMotherboardTemps(
        keepArray(motherboardTemperatures, shallowEqualRecord),
      );
      setMotherboardFanSpeeds(
        keepArray(motherboardFanSpeeds, shallowEqualRecord),
      );
      setMotherboardFanSupport(motherboardFanSupport);
      setCpuPowerSupport(cpuPowerSupport);
      const powerDraw = {
        cpuWatts: cpuPowerWatts,
        gpuWatts: gpuPowerWatts,
        aneWatts: anePowerWatts,
        packageWatts: packagePowerWatts,
      };
      setPowerDraw(keepRecord(powerDraw));
      const hasPowerReading = Object.values(powerDraw).some(
        (value) => value != null,
      );
      if (hasPowerReading) {
        setPowerDrawAvailable(true);
      }
      setPowerDrawHistory((previous) => {
        const historyStarted = Object.values(previous).some(
          (history) => history.length > 0,
        );
        if (!hasPowerReading && !historyStarted) {
          return previous;
        }

        return {
          cpuWatts: padHistory([
            ...previous.cpuWatts,
            ...missingSamples,
            powerDraw.cpuWatts,
          ]),
          gpuWatts: padHistory([
            ...previous.gpuWatts,
            ...missingSamples,
            powerDraw.gpuWatts,
          ]),
          aneWatts: padHistory([
            ...previous.aneWatts,
            ...missingSamples,
            powerDraw.aneWatts,
          ]),
          packageWatts: padHistory([
            ...previous.packageWatts,
            ...missingSamples,
            powerDraw.packageWatts,
          ]),
        };
      });

      // Per-GPU usage histories
      setGpuHistories((prev) => {
        const next = { ...prev };

        for (const gpuId of retiredGpuIds) {
          delete next[gpuId];
        }
        for (const gpuId of absentGpuIds) {
          const history = next[gpuId];
          if (history != null) {
            next[gpuId] = padHistory([...history, null]);
          }
        }
        for (const gpu of gpus) {
          // The monitor-payload boundary: ids from the stream are branded
          // here and nowhere else. Stored or inventory-shaped intent stays an
          // `unresolved` selection until a lookup finds its live id.
          const gpuId = asLiveGpuId(gpu.gpuId);
          const history = next[gpuId];
          if (gpu.gpuUsage != null || history != null) {
            next[gpuId] = padHistory([...(history ?? []), gpu.gpuUsage]);
          }
        }

        return next;
      });

      // Temperature from all GPUs
      setGpuTempMap(
        keepRecord(
          liveGpuRecord(
            gpus
              .filter(
                (g): g is typeof g & { gpuTemperature: number } =>
                  g.gpuTemperature != null,
              )
              .map((g) => [
                asLiveGpuId(g.gpuId),
                { name: g.gpuName, value: g.gpuTemperature },
              ]),
          ),
          shallowEqualRecord,
        ),
      );

      // Names from all GPUs. Every sample carries one, and it is the only way
      // to name an adapter: live ids and the inventory's ids do not share a
      // namespace on any platform (see `gpuNamesAtom`).
      // Merged, not replaced: a name is an identity, not a reading. A
      // provider that drops one adapter from a single sample must not erase
      // the only record that the adapter exists, or the Performance selector
      // would jump to another GPU on a transient hiccup.
      setGpuNames((prev) => {
        const next = {
          ...prev,
          ...liveGpuRecord(
            gpus.map((gpu) => [asLiveGpuId(gpu.gpuId), gpu.gpuName]),
          ),
        };
        for (const gpuId of retiredGpuIds) {
          delete next[gpuId];
        }
        // Names rarely change, and everything that lists adapters hangs off
        // this reference.
        return shallowEqualRecord(prev, next) ? prev : next;
      });

      // Usage sources from all GPUs
      setGpuSources(
        keepRecord<Record<LiveGpuId, string | null>>(
          liveGpuRecord(
            gpus.map((gpu) => [asLiveGpuId(gpu.gpuId), gpu.gpuSource]),
          ),
        ),
      );

      // Dedicated memory is a per-sample reading. Replacing the map clears a
      // value when the adapter or the metric is absent instead of freezing it.
      setGpuMemoryMap(
        keepRecord<Record<LiveGpuId, number | null>>(
          liveGpuRecord(
            gpus
              .filter(
                (g): g is typeof g & { gpuDedicatedMemoryUsageKb: number } =>
                  g.gpuDedicatedMemoryUsageKb != null,
              )
              .map((gpu) => [
                asLiveGpuId(gpu.gpuId),
                gpu.gpuDedicatedMemoryUsageKb,
              ]),
          ),
        ),
      );

      // Fan speed from all GPUs
      setGpuFanSpeedMap(
        keepRecord(
          liveGpuRecord(
            gpus
              .filter(
                (g): g is typeof g & { gpuCoolerLevel: number } =>
                  g.gpuCoolerLevel != null,
              )
              .map((g) => [
                asLiveGpuId(g.gpuId),
                { name: g.gpuName, value: g.gpuCoolerLevel },
              ]),
          ),
          shallowEqualRecord,
        ),
      );

      setGpuClocksMap(
        keepRecord(
          liveGpuRecord(
            gpus.map((g) => [
              asLiveGpuId(g.gpuId),
              {
                coreMhz: g.gpuCoreClockMhz,
                memoryMhz: g.gpuMemoryClockMhz,
                support: g.gpuClockSupport,
              },
            ]),
          ),
          shallowEqualRecord,
        ),
      );

      // Per-GPU clock histories
      setGpuClockHistories((prev) => {
        const next = { ...prev };
        const append = (
          gpuId: LiveGpuId,
          coreMhz: number | null,
          memoryMhz: number | null,
        ) => {
          const history = next[gpuId];
          // Nothing to chart until the GPU reports a clock for the first time.
          if (history == null && coreMhz == null && memoryMhz == null) {
            return;
          }
          next[gpuId] = {
            coreMhz: padHistory([
              ...(history?.coreMhz ?? []),
              ...missingSamples,
              coreMhz,
            ]),
            memoryMhz: padHistory([
              ...(history?.memoryMhz ?? []),
              ...missingSamples,
              memoryMhz,
            ]),
          };
        };

        for (const gpuId of retiredGpuIds) {
          delete next[gpuId];
        }
        for (const gpuId of absentGpuIds) {
          append(gpuId, null, null);
        }
        for (const gpu of gpus) {
          append(
            asLiveGpuId(gpu.gpuId),
            gpu.gpuCoreClockMhz,
            gpu.gpuMemoryClockMhz,
          );
        }

        return next;
      });

      setGpuClockLimitsMap(
        keepRecord(
          liveGpuRecord(
            gpus.map((g) => [
              asLiveGpuId(g.gpuId),
              {
                reasons: g.gpuClockLimitReasons,
                support: g.gpuClockLimitSupport,
              },
            ]),
          ),
          (a, b) =>
            a.support === b.support && shallowEqualArray(a.reasons, b.reasons),
        ),
      );

      // Auto-select first GPU if none selected
      setSelectedGpuId((prev) =>
        prev != null
          ? prev
          : currentGpuIds.length > 0
            ? liveGpuSelection(currentGpuIds[0])
            : null,
      );

      setProcessorsHistory((prev) => {
        const next = [...prev, processorsUsage];
        return next.slice(-chartConfig.historyLengthSec);
      });
    },
    [
      setCpuHistory,
      setMemoryHistory,
      setGpuHistories,
      setGpuTempMap,
      setProcessorsHistory,
      setGpuNames,
      setGpuSources,
      setGpuMemoryMap,
      setGpuFanSpeedMap,
      setGpuClocksMap,
      setGpuClockHistories,
      setGpuClockLimitsMap,
      setSelectedGpuId,
      setCpuTemp,
      setSensorTemps,
      setSensorGuidance,
      setMotherboardTemps,
      setMotherboardFanSpeeds,
      setMotherboardFanSupport,
      setCpuPowerSupport,
      setPowerDrawAvailable,
      setPowerDraw,
      setPowerDrawHistory,
    ],
  );

  // GPU temperatures already on screen are in the previous unit. Clear them
  // when the unit changes so they are not shown until the next 1 Hz sample
  // replaces them. The first observed unit is the baseline, not a change.
  const { temperatureUnit } = settings;
  useEffect(() => {
    const previousUnit = lastTemperatureUnit.current;
    lastTemperatureUnit.current = temperatureUnit;
    if (previousUnit !== null && previousUnit !== temperatureUnit) {
      setGpuTempMap({});
    }
  }, [temperatureUnit, setGpuTempMap]);

  useEffect(() => {
    const unlisten = events.hardwareMonitorUpdate.listen(handleHardwareUpdate);

    return () => {
      unlisten.then((off) => off());
    };
  }, [handleHardwareUpdate]);
};
