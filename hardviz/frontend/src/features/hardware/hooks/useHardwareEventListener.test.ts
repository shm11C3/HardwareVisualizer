import { act, renderHook } from "@testing-library/react";
import { type Atom, createStore, Provider, useAtom } from "jotai";
import { createElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { chartConfig } from "@/consts/chart";
import { asLiveGpuId } from "@/features/hardware/gpuIdentity";
import { useHardwareEventListener } from "@/features/hardware/hooks/useHardwareEventListener";
import {
  gpuClockHistoriesAtom,
  gpuClockLimitsMapAtom,
  gpuClocksMapAtom,
  gpuDedicatedMemoryKbAtom,
  gpuDedicatedMemoryKbMapAtom,
  gpuFanSpeedAtom,
  gpuFanSpeedMapAtom,
  gpuNamesAtom,
  gpuTempAtom,
  gpuTempMapAtom,
  gpuUsageHistoriesAtom,
  gpuUsageSourceAtom,
  gpuUsageSourcesAtom,
  graphicUsageHistoryAtom,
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
import type {
  GpuMonitorData_Serialize as GpuMonitorData,
  HardwareMonitorUpdate_Serialize as HardwareMonitorUpdate,
} from "@/rspc/bindings";

// ── Mock ──

type ListenCallback = (event: { payload: HardwareMonitorUpdate }) => void;

const mockUnlisten = vi.fn();
let capturedCallback: ListenCallback | null = null;

vi.mock("@/rspc/bindings", () => ({
  events: {
    hardwareMonitorUpdate: {
      listen: vi.fn((cb: ListenCallback) => {
        capturedCallback = cb;
        return Promise.resolve(mockUnlisten);
      }),
    },
  },
}));

let mockTemperatureUnit: "C" | "F" = "C";

vi.mock("@/hooks/settings/useSettingsAtom", () => ({
  useSettingsAtom: () => ({
    settings: { temperatureUnit: mockTemperatureUnit },
  }),
}));

// ── Helpers ──

const emit = (payload: HardwareMonitorUpdate) => {
  if (!capturedCallback) throw new Error("listener not registered");
  capturedCallback({ payload });
};

const makeGpu = (overrides: Partial<GpuMonitorData> = {}): GpuMonitorData => ({
  gpuId: "nvapi:0",
  gpuName: "TestGPU",
  gpuUsage: 70,
  gpuTemperature: 65,
  gpuSource: "IOKit",
  gpuDedicatedMemoryUsageKb: null,
  gpuCoolerLevel: null,
  gpuCoreClockMhz: null,
  gpuMemoryClockMhz: null,
  gpuClockSupport: "unknown",
  gpuClockLimitReasons: [],
  gpuClockLimitSupport: "unknown",
  ...overrides,
});

const makePayload = (
  overrides: Partial<Omit<HardwareMonitorUpdate, "gpus">> & {
    gpus?: GpuMonitorData[];
  } = {},
): HardwareMonitorUpdate => {
  const { gpus, ...rest } = overrides;
  return {
    cpuUsage: 50,
    memoryUsage: 60,
    gpus: gpus ?? [makeGpu()],
    processorsUsage: [40, 50],
    cpuPowerWatts: null,
    gpuPowerWatts: null,
    anePowerWatts: null,
    packagePowerWatts: null,
    cpuPowerSupport: "supported",
    cpuTemperature: null,
    sensorTemperatures: [],
    motherboardTemperatures: [],
    motherboardFanSpeeds: [],
    motherboardFanSupport: "supported",
    externalComponentGuidanceCandidates: [],
    ...rest,
  };
};

const setDocumentHidden = (hidden: boolean) => {
  Object.defineProperty(document, "hidden", {
    configurable: true,
    value: hidden,
  });
};

// ── Tests ──

describe("useHardwareEventListener", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    capturedCallback = null;
    mockTemperatureUnit = "C";
    setDocumentHidden(false);
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  // ── Listener registration / cleanup ──

  it("registers event listener on mount", () => {
    renderHook(() => useHardwareEventListener(), { wrapper: Provider });

    expect(capturedCallback).not.toBeNull();
  });

  it("calls unlisten on unmount", async () => {
    const { unmount } = renderHook(() => useHardwareEventListener(), {
      wrapper: Provider,
    });

    unmount();
    await act(async () => {
      await Promise.resolve();
    });

    expect(mockUnlisten).toHaveBeenCalledTimes(1);
  });

  // ── CPU history ──

  it("appends cpuUsage to cpuUsageHistoryAtom", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(cpuUsageHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload({ cpuUsage: 42 })));

    const history = result.current;
    expect(history).toHaveLength(chartConfig.historyLengthSec);
    expect(history[history.length - 1]).toBe(42);
  });

  it("ignores hardware update events while the document is hidden", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(cpuUsageHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    setDocumentHidden(true);
    act(() => emit(makePayload({ cpuUsage: 42 })));

    expect(result.current).toEqual([]);
  });

  // ── Memory history ──

  it("appends memoryUsage to memoryUsageHistoryAtom", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(memoryUsageHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload({ memoryUsage: 75 })));

    const history = result.current;
    expect(history).toHaveLength(chartConfig.historyLengthSec);
    expect(history[history.length - 1]).toBe(75);
  });

  // ── Padding ──

  it("pads history with null when shorter than historyLengthSec", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(cpuUsageHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload({ cpuUsage: 10 })));

    const history = result.current;
    expect(history).toHaveLength(chartConfig.historyLengthSec);
    // First elements are null padding
    expect(history[0]).toBeNull();
    expect(history[history.length - 1]).toBe(10);
  });

  // ── History limit ──

  it("trims history exceeding historyLengthSec", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(cpuUsageHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    // Emit historyLengthSec + 5 events
    act(() => {
      for (let i = 0; i < chartConfig.historyLengthSec + 5; i++) {
        emit(makePayload({ cpuUsage: i }));
      }
    });

    const history = result.current;
    expect(history).toHaveLength(chartConfig.historyLengthSec);
    // Oldest values should have been dropped
    expect(history[0]).toBe(5);
    expect(history[history.length - 1]).toBe(chartConfig.historyLengthSec + 4);
  });

  // ── GPU usage ──

  it("appends gpuUsage to graphicUsageHistoryAtom when not null", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(graphicUsageHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload({ gpus: [makeGpu({ gpuUsage: 85 })] })));

    const history = result.current;
    expect(history[history.length - 1]).toBe(85);
  });

  it("does not update graphicUsageHistoryAtom when gpuUsage is null", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(graphicUsageHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload({ gpus: [makeGpu({ gpuUsage: null })] })));

    expect(result.current).toEqual([]);
  });

  // ── GPU temperature ──

  it("updates gpuTempAtom as NameValue[] when gpuName and gpuTemperature are present", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [temp] = useAtom(gpuTempAtom);
        return temp;
      },
      { wrapper: Provider },
    );

    act(() =>
      emit(
        makePayload({
          gpus: [makeGpu({ gpuName: "RTX 4090", gpuTemperature: 72 })],
        }),
      ),
    );

    expect(result.current).toEqual([{ name: "RTX 4090", value: 72 }]);
  });

  it("does not update gpuTempAtom when gpuTemperature is null", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [temp] = useAtom(gpuTempAtom);
        return temp;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload({ gpus: [makeGpu({ gpuTemperature: null })] })));

    expect(result.current).toEqual([]);
  });

  describe("temperature unit change", () => {
    const renderWithGpuTemperature = () =>
      renderHook(
        () => {
          useHardwareEventListener();
          const [temperatures] = useAtom(gpuTempMapAtom);
          return temperatures;
        },
        { wrapper: Provider },
      );

    it("clears the GPU temperature map when the temperature unit changes", () => {
      const { result, rerender } = renderWithGpuTemperature();
      act(() => emit(makePayload({ gpus: [makeGpu({ gpuTemperature: 65 })] })));
      expect(Object.values(result.current)).toHaveLength(1);

      mockTemperatureUnit = "F";
      rerender();

      expect(result.current).toEqual({});
    });

    it("does not clear the GPU temperature map for the first observed unit", () => {
      const store = createStore();
      store.set(gpuTempMapAtom, {
        [asLiveGpuId("nvapi:0")]: { name: "TestGPU", value: 65 },
      });
      mockTemperatureUnit = "F";

      renderHook(() => useHardwareEventListener(), {
        wrapper: ({ children }) => createElement(Provider, { store }, children),
      });

      expect(Object.values(store.get(gpuTempMapAtom))).toHaveLength(1);
    });
  });

  // ── CPU temperature ──

  it("sets cpuTempAtom when cpuTemperature is present", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [temp] = useAtom(cpuTempAtom);
        return temp;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload({ cpuTemperature: 48 })));

    expect(result.current).toEqual([{ name: "CPU", value: 48 }]);
  });

  it("clears cpuTempAtom when cpuTemperature is null", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [temp] = useAtom(cpuTempAtom);
        return temp;
      },
      { wrapper: Provider },
    );

    act(() => {
      emit(makePayload({ cpuTemperature: 48 }));
      emit(makePayload({ cpuTemperature: null }));
    });

    expect(result.current).toEqual([]);
  });

  // ── Sensor temperatures ──

  it("sets sensorTempsAtom from sensorTemperatures", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [sensors] = useAtom(sensorTempsAtom);
        return sensors;
      },
      { wrapper: Provider },
    );

    act(() =>
      emit(
        makePayload({
          sensorTemperatures: [
            { name: "CPUZ", value: 48 },
            { name: "TZ01", value: 40 },
          ],
        }),
      ),
    );

    expect(result.current).toEqual([
      { name: "CPUZ", value: 48 },
      { name: "TZ01", value: 40 },
    ]);
  });

  it("clears sensorTempsAtom when sensorTemperatures is empty", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [sensors] = useAtom(sensorTempsAtom);
        return sensors;
      },
      { wrapper: Provider },
    );

    act(() => {
      emit(makePayload({ sensorTemperatures: [{ name: "TZ00", value: 45 }] }));
      emit(makePayload({ sensorTemperatures: [] }));
    });

    expect(result.current).toEqual([]);
  });

  // Motherboard Super I/O sensors

  it("replaces all power readings on every live update", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [power] = useAtom(powerDrawAtom);
        return power;
      },
      { wrapper: Provider },
    );

    act(() =>
      emit(
        makePayload({
          cpuPowerWatts: 10.1,
          gpuPowerWatts: 2.2,
          anePowerWatts: null,
          packagePowerWatts: null,
        }),
      ),
    );

    expect(result.current).toEqual({
      cpuWatts: 10.1,
      gpuWatts: 2.2,
      aneWatts: null,
      packageWatts: null,
    });
  });

  it("stores explicit power and fan hardware support independently of readings", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [powerSupport] = useAtom(cpuPowerSupportAtom);
        const [fanSupport] = useAtom(motherboardFanSupportAtom);
        return { powerSupport, fanSupport };
      },
      { wrapper: Provider },
    );

    act(() =>
      emit(
        makePayload({
          cpuPowerSupport: "unsupported",
          motherboardFanSupport: "supported",
          externalComponentGuidanceCandidates: [],
        }),
      ),
    );

    expect(result.current).toEqual({
      powerSupport: "unsupported",
      fanSupport: "supported",
    });
  });

  it("keeps power capability after a transient empty update", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [available] = useAtom(powerDrawAvailableAtom);
        const [power] = useAtom(powerDrawAtom);
        return { available, power };
      },
      { wrapper: Provider },
    );

    act(() => {
      emit(makePayload({ cpuPowerWatts: 10.1 }));
      emit(makePayload());
    });

    expect(result.current.available).toBe(true);
    expect(result.current.power).toEqual({
      cpuWatts: null,
      gpuWatts: null,
      aneWatts: null,
      packageWatts: null,
    });
  });

  it("retains nullable Power Draw samples for the full short window", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(powerDrawHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    act(() => {
      emit(
        makePayload({
          cpuPowerWatts: 10.1,
          gpuPowerWatts: 2.2,
          anePowerWatts: null,
          packagePowerWatts: null,
        }),
      );
      emit(makePayload());
    });

    expect(result.current.cpuWatts).toHaveLength(chartConfig.historyLengthSec);
    expect(result.current.cpuWatts.slice(-2)).toEqual([10.1, null]);
    expect(result.current.gpuWatts.slice(-2)).toEqual([2.2, null]);
    expect(result.current.aneWatts.slice(-2)).toEqual([null, null]);
    expect(result.current.packageWatts.slice(-2)).toEqual([null, null]);
  });

  it("inserts nullable Power Draw gaps for elapsed hidden time", () => {
    const dateNow = vi
      .spyOn(Date, "now")
      .mockReturnValueOnce(1_000)
      .mockReturnValueOnce(5_000);
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(powerDrawHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    act(() =>
      emit(
        makePayload({
          cpuPowerWatts: 10.1,
          gpuPowerWatts: 2.2,
          anePowerWatts: 3.3,
          packagePowerWatts: 15.6,
        }),
      ),
    );
    setDocumentHidden(true);
    act(() =>
      emit(
        makePayload({
          cpuPowerWatts: 99.9,
          gpuPowerWatts: 99.9,
          anePowerWatts: 99.9,
          packagePowerWatts: 99.9,
        }),
      ),
    );
    setDocumentHidden(false);
    act(() =>
      emit(
        makePayload({
          cpuPowerWatts: 20.2,
          gpuPowerWatts: 4.4,
          anePowerWatts: 6.6,
          packagePowerWatts: 31.2,
        }),
      ),
    );

    expect(result.current.cpuWatts.slice(-5)).toEqual([
      10.1,
      null,
      null,
      null,
      20.2,
    ]);
    expect(result.current.gpuWatts.slice(-5)).toEqual([
      2.2,
      null,
      null,
      null,
      4.4,
    ]);
    expect(result.current.aneWatts.slice(-5)).toEqual([
      3.3,
      null,
      null,
      null,
      6.6,
    ]);
    expect(result.current.packageWatts.slice(-5)).toEqual([
      15.6,
      null,
      null,
      null,
      31.2,
    ]);
    expect(dateNow).toHaveBeenCalledTimes(2);
  });

  it("does not allocate Power Draw history before capability is established", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(powerDrawHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload()));

    expect(result.current).toEqual({
      cpuWatts: [],
      gpuWatts: [],
      aneWatts: [],
      packageWatts: [],
    });
  });

  it("sets motherboardTempsAtom from motherboardTemperatures", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [sensors] = useAtom(motherboardTempsAtom);
        return sensors;
      },
      { wrapper: Provider },
    );

    act(() =>
      emit(
        makePayload({
          motherboardTemperatures: [
            { name: "SYSTIN", value: 41, source: "NCT6799D / Super I/O" },
            { name: "CPUTIN", value: 52, source: "NCT6799D / Super I/O" },
          ],
        }),
      ),
    );

    expect(result.current).toEqual([
      { name: "SYSTIN", value: 41, source: "NCT6799D / Super I/O" },
      { name: "CPUTIN", value: 52, source: "NCT6799D / Super I/O" },
    ]);
  });

  it("sets motherboardFanSpeedsAtom and preserves inactive zero RPM", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [fans] = useAtom(motherboardFanSpeedsAtom);
        return fans;
      },
      { wrapper: Provider },
    );

    act(() =>
      emit(
        makePayload({
          motherboardFanSpeeds: [
            {
              name: "Fan 1",
              rpm: 0,
              status: "inactive",
              source: "NCT6799D / Super I/O",
            },
          ],
        }),
      ),
    );

    expect(result.current).toEqual([
      {
        name: "Fan 1",
        rpm: 0,
        status: "inactive",
        source: "NCT6799D / Super I/O",
      },
    ]);
  });

  it("clears motherboard sensor atoms when payload arrays are empty", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [temps] = useAtom(motherboardTempsAtom);
        const [fans] = useAtom(motherboardFanSpeedsAtom);
        return { temps, fans };
      },
      { wrapper: Provider },
    );

    act(() => {
      emit(
        makePayload({
          motherboardTemperatures: [
            { name: "SYSTIN", value: 41, source: "NCT6799D / Super I/O" },
          ],
          motherboardFanSpeeds: [
            {
              name: "Fan 1",
              rpm: 1200,
              status: "active",
              source: "NCT6799D / Super I/O",
            },
          ],
        }),
      );
      emit(
        makePayload({
          motherboardTemperatures: [],
          motherboardFanSpeeds: [],
        }),
      );
    });

    expect(result.current).toEqual({ temps: [], fans: [] });
  });

  // ── GPU source ──

  it("updates gpuUsageSourceAtom when gpuSource is not null", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [source] = useAtom(gpuUsageSourceAtom);
        return source;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload({ gpus: [makeGpu({ gpuSource: "NVAPI" })] })));

    expect(result.current).toBe("NVAPI");
  });

  it("sets gpuUsageSourceAtom to null when no GPUs are present", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [source] = useAtom(gpuUsageSourceAtom);
        return source;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload({ gpus: [] })));

    expect(result.current).toBeNull();
  });

  // ── Processor usage ──

  it("appends processorsUsage to processorsUsageHistoryAtom", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(processorsUsageHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload({ processorsUsage: [10, 20, 30] })));

    const history = result.current;
    expect(history).toHaveLength(1);
    expect(history[0]).toEqual([10, 20, 30]);
  });

  it("trims processorsUsageHistoryAtom exceeding historyLengthSec", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [history] = useAtom(processorsUsageHistoryAtom);
        return history;
      },
      { wrapper: Provider },
    );

    act(() => {
      for (let i = 0; i < chartConfig.historyLengthSec + 3; i++) {
        emit(makePayload({ processorsUsage: [i, i + 1] }));
      }
    });

    const history = result.current;
    expect(history).toHaveLength(chartConfig.historyLengthSec);
    expect(history[0]).toEqual([3, 4]);
  });

  // ── GPU dedicated memory ──

  it("updates gpuDedicatedMemoryKbAtom when gpuDedicatedMemoryUsageKb is not null", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [mem] = useAtom(gpuDedicatedMemoryKbAtom);
        return mem;
      },
      { wrapper: Provider },
    );

    act(() =>
      emit(
        makePayload({
          gpus: [makeGpu({ gpuDedicatedMemoryUsageKb: 4096 })],
        }),
      ),
    );

    expect(result.current).toBe(4096);
  });

  it("does not update gpuDedicatedMemoryKbAtom when gpuDedicatedMemoryUsageKb is null", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [mem] = useAtom(gpuDedicatedMemoryKbAtom);
        return mem;
      },
      { wrapper: Provider },
    );

    act(() =>
      emit(
        makePayload({
          gpus: [makeGpu({ gpuDedicatedMemoryUsageKb: null })],
        }),
      ),
    );

    expect(result.current).toBeNull();
  });

  // ── GPU fan speed (cooler) ──

  it("updates gpuFanSpeedAtom when gpuCoolerLevel and gpuName are present", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [fan] = useAtom(gpuFanSpeedAtom);
        return fan;
      },
      { wrapper: Provider },
    );

    act(() =>
      emit(
        makePayload({
          gpus: [makeGpu({ gpuName: "RTX 4090", gpuCoolerLevel: 55 })],
        }),
      ),
    );

    expect(result.current).toEqual([{ name: "RTX 4090", value: 55 }]);
  });

  it("does not update gpuFanSpeedAtom when gpuCoolerLevel is null", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [fan] = useAtom(gpuFanSpeedAtom);
        return fan;
      },
      { wrapper: Provider },
    );

    act(() => emit(makePayload({ gpus: [makeGpu({ gpuCoolerLevel: null })] })));

    expect(result.current).toEqual([]);
  });

  it("stores each GPU's clocks and drops a clock that stops reporting", () => {
    const store = createStore();
    renderHook(() => useHardwareEventListener(), {
      wrapper: ({ children }) => createElement(Provider, { store }, children),
    });
    const nvidia = makeGpu({
      gpuId: "nvapi:1",
      gpuCoreClockMhz: 2610,
      gpuMemoryClockMhz: 1188,
      gpuClockSupport: "supported",
    });
    const amd = makeGpu({
      gpuId: "pci:3:0:0",
      gpuClockSupport: "unsupported",
    });

    act(() => emit(makePayload({ gpus: [nvidia, amd] })));
    const first = store.get(gpuClocksMapAtom);
    expect(first).toEqual({
      "nvapi:1": { coreMhz: 2610, memoryMhz: 1188, support: "supported" },
      "pci:3:0:0": { coreMhz: null, memoryMhz: null, support: "unsupported" },
    });

    act(() => emit(makePayload({ gpus: [nvidia, amd] })));
    expect(store.get(gpuClocksMapAtom)).toBe(first);

    act(() =>
      emit(makePayload({ gpus: [{ ...nvidia, gpuCoreClockMhz: null }, amd] })),
    );
    expect(store.get(gpuClocksMapAtom)).toMatchObject({
      "nvapi:1": { coreMhz: null, memoryMhz: 1188 },
    });
  });

  it("keeps a clock history per GPU with gaps for missing samples", () => {
    vi.spyOn(Date, "now").mockReturnValueOnce(1_000).mockReturnValueOnce(4_000);
    const store = createStore();
    renderHook(() => useHardwareEventListener(), {
      wrapper: ({ children }) => createElement(Provider, { store }, children),
    });
    const nvidia = makeGpu({
      gpuId: "nvapi:1",
      gpuCoreClockMhz: 2610,
      gpuMemoryClockMhz: 1188,
      gpuClockSupport: "supported",
    });
    const amd = makeGpu({
      gpuId: "pci:3:0:0",
      gpuClockSupport: "unsupported",
    });
    const history = () =>
      store.get(gpuClockHistoriesAtom)[asLiveGpuId("nvapi:1")];

    act(() => emit(makePayload({ gpus: [nvidia, amd] })));
    // Three seconds later: the two samples in between were never delivered.
    act(() =>
      emit(makePayload({ gpus: [{ ...nvidia, gpuCoreClockMhz: 1800 }, amd] })),
    );

    expect(history().coreMhz).toHaveLength(chartConfig.historyLengthSec);
    expect(history().coreMhz.slice(-4)).toEqual([2610, null, null, 1800]);
    expect(history().memoryMhz.slice(-4)).toEqual([1188, null, null, 1188]);
    // An adapter that never reported a clock gets no history, not zeros.
    expect(Object.keys(store.get(gpuClockHistoriesAtom))).toEqual(["nvapi:1"]);
  });

  it("marks clock samples missing while an adapter is absent, then retires it", () => {
    const store = createStore();
    renderHook(() => useHardwareEventListener(), {
      wrapper: ({ children }) => createElement(Provider, { store }, children),
    });
    const id = asLiveGpuId("nvapi:1");
    act(() =>
      emit(
        makePayload({
          gpus: [makeGpu({ gpuId: "nvapi:1", gpuCoreClockMhz: 2610 })],
        }),
      ),
    );

    act(() => emit(makePayload({ gpus: [] })));
    expect(store.get(gpuClockHistoriesAtom)[id].coreMhz.slice(-2)).toEqual([
      2610,
      null,
    ]);

    act(() => emit(makePayload({ gpus: [] })));
    act(() => emit(makePayload({ gpus: [] })));
    expect(store.get(gpuClockHistoriesAtom)).toEqual({});
  });

  it("stores each GPU's clock limits and follows a reason that changes", () => {
    const store = createStore();
    renderHook(() => useHardwareEventListener(), {
      wrapper: ({ children }) => createElement(Provider, { store }, children),
    });
    const nvidia = (reasons: GpuMonitorData["gpuClockLimitReasons"]) =>
      makeGpu({
        gpuId: "nvapi:1",
        gpuClockLimitReasons: reasons,
        gpuClockLimitSupport: "supported",
      });
    const amd = makeGpu({
      gpuId: "pci:3:0:0",
      gpuClockLimitSupport: "unsupported",
    });

    act(() => emit(makePayload({ gpus: [nvidia(["powerLimit"]), amd] })));
    const first = store.get(gpuClockLimitsMapAtom);
    expect(first).toEqual({
      "nvapi:1": { reasons: ["powerLimit"], support: "supported" },
      "pci:3:0:0": { reasons: [], support: "unsupported" },
    });

    act(() => emit(makePayload({ gpus: [nvidia(["powerLimit"]), amd] })));
    expect(store.get(gpuClockLimitsMapAtom)).toBe(first);

    act(() => emit(makePayload({ gpus: [nvidia(["thermal"]), amd] })));
    expect(store.get(gpuClockLimitsMapAtom)).toMatchObject({
      "nvapi:1": { reasons: ["thermal"] },
    });
  });

  // ── Reference stability (subscription granularity, #1638) ──

  describe("reference stability", () => {
    it("does not notify sensor guidance readers when only diagnostic detail changes", () => {
      const store = createStore();
      renderHook(() => useHardwareEventListener(), {
        wrapper: ({ children }) => createElement(Provider, { store }, children),
      });
      const candidate: HardwareMonitorUpdate["externalComponentGuidanceCandidates"][number] =
        {
          key: "pawnio:cpu-package-temperature:v1",
          component: "pawnio",
          usage: "cpuPackageTemperature",
          reasonKind: "missing",
          missingSignals: ["cpu-temperature"],
          affectedDeviceCount: null,
          diagnosticDetail: "Service unavailable",
        };
      act(() =>
        emit(makePayload({ externalComponentGuidanceCandidates: [candidate] })),
      );
      const previous = store.get(sensorGuidanceAtom);
      const onGuidance = vi.fn();
      const unsubscribe = store.sub(sensorGuidanceAtom, onGuidance);

      act(() =>
        emit(
          makePayload({
            cpuUsage: 51,
            externalComponentGuidanceCandidates: [
              { ...candidate, diagnosticDetail: "Connection retry" },
            ],
          }),
        ),
      );

      expect(store.get(sensorGuidanceAtom)).toBe(previous);
      expect(onGuidance).not.toHaveBeenCalled();

      act(() => emit(makePayload()));
      expect(store.get(sensorGuidanceAtom)).toEqual([]);
      expect(onGuidance).toHaveBeenCalledTimes(1);
      unsubscribe();
    });

    const richGpu = () =>
      makeGpu({
        gpuDedicatedMemoryUsageKb: 2048,
        gpuCoolerLevel: 40,
      });
    const richPayload = (overrides: Partial<HardwareMonitorUpdate> = {}) =>
      makePayload({
        gpus: [richGpu()],
        cpuTemperature: 55,
        sensorTemperatures: [{ name: "TZ01", value: 40 }],
        motherboardTemperatures: [
          { name: "SYSTIN", value: 38, source: "Super I/O" },
        ],
        motherboardFanSpeeds: [
          { name: "Fan 1", rpm: 1200, status: "active", source: "Super I/O" },
        ],
        cpuPowerWatts: 12,
        ...overrides,
      });

    const unchangedAtoms: ReadonlyArray<readonly [string, Atom<unknown>]> = [
      ["gpuNames", gpuNamesAtom],
      ["gpuUsageSources", gpuUsageSourcesAtom],
      ["gpuDedicatedMemoryKbMap", gpuDedicatedMemoryKbMapAtom],
      ["gpuTempMap", gpuTempMapAtom],
      ["gpuFanSpeedMap", gpuFanSpeedMapAtom],
      ["gpuClocksMap", gpuClocksMapAtom],
      ["gpuClockLimitsMap", gpuClockLimitsMapAtom],
      ["cpuTemp", cpuTempAtom],
      ["sensorTemps", sensorTempsAtom],
      ["motherboardTemps", motherboardTempsAtom],
      ["motherboardFanSpeeds", motherboardFanSpeedsAtom],
      ["powerDraw", powerDrawAtom],
    ];

    const mountWithStore = () => {
      const store = createStore();
      renderHook(() => useHardwareEventListener(), {
        wrapper: ({ children }) => createElement(Provider, { store }, children),
      });
      return store;
    };

    it.each(unchangedAtoms)(
      "keeps the %s reference when the next sample carries the same value",
      (_name, atom) => {
        const store = mountWithStore();
        act(() => emit(richPayload()));
        const first = store.get(atom);

        act(() => emit(richPayload({ cpuUsage: 51 })));

        expect(store.get(atom)).toBe(first);
      },
    );

    it("does not notify subscribers of an unchanged value", () => {
      const store = mountWithStore();
      act(() => emit(richPayload()));
      const onNames = vi.fn();
      const onTemps = vi.fn();
      store.sub(gpuNamesAtom, onNames);
      store.sub(gpuTempMapAtom, onTemps);

      act(() => emit(richPayload()));

      expect(onNames).not.toHaveBeenCalled();
      expect(onTemps).not.toHaveBeenCalled();
    });

    it("publishes a new reference when a value changes", () => {
      const store = mountWithStore();
      act(() => emit(richPayload()));
      const names = store.get(gpuNamesAtom);
      const temps = store.get(gpuTempMapAtom);
      const sensors = store.get(sensorTempsAtom);

      act(() =>
        emit(
          richPayload({
            gpus: [{ ...richGpu(), gpuName: "Renamed", gpuTemperature: 66 }],
            sensorTemperatures: [{ name: "TZ01", value: 41 }],
          }),
        ),
      );

      expect(store.get(gpuNamesAtom)).not.toBe(names);
      expect(store.get(gpuNamesAtom)).toEqual({ "nvapi:0": "Renamed" });
      expect(store.get(gpuTempMapAtom)).not.toBe(temps);
      expect(store.get(gpuTempMapAtom)).toEqual({
        "nvapi:0": { name: "Renamed", value: 66 },
      });
      expect(store.get(sensorTempsAtom)).not.toBe(sensors);
      expect(store.get(sensorTempsAtom)).toEqual([{ name: "TZ01", value: 41 }]);
    });

    it("still writes the history atoms on every sample", () => {
      const store = mountWithStore();
      act(() => emit(richPayload()));
      const cpu = store.get(cpuUsageHistoryAtom);
      const gpuHistories = store.get(gpuUsageHistoriesAtom);

      act(() => emit(richPayload()));

      expect(store.get(cpuUsageHistoryAtom)).not.toBe(cpu);
      expect(store.get(gpuUsageHistoriesAtom)).not.toBe(gpuHistories);
    });
  });

  // ── Consecutive events ──

  it("accumulates values across multiple events", () => {
    const { result } = renderHook(
      () => {
        useHardwareEventListener();
        const [cpu] = useAtom(cpuUsageHistoryAtom);
        const [mem] = useAtom(memoryUsageHistoryAtom);
        return { cpu, mem };
      },
      { wrapper: Provider },
    );

    act(() => {
      emit(makePayload({ cpuUsage: 10, memoryUsage: 20 }));
      emit(makePayload({ cpuUsage: 30, memoryUsage: 40 }));
      emit(makePayload({ cpuUsage: 50, memoryUsage: 60 }));
    });

    const { cpu, mem } = result.current;
    expect(cpu).toHaveLength(chartConfig.historyLengthSec);
    expect(cpu.slice(-3)).toEqual([10, 30, 50]);
    expect(mem.slice(-3)).toEqual([20, 40, 60]);
  });

  // ── Multi-GPU ──

  describe("multi-GPU support", () => {
    it("tracks separate usage histories per GPU", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [histories] = useAtom(gpuUsageHistoriesAtom);
          return histories;
        },
        { wrapper: Provider },
      );

      act(() =>
        emit(
          makePayload({
            gpus: [
              makeGpu({ gpuId: "nvapi:0", gpuUsage: 50 }),
              makeGpu({ gpuId: "nvapi:1", gpuUsage: 80 }),
            ],
          }),
        ),
      );

      const histories = result.current;
      const [gpu0, gpu1] = [asLiveGpuId("nvapi:0"), asLiveGpuId("nvapi:1")];
      expect(histories[gpu0][histories[gpu0].length - 1]).toBe(50);
      expect(histories[gpu1][histories[gpu1].length - 1]).toBe(80);
    });

    it("auto-selects first GPU ID when selectedGpuIdAtom is null", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [selection] = useAtom(selectedGpuIdAtom);
          return selection;
        },
        { wrapper: Provider },
      );

      act(() =>
        emit(
          makePayload({
            gpus: [
              makeGpu({ gpuId: "nvapi:0" }),
              makeGpu({ gpuId: "nvapi:1" }),
            ],
          }),
        ),
      );

      // The stream minted this id, so the auto-selection is live, not intent.
      expect(result.current).toEqual({ kind: "live", id: "nvapi:0" });
    });

    it("does not change selectedGpuIdAtom once set", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [selection] = useAtom(selectedGpuIdAtom);
          return selection;
        },
        { wrapper: Provider },
      );

      act(() => {
        emit(makePayload({ gpus: [makeGpu({ gpuId: "nvapi:0" })] }));
        emit(makePayload({ gpus: [makeGpu({ gpuId: "nvapi:1" })] }));
      });

      expect(result.current?.id).toBe("nvapi:0");
    });

    it("graphicUsageHistoryAtom resolves to selected GPU history", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [history] = useAtom(graphicUsageHistoryAtom);
          return history;
        },
        { wrapper: Provider },
      );

      act(() =>
        emit(
          makePayload({
            gpus: [
              makeGpu({ gpuId: "nvapi:0", gpuUsage: 42 }),
              makeGpu({ gpuId: "nvapi:1", gpuUsage: 99 }),
            ],
          }),
        ),
      );

      const history = result.current;
      expect(history[history.length - 1]).toBe(42);
    });

    it("stores temperature per GPU in gpuTempMapAtom", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [map] = useAtom(gpuTempMapAtom);
          return map;
        },
        { wrapper: Provider },
      );

      act(() =>
        emit(
          makePayload({
            gpus: [
              makeGpu({
                gpuId: "nvapi:0",
                gpuName: "GPU A",
                gpuTemperature: 60,
              }),
              makeGpu({
                gpuId: "nvapi:1",
                gpuName: "GPU B",
                gpuTemperature: 75,
              }),
            ],
          }),
        ),
      );

      expect(result.current).toEqual({
        "nvapi:0": { name: "GPU A", value: 60 },
        "nvapi:1": { name: "GPU B", value: 75 },
      });
    });

    it("derives gpuTempAtom as NameValues from all GPUs", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [temp] = useAtom(gpuTempAtom);
          return temp;
        },
        { wrapper: Provider },
      );

      act(() =>
        emit(
          makePayload({
            gpus: [
              makeGpu({
                gpuId: "nvapi:0",
                gpuName: "GPU A",
                gpuTemperature: 60,
              }),
              makeGpu({
                gpuId: "nvapi:1",
                gpuName: "GPU B",
                gpuTemperature: 75,
              }),
            ],
          }),
        ),
      );

      expect(result.current).toEqual([
        { name: "GPU A", value: 60 },
        { name: "GPU B", value: 75 },
      ]);
    });

    it("stores fan speed per GPU in gpuFanSpeedMapAtom", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [map] = useAtom(gpuFanSpeedMapAtom);
          return map;
        },
        { wrapper: Provider },
      );

      act(() =>
        emit(
          makePayload({
            gpus: [
              makeGpu({
                gpuId: "nvapi:0",
                gpuName: "GPU A",
                gpuCoolerLevel: 40,
              }),
              makeGpu({
                gpuId: "nvapi:1",
                gpuName: "GPU B",
                gpuCoolerLevel: 65,
              }),
            ],
          }),
        ),
      );

      expect(result.current).toEqual({
        "nvapi:0": { name: "GPU A", value: 40 },
        "nvapi:1": { name: "GPU B", value: 65 },
      });
    });

    it("derives gpuFanSpeedAtom as NameValues from all GPUs", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [fan] = useAtom(gpuFanSpeedAtom);
          return fan;
        },
        { wrapper: Provider },
      );

      act(() =>
        emit(
          makePayload({
            gpus: [
              makeGpu({
                gpuId: "nvapi:0",
                gpuName: "GPU A",
                gpuCoolerLevel: 40,
              }),
              makeGpu({
                gpuId: "nvapi:1",
                gpuName: "GPU B",
                gpuCoolerLevel: 65,
              }),
            ],
          }),
        ),
      );

      expect(result.current).toEqual([
        { name: "GPU A", value: 40 },
        { name: "GPU B", value: 65 },
      ]);
    });

    it("tracks the reported name for every GPU, whatever it reports", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [names] = useAtom(gpuNamesAtom);
          return names;
        },
        { wrapper: Provider },
      );

      act(() =>
        emit(
          makePayload({
            gpus: [
              makeGpu({
                gpuId: "nvapi:12345",
                gpuName: "NVIDIA GeForce RTX 4080",
              }),
              // Reports nothing but its own identity: the Performance screen
              // still has to be able to name and select it.
              makeGpu({
                gpuId: "pci:0:2:0",
                gpuName: "Intel UHD Graphics 770",
                gpuUsage: null,
                gpuTemperature: null,
                gpuCoolerLevel: null,
                gpuDedicatedMemoryUsageKb: null,
              }),
            ],
          }),
        ),
      );

      expect(result.current).toEqual({
        "nvapi:12345": "NVIDIA GeForce RTX 4080",
        "pci:0:2:0": "Intel UHD Graphics 770",
      });
    });

    it("keeps a known adapter's name when a sample omits it", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [names] = useAtom(gpuNamesAtom);
          return names;
        },
        { wrapper: Provider },
      );

      act(() => {
        emit(
          makePayload({
            gpus: [
              makeGpu({ gpuId: "nvapi:0", gpuName: "GeForce RTX 4080" }),
              makeGpu({ gpuId: "pci:0:2:0", gpuName: "UHD Graphics 770" }),
            ],
          }),
        );
        // A provider hiccup drops one adapter from a single sample. A name is
        // identity, not a reading, so it must not vanish with it.
        emit(
          makePayload({
            gpus: [makeGpu({ gpuId: "nvapi:0", gpuName: "GeForce RTX 4080" })],
          }),
        );
      });

      expect(result.current).toEqual({
        "nvapi:0": "GeForce RTX 4080",
        "pci:0:2:0": "UHD Graphics 770",
      });
    });

    it("marks one omitted sample as unavailable without retiring the adapter", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [histories] = useAtom(gpuUsageHistoriesAtom);
          const [names] = useAtom(gpuNamesAtom);
          const [temperatures] = useAtom(gpuTempMapAtom);
          const [fanSpeeds] = useAtom(gpuFanSpeedMapAtom);
          const [memory] = useAtom(gpuDedicatedMemoryKbMapAtom);
          return { histories, names, temperatures, fanSpeeds, memory };
        },
        { wrapper: Provider },
      );

      act(() => {
        emit(
          makePayload({
            gpus: [
              makeGpu({
                gpuId: "nvapi:0",
                gpuName: "GPU A",
                gpuUsage: 40,
                gpuTemperature: 60,
                gpuCoolerLevel: 50,
                gpuDedicatedMemoryUsageKb: 2048,
              }),
              makeGpu({ gpuId: "nvapi:1", gpuName: "GPU B" }),
            ],
          }),
        );
        emit(
          makePayload({
            gpus: [makeGpu({ gpuId: "nvapi:1", gpuName: "GPU B" })],
          }),
        );
      });

      expect(result.current.names[asLiveGpuId("nvapi:0")]).toBe("GPU A");
      expect(
        result.current.histories[asLiveGpuId("nvapi:0")].at(-1),
      ).toBeNull();
      expect(result.current.temperatures).not.toHaveProperty("nvapi:0");
      expect(result.current.fanSpeeds).not.toHaveProperty("nvapi:0");
      expect(result.current.memory).not.toHaveProperty("nvapi:0");
    });

    it("retires an adapter after three omitted samples and falls back without deleting intent", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [histories] = useAtom(gpuUsageHistoriesAtom);
          const [names] = useAtom(gpuNamesAtom);
          const [selection] = useAtom(selectedGpuIdAtom);
          const selectedGpuId = selection?.id ?? null;
          const [effectiveHistory] = useAtom(graphicUsageHistoryAtom);
          return { histories, names, selectedGpuId, effectiveHistory };
        },
        { wrapper: Provider },
      );

      act(() => {
        emit(
          makePayload({
            gpus: [
              makeGpu({ gpuId: "nvapi:0", gpuName: "GPU A", gpuUsage: 40 }),
              makeGpu({ gpuId: "nvapi:1", gpuName: "GPU B", gpuUsage: 70 }),
            ],
          }),
        );
        for (let missed = 0; missed < 3; missed += 1) {
          emit(
            makePayload({
              gpus: [
                makeGpu({
                  gpuId: "nvapi:1",
                  gpuName: "GPU B",
                  gpuUsage: 70 + missed,
                }),
              ],
            }),
          );
        }
      });

      expect(result.current.names).not.toHaveProperty("nvapi:0");
      expect(result.current.histories).not.toHaveProperty("nvapi:0");
      expect(result.current.selectedGpuId).toBe("nvapi:0");
      expect(result.current.effectiveHistory.at(-1)).toBe(72);
    });

    it("resets the retirement grace period when an adapter reports again", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [names] = useAtom(gpuNamesAtom);
          return names;
        },
        { wrapper: Provider },
      );

      const gpuA = makeGpu({ gpuId: "nvapi:0", gpuName: "GPU A" });
      const gpuB = makeGpu({ gpuId: "nvapi:1", gpuName: "GPU B" });

      act(() => {
        emit(makePayload({ gpus: [gpuA, gpuB] }));
        emit(makePayload({ gpus: [gpuB] }));
        emit(makePayload({ gpus: [gpuB] }));
        emit(makePayload({ gpus: [gpuA, gpuB] }));
        emit(makePayload({ gpus: [gpuB] }));
        emit(makePayload({ gpus: [gpuB] }));
      });

      expect(result.current[asLiveGpuId("nvapi:0")]).toBe("GPU A");
    });

    it("tracks usage sources for all GPUs", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [sources] = useAtom(gpuUsageSourcesAtom);
          return sources;
        },
        { wrapper: Provider },
      );

      act(() =>
        emit(
          makePayload({
            gpus: [
              makeGpu({ gpuId: "nvapi:0", gpuSource: "NVAPI" }),
              makeGpu({ gpuId: "nvapi:1", gpuSource: "D3DKMT" }),
            ],
          }),
        ),
      );

      expect(result.current).toEqual({
        "nvapi:0": "NVAPI",
        "nvapi:1": "D3DKMT",
      });
    });

    it("tracks dedicated memory for all GPUs", () => {
      const { result } = renderHook(
        () => {
          useHardwareEventListener();
          const [map] = useAtom(gpuDedicatedMemoryKbMapAtom);
          return map;
        },
        { wrapper: Provider },
      );

      act(() =>
        emit(
          makePayload({
            gpus: [
              makeGpu({
                gpuId: "nvapi:0",
                gpuDedicatedMemoryUsageKb: 2048,
              }),
              makeGpu({
                gpuId: "nvapi:1",
                gpuDedicatedMemoryUsageKb: 4096,
              }),
            ],
          }),
        ),
      );

      expect(result.current).toEqual({
        "nvapi:0": 2048,
        "nvapi:1": 4096,
      });
    });
  });
});
