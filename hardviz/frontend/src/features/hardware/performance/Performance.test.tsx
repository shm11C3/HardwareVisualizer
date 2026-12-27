import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createStore, Provider } from "jotai";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  asLiveGpuId,
  type LiveGpuId,
  liveGpuSelection,
} from "@/features/hardware/gpuIdentity";
import {
  gpuClockLimitsMapAtom,
  gpuClocksMapAtom,
  gpuDedicatedMemoryKbMapAtom,
  gpuNamesAtom,
  gpuTempMapAtom,
  gpuUsageHistoriesAtom,
} from "@/features/hardware/store/gpu";
import {
  cpuUsageHistoryAtom,
  memoryUsageHistoryAtom,
} from "@/features/hardware/store/liveUsage";
import {
  powerDrawAtom,
  powerDrawAvailableAtom,
} from "@/features/hardware/store/power";
import { selectedGpuIdAtom } from "@/features/hardware/store/selection";
import { cpuTempAtom } from "@/features/hardware/store/sensors";
import { Performance } from "./Performance";

/** Seeds mint live ids the way the event listener does at the boundary. */
// biome-ignore format: keep the generic arrow readable
const liveMap = <T,>(map: Record<string, T>) =>
  map as unknown as Record<LiveGpuId, T>;

import type {
  PerformanceCustomLayout,
  PerformancePanelColumns,
  PerformancePanelId,
  PerformancePowerMode,
  PerformanceView,
} from "./types/performanceLayout";

const state = vi.hoisted(() => ({
  isPending: false,
  view: "panels" as PerformanceView,
  columns: 1 as PerformancePanelColumns,
  compactExpanded: false,
  powerMode: "current" as PerformancePowerMode,
  setPowerMode: vi.fn(),
  customLayout: {
    order: [
      "usageGraphs",
      "processTable",
      "perCore",
      "motherboardSensors",
      "power",
    ],
    visible: ["usageGraphs", "processTable", "power"],
  } as PerformanceCustomLayout,
  discoveredPanels: [] as PerformancePanelId[],
  freshVisiblePanels: [] as PerformancePanelId[],
  markPanelsDiscovered: vi.fn(),
  chartRenders: { cpu: 0, memory: 0, gpu: 0 },
  processRenders: 0,
  gpus: null as
    | null
    | {
        id: string;
        name: string;
        vendorName: string;
        clock: number;
        memorySize: string;
        memorySizeDedicated: string;
        coreCount: string | null;
      }[],
}));

const gpuFixture = (id: string, name: string) => ({
  id,
  name,
  vendorName: "Vendor",
  clock: 2100,
  memorySize: "8 GB",
  memorySizeDedicated: "8 GB",
  coreCount: null,
});

const settings = vi.hoisted(() => ({
  graphFitToWindow: false,
  graphMarginPx: 16,
  graphSize: "xl",
  lineGraphMix: false,
  temperatureUnit: "C" as "C" | "F",
  displayTargets: ["cpu", "memory", "gpu"],
  powerDisplayTargets: ["cpu", "gpu", "package"],
  lineGraphColor: {
    cpu: "75, 192, 192",
    memory: "255, 99, 132",
    gpu: "255, 206, 86",
  },
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    // Interpolated values are appended so tests can assert on what the string
    // actually carries, not just which key was reached.
    t: (key: string, params?: Record<string, unknown>) =>
      params == null ? key : `${key} ${Object.values(params).join(" ")}`,
  }),
}));

vi.mock("@/hooks/settings/useSettingsAtom", () => ({
  useSettingsAtom: () => ({ settings }),
}));

vi.mock("@/hooks/appearance/useBurnInShift", () => ({
  useBurnInShift: () => ({
    rootStyle: {},
    shiftStyle: {},
    rootClassName: "",
    shiftClassName: "",
  }),
}));

vi.mock("@/features/hardware/hooks/useHardwareInfoAtom", () => ({
  useHardwareInfoAtom: () => ({
    hardwareInfo: {
      cpu: null,
      memory: null,
      gpus: state.gpus,
      storage: [],
      motherboard: null,
    },
    init: vi.fn().mockResolvedValue(undefined),
  }),
}));

vi.mock("@/components/charts/DoughnutChart", () => ({
  DoughnutChart: ({
    chartValue,
    dataType,
    unit,
  }: {
    chartValue: number | null;
    dataType: "usage" | "temp" | "memoryUsageValue";
    unit?: string;
  }) => (
    <div data-testid={`doughnut-${dataType}`}>
      {chartValue == null
        ? "—"
        : `${chartValue}${
            dataType === "temp"
              ? "°C"
              : dataType === "memoryUsageValue"
                ? unit
                : "%"
          }`}
    </div>
  ),
}));

vi.mock("@/components/charts/LineChart", () => ({
  LineChartComponent: (props: {
    dataType?: "cpu" | "memory" | "gpu";
    lineGraphMix: boolean;
  }) => {
    const dataType = props.dataType ?? "cpu";
    state.chartRenders[dataType] += 1;
    return <div data-testid={`chart-${dataType}`} />;
  },
}));

vi.mock("@/features/hardware/dashboard/components/ProcessTable", () => ({
  ProcessesTable: () => {
    state.processRenders += 1;
    return <div data-testid="live-process-table" />;
  },
}));

vi.mock("./hooks/usePerformanceLayout", () => ({
  usePerformanceLayout: () => ({
    view: state.view,
    setView: vi.fn(),
    columns: state.columns,
    setColumns: vi.fn(),
    powerMode: state.powerMode,
    setPowerMode: state.setPowerMode,
    compactExpanded: state.compactExpanded,
    setCompactExpanded: vi.fn(),
    customLayout: state.customLayout,
    freshVisiblePanels: state.freshVisiblePanels,
    discoveredPanels: state.discoveredPanels,
    markPanelsDiscovered: state.markPanelsDiscovered,
    togglePanel: vi.fn(),
    handlePanelDragEnd: vi.fn(),
    isPending: state.isPending,
  }),
}));

vi.mock("./components/PowerDrawChart", () => ({
  PowerDrawChart: () => <div data-testid="performance-power-graph" />,
}));

describe("Performance", () => {
  beforeEach(() => {
    state.isPending = false;
    state.view = "panels";
    state.columns = 1;
    state.compactExpanded = false;
    state.powerMode = "current";
    state.setPowerMode.mockClear();
    state.customLayout = {
      order: [
        "usageGraphs",
        "processTable",
        "perCore",
        "motherboardSensors",
        "power",
      ],
      visible: ["usageGraphs", "processTable", "power"],
    };
    state.discoveredPanels = [];
    // A Windows fresh layout: every panel but the cooling and power devices.
    state.freshVisiblePanels = [
      "usageGraphs",
      "processTable",
      "perCore",
      "motherboardSensors",
      "power",
      "network",
    ];
    state.markPanelsDiscovered.mockClear();
    state.chartRenders = { cpu: 0, memory: 0, gpu: 0 };
    state.processRenders = 0;
    state.gpus = null;
    settings.temperatureUnit = "C";
    settings.powerDisplayTargets = ["cpu", "gpu", "package"];
  });

  afterEach(cleanup);

  it("limits a CPU tick to the mounted CPU chart instead of fanning out across charts", () => {
    const store = createStore();
    store.set(cpuUsageHistoryAtom, [20]);
    store.set(memoryUsageHistoryAtom, [40]);

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(state.chartRenders).toEqual({ cpu: 1, memory: 1, gpu: 1 });

    act(() => store.set(cpuUsageHistoryAtom, [20, 30]));

    expect(state.chartRenders).toEqual({ cpu: 2, memory: 1, gpu: 1 });
    expect(state.processRenders).toBe(1);
  });

  it("keeps a GPU tick out of the panels that do not show GPU data", () => {
    // The GPU atoms are rewritten on every sample. A subscription in the
    // Performance parent would rerender the whole screen once a second.
    const store = createStore();
    store.set(gpuUsageHistoriesAtom, liveMap({ "gpu-1": [25] }));

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const before = { ...state.chartRenders, process: state.processRenders };

    act(() => store.set(gpuUsageHistoriesAtom, liveMap({ "gpu-1": [25, 40] })));

    expect(state.processRenders).toBe(before.process);
    expect(state.chartRenders.cpu).toBe(before.cpu);
    expect(state.chartRenders.memory).toBe(before.memory);
  });

  it("mounts only the dense strip in Compact", () => {
    state.view = "compact";

    render(<Performance />);

    expect(screen.getByTestId("performance-compact-strip")).toBeVisible();
    expect(screen.queryByTestId("performance-current-values")).toBeNull();
    expect(screen.queryByTestId("performance-usage-graphs")).toBeNull();
    expect(screen.queryByTestId("live-process-table")).toBeNull();
    expect(state.chartRenders).toEqual({ cpu: 0, memory: 0, gpu: 0 });
  });

  it("drops every other surface in the expanded Compact view", () => {
    state.view = "compact";
    state.compactExpanded = true;

    render(<Performance />);

    expect(
      screen.getByTestId("performance-compact-fullscreen"),
    ).toBeInTheDocument();
    expect(screen.getByTestId("performance-compact-strip")).toBeVisible();
    expect(screen.getByTestId("performance-compact-collapse")).toBeVisible();
    // No screen chrome survives: no view switcher, no title, no panels.
    expect(screen.queryByTestId("performance-screen")).toBeNull();
    expect(screen.queryByRole("tab")).toBeNull();
    expect(screen.queryByTestId("performance-usage-graphs")).toBeNull();
  });

  it("mounts only the graph in Monitor", () => {
    state.view = "monitor";

    render(<Performance />);

    expect(screen.getByTestId("performance-usage-graphs")).toBeVisible();
    expect(screen.queryByTestId("performance-current-values")).toBeNull();
    expect(screen.queryByTestId("live-process-table")).toBeNull();
  });

  it("shows a switchable current Power Draw rail after capability is established", async () => {
    state.view = "monitor";
    const user = userEvent.setup();
    const store = createStore();
    store.set(powerDrawAvailableAtom, true);
    store.set(powerDrawAtom, {
      cpuWatts: 10.1,
      gpuWatts: 2.2,
      aneWatts: null,
      packageWatts: 12.3,
    });

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(screen.getByTestId("performance-power-mode-switcher")).toBeVisible();
    expect(screen.getByTestId("performance-monitor-power-rail")).toBeVisible();
    expect(screen.queryByTestId("performance-power-graph")).toBeNull();

    await user.click(
      screen.getByRole("tab", {
        name: "pages.performance.powerModes.graph",
      }),
    );

    expect(state.setPowerMode).toHaveBeenCalledWith("graph");
  });

  it("shows the short-window Power Draw graph in Graph mode", () => {
    state.view = "monitor";
    state.powerMode = "graph";
    const store = createStore();
    store.set(powerDrawAvailableAtom, true);

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(screen.getByTestId("performance-power-graph")).toBeVisible();
    expect(screen.queryByTestId("performance-monitor-power-rail")).toBeNull();
    expect(screen.getByTestId("performance-usage-graphs")).toBeVisible();
  });

  it("shares the Power Draw mode between the Panels power panel and Monitor", async () => {
    const user = userEvent.setup();
    const store = createStore();
    store.set(powerDrawAvailableAtom, true);
    store.set(powerDrawAtom, {
      cpuWatts: 10.1,
      gpuWatts: 2.2,
      aneWatts: null,
      packageWatts: 12.3,
    });
    const view = render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const powerPanel = screen.getByTestId("performance-panel-power");
    expect(
      within(powerPanel).getByTestId("performance-power-mode-switcher"),
    ).toBeVisible();
    expect(screen.getByText("10.1 W")).toBeVisible();

    await user.click(
      within(powerPanel).getByRole("tab", {
        name: "pages.performance.powerModes.graph",
      }),
    );
    expect(state.setPowerMode).toHaveBeenCalledWith("graph");

    state.powerMode = "graph";
    view.rerender(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );
    expect(
      within(screen.getByTestId("performance-panel-power")).getByTestId(
        "performance-power-graph",
      ),
    ).toBeVisible();

    state.view = "monitor";
    view.rerender(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );
    expect(screen.getByTestId("performance-power-graph")).toBeVisible();
    expect(screen.getByTestId("performance-power-mode-switcher")).toBeVisible();
  });

  it("keeps Power Draw controls and surfaces hidden without a selected target", () => {
    state.view = "monitor";
    settings.powerDisplayTargets = [];
    const store = createStore();
    store.set(powerDrawAvailableAtom, true);

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(screen.queryByTestId("performance-power-mode-switcher")).toBeNull();
    expect(screen.queryByTestId("performance-monitor-power-rail")).toBeNull();
    expect(screen.queryByTestId("performance-power-graph")).toBeNull();
    expect(screen.getByTestId("performance-usage-graphs")).toBeVisible();
  });

  it("keeps the Panels Power panel hidden without a selected target", () => {
    settings.powerDisplayTargets = [];
    const store = createStore();
    store.set(powerDrawAvailableAtom, true);

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(screen.queryByTestId("performance-panel-power")).toBeNull();
    expect(screen.getByTestId("performance-usage-graphs")).toBeVisible();
  });

  it("keeps Usage Graphs out of the 1 Hz current Power Draw render path", () => {
    state.view = "monitor";
    const store = createStore();
    store.set(powerDrawAvailableAtom, true);

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const before = { ...state.chartRenders };

    act(() =>
      store.set(powerDrawAtom, {
        cpuWatts: 10.1,
        gpuWatts: 2.2,
        aneWatts: null,
        packageWatts: 12.3,
      }),
    );

    expect(state.chartRenders).toEqual(before);
  });

  it("keeps hidden panels unmounted in the panels view", () => {
    state.customLayout = {
      order: [
        "usageGraphs",
        "processTable",
        "perCore",
        "motherboardSensors",
        "power",
      ],
      visible: ["usageGraphs"],
    };

    render(<Performance />);

    expect(screen.getByTestId("performance-current-values")).toBeVisible();
    expect(screen.getByTestId("performance-usage-graphs")).toBeVisible();
    expect(screen.queryByTestId("live-process-table")).toBeNull();
    expect(screen.queryByTestId("performance-panel-perCore")).toBeNull();
  });

  it("keeps the Power panel mounted after capability is established", () => {
    const store = createStore();
    const view = render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(screen.queryByTestId("performance-panel-power")).toBeNull();

    act(() => {
      store.set(powerDrawAtom, {
        cpuWatts: 10.1,
        gpuWatts: 2.2,
        aneWatts: 0.3,
        packageWatts: 12.6,
      });
      store.set(powerDrawAvailableAtom, true);
    });

    expect(screen.getByTestId("performance-panel-power")).toBeVisible();

    act(() =>
      store.set(powerDrawAtom, {
        cpuWatts: null,
        gpuWatts: null,
        aneWatts: null,
        packageWatts: null,
      }),
    );

    expect(screen.getByTestId("performance-panel-power")).toBeVisible();
    view.unmount();
  });

  it("shows the temperature for the GPU selected by the usage history", () => {
    const store = createStore();
    store.set(selectedGpuIdAtom, liveGpuSelection(asLiveGpuId("gpu-2")));
    store.set(
      gpuUsageHistoriesAtom,
      liveMap({
        "gpu-1": [25],
        "gpu-2": [50],
      }),
    );
    store.set(
      gpuTempMapAtom,
      liveMap({
        "gpu-1": { name: "GPU 1", value: 45 },
        "gpu-2": { name: "GPU 2", value: 67 },
      }),
    );

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(screen.getByTestId("performance-metric-gpu")).toHaveTextContent(
      "67°C",
    );
  });

  it("leaves visible gaps between unavailable sparkline samples", () => {
    const store = createStore();
    store.set(cpuUsageHistoryAtom, [10, 20, null, 30, 40]);

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(
      screen.getByTestId("performance-metric-cpu").querySelectorAll("polyline"),
    ).toHaveLength(2);
  });

  it("uses one effective GPU for history and temperature fallbacks", () => {
    const store = createStore();
    // A selection left over from an adapter that is no longer detected: it
    // appears in no live map and in no detected list, so it cannot be honored.
    store.set(selectedGpuIdAtom, liveGpuSelection(asLiveGpuId("removed-gpu")));
    store.set(
      gpuUsageHistoriesAtom,
      liveMap({
        "gpu-1": [25],
      }),
    );
    store.set(
      gpuTempMapAtom,
      liveMap({
        "gpu-1": { name: "GPU 1", value: 45 },
        "gpu-2": { name: "GPU 2", value: 67 },
      }),
    );

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const gpuMetric = screen.getByTestId("performance-metric-gpu");
    expect(gpuMetric).toHaveTextContent("25%");
    expect(gpuMetric).toHaveTextContent("45°C");
    expect(gpuMetric).not.toHaveTextContent("67°C");
  });

  it("names the adapter behind the GPU readings without offering a choice there is none of", () => {
    const store = createStore();
    state.gpus = [gpuFixture("gpu-1", "NVIDIA GeForce RTX 4080")];
    store.set(gpuNamesAtom, liveMap({ "gpu-1": "NVIDIA GeForce RTX 4080" }));
    store.set(gpuUsageHistoriesAtom, liveMap({ "gpu-1": [42] }));

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(screen.getByTestId("performance-gpu-adapter")).toHaveTextContent(
      "GeForce RTX 4080",
    );
    expect(screen.queryByTestId("performance-gpu-selector")).toBeNull();
  });

  it("shows the selected GPU's own clocks and says when they are unsupported", () => {
    const store = createStore();
    store.set(
      gpuNamesAtom,
      liveMap({ "nvapi:1": "GeForce", "pci:3:0:0": "Radeon" }),
    );
    store.set(
      gpuUsageHistoriesAtom,
      liveMap({ "nvapi:1": [25], "pci:3:0:0": [10] }),
    );
    store.set(
      gpuClocksMapAtom,
      liveMap({
        "nvapi:1": { coreMhz: 2610, memoryMhz: 1188, support: "supported" },
        "pci:3:0:0": { coreMhz: null, memoryMhz: null, support: "unsupported" },
      }),
    );
    store.set(selectedGpuIdAtom, liveGpuSelection(asLiveGpuId("nvapi:1")));

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const gpu = screen.getByTestId("performance-metric-gpu");
    expect(gpu).toHaveTextContent("substats.gpuCoreClock 2610");
    expect(gpu).toHaveTextContent("substats.gpuMemoryClock 1188");
    expect(gpu).not.toHaveTextContent("gpuClockUnsupported");

    act(() =>
      store.set(selectedGpuIdAtom, liveGpuSelection(asLiveGpuId("pci:3:0:0"))),
    );
    expect(gpu).toHaveTextContent("substats.gpuClockUnsupported");
    expect(gpu).not.toHaveTextContent("gpuCoreClock");
    expect(gpu).not.toHaveTextContent("gpuMemoryClock");
  });

  it("claims nothing about clocks while support is unknown", () => {
    const store = createStore();
    store.set(gpuUsageHistoriesAtom, liveMap({ "nvapi:1": [25] }));
    store.set(
      gpuClocksMapAtom,
      liveMap({
        "nvapi:1": { coreMhz: null, memoryMhz: null, support: "unknown" },
      }),
    );

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(screen.getByTestId("performance-metric-gpu")).not.toHaveTextContent(
      /Clock/,
    );
  });

  it("names a clock limit of the selected GPU only when it is worth attention", () => {
    const store = createStore();
    store.set(
      gpuUsageHistoriesAtom,
      liveMap({ "nvapi:1": [25], "nvapi:2": [5], "pci:3:0:0": [10] }),
    );
    store.set(
      gpuClockLimitsMapAtom,
      liveMap({
        "nvapi:1": {
          reasons: [
            "powerLimit",
            "thermal",
            "hardwareSlowdown",
            "voltageReliability",
          ],
          support: "supported",
        },
        "nvapi:2": {
          reasons: [
            "voltageReliability",
            "clockSetting",
            "syncBoost",
            "idle",
            "other",
          ],
          support: "supported",
        },
        "pci:3:0:0": { reasons: [], support: "unsupported" },
      }),
    );
    const select = (id: string) =>
      store.set(selectedGpuIdAtom, liveGpuSelection(asLiveGpuId(id)));
    select("nvapi:1");

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const gpu = screen.getByTestId("performance-metric-gpu");
    expect(gpu).toHaveTextContent(
      /gpuClockLimit .*gpuClockLimitReasons\.powerLimit, .*gpuClockLimitReasons\.thermal, .*gpuClockLimitReasons\.hardwareSlowdown/,
    );
    expect(gpu).not.toHaveTextContent(/voltageReliability/);

    act(() => select("nvapi:2"));
    expect(gpu).not.toHaveTextContent(/gpuClockLimit/);

    act(() => select("pci:3:0:0"));
    expect(gpu).not.toHaveTextContent(/gpuClockLimit/);
  });

  it("drops the VRAM total when the inventory name cannot pick out one card", () => {
    const store = createStore();
    // Two identical cards in the inventory, only one of them reporting. The
    // live side looks unambiguous, but the name still cannot say which
    // capacity belongs to the reading.
    state.gpus = [
      gpuFixture("inventory-a", "NVIDIA GeForce RTX 4090"),
      gpuFixture("inventory-b", "NVIDIA GeForce RTX 4090"),
    ];
    store.set(gpuNamesAtom, liveMap({ "nvapi:1": "NVIDIA GeForce RTX 4090" }));
    store.set(gpuUsageHistoriesAtom, liveMap({ "nvapi:1": [40] }));
    store.set(
      gpuDedicatedMemoryKbMapAtom,
      liveMap({ "nvapi:1": 4 * 1024 * 1024 }),
    );

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const gpuMetric = screen.getByTestId("performance-metric-gpu");
    expect(gpuMetric).toHaveTextContent("VRAM 4.0 GB");
    expect(gpuMetric).not.toHaveTextContent("VRAM 4.0/8 GB");
  });

  it.each([
    ["8 GB", "VRAM 4.0/8 GB"],
    ["8192 MB", "VRAM 4096.0/8192 MB"],
  ])("uses the VRAM total's unit when capacity is %s", (capacity, label) => {
    const store = createStore();
    const name = "NVIDIA GeForce RTX 4060";
    const inventory = gpuFixture("272514048", name);
    state.gpus = [{ ...inventory, memorySizeDedicated: capacity }];
    store.set(gpuNamesAtom, liveMap({ "nvapi:272514048": name }));
    store.set(gpuUsageHistoriesAtom, liveMap({ "nvapi:272514048": [40] }));
    store.set(
      gpuDedicatedMemoryKbMapAtom,
      liveMap({ "nvapi:272514048": 4 * 1024 * 1024 }),
    );

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(screen.getByTestId("performance-metric-gpu")).toHaveTextContent(
      label,
    );
  });

  it("moves every GPU reading to the adapter the user picks", () => {
    const store = createStore();
    state.gpus = [
      gpuFixture("gpu-1", "NVIDIA GeForce RTX 4080"),
      gpuFixture("gpu-2", "Intel UHD Graphics 770"),
    ];
    store.set(
      gpuNamesAtom,
      liveMap({
        "gpu-1": "NVIDIA GeForce RTX 4080",
        "gpu-2": "Intel UHD Graphics 770",
      }),
    );
    store.set(gpuUsageHistoriesAtom, liveMap({ "gpu-1": [25], "gpu-2": [50] }));
    store.set(
      gpuTempMapAtom,
      liveMap({
        "gpu-1": { name: "GPU 1", value: 45 },
        "gpu-2": { name: "GPU 2", value: 67 },
      }),
    );

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const gpuMetric = screen.getByTestId("performance-metric-gpu");
    expect(gpuMetric).toHaveTextContent("25%");
    expect(gpuMetric).toHaveTextContent("45°C");

    act(() => {
      screen.getByRole("button", { name: "Intel UHD Graphics 770" }).click();
    });

    expect(store.get(selectedGpuIdAtom)?.id).toBe("gpu-2");
    expect(gpuMetric).toHaveTextContent("50%");
    expect(gpuMetric).toHaveTextContent("67°C");
    expect(gpuMetric).not.toHaveTextContent("45°C");
    expect(
      screen.getByRole("button", { name: "Intel UHD Graphics 770" }),
    ).toHaveAttribute("aria-pressed", "true");
  });

  it("keeps a silent adapter selected and says so instead of borrowing readings", () => {
    const store = createStore();
    state.gpus = [
      gpuFixture("gpu-1", "NVIDIA GeForce RTX 4080"),
      gpuFixture("gpu-2", "Intel UHD Graphics 770"),
    ];
    store.set(selectedGpuIdAtom, liveGpuSelection(asLiveGpuId("gpu-2")));
    // gpu-2 named itself in the stream but reported no values at all.
    store.set(
      gpuNamesAtom,
      liveMap({
        "gpu-1": "NVIDIA GeForce RTX 4080",
        "gpu-2": "Intel UHD Graphics 770",
      }),
    );
    store.set(gpuUsageHistoriesAtom, liveMap({ "gpu-1": [25] }));
    store.set(
      gpuTempMapAtom,
      liveMap({ "gpu-1": { name: "GPU 1", value: 45 } }),
    );

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const gpuMetric = screen.getByTestId("performance-metric-gpu");
    expect(gpuMetric).toHaveTextContent("pages.performance.gpuNoLiveReadings");
    expect(gpuMetric).not.toHaveTextContent("25%");
    expect(gpuMetric).not.toHaveTextContent("45°C");
    // The rest of the adapter's information stays reachable.
    expect(
      screen.getByRole("button", { name: "Intel UHD Graphics 770" }),
    ).toHaveAttribute("aria-pressed", "true");
  });

  it("does not call an adapter unavailable before the first sample arrives", () => {
    const store = createStore();
    state.gpus = [gpuFixture("gpu-1", "NVIDIA GeForce RTX 4080")];
    store.set(gpuNamesAtom, liveMap({ "gpu-1": "NVIDIA GeForce RTX 4080" }));

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    expect(screen.getByTestId("performance-metric-gpu")).not.toHaveTextContent(
      "pages.performance.gpuNoLiveReadings",
    );
  });

  it("says why a Compact row is dashed when its adapter is silent", () => {
    const store = createStore();
    state.view = "compact";
    store.set(selectedGpuIdAtom, liveGpuSelection(asLiveGpuId("gpu-2")));
    store.set(
      gpuNamesAtom,
      liveMap({
        "gpu-1": "NVIDIA GeForce RTX 4080",
        "gpu-2": "Intel UHD Graphics 770",
      }),
    );
    store.set(gpuUsageHistoriesAtom, liveMap({ "gpu-1": [25] }));

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const strip = screen.getByTestId("performance-compact-strip");
    expect(strip).toHaveTextContent("pages.performance.gpuNoLiveReadings");
    // And it is still the selected adapter's row, not the reporting one's.
    expect(strip).not.toHaveTextContent("25%");
  });

  it("carries the selected adapter into the Compact strip", () => {
    const store = createStore();
    state.view = "compact";
    state.gpus = [
      gpuFixture("gpu-1", "NVIDIA GeForce RTX 4080"),
      gpuFixture("gpu-2", "Intel UHD Graphics 770"),
    ];
    store.set(selectedGpuIdAtom, liveGpuSelection(asLiveGpuId("gpu-2")));
    store.set(
      gpuNamesAtom,
      liveMap({
        "gpu-1": "NVIDIA GeForce RTX 4080",
        "gpu-2": "Intel UHD Graphics 770",
      }),
    );
    store.set(gpuUsageHistoriesAtom, liveMap({ "gpu-1": [25], "gpu-2": [50] }));

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const strip = screen.getByTestId("performance-compact-strip");
    expect(strip).toHaveTextContent(
      "pages.performance.compactGpuAdapter UHD Graphics 770",
    );
    expect(screen.getByTestId("performance-compact-row-gpu")).toHaveTextContent(
      "50%",
    );
  });

  it("displays already-converted Fahrenheit temperatures without double-converting in Compact", () => {
    const store = createStore();
    state.view = "compact";
    settings.temperatureUnit = "F";
    state.gpus = [gpuFixture("gpu-1", "NVIDIA GeForce RTX 4080")];
    store.set(selectedGpuIdAtom, liveGpuSelection(asLiveGpuId("gpu-1")));
    store.set(gpuNamesAtom, liveMap({ "gpu-1": "NVIDIA GeForce RTX 4080" }));
    store.set(gpuUsageHistoriesAtom, liveMap({ "gpu-1": [50] }));
    store.set(cpuTempAtom, [{ name: "Package", value: 122 }]);
    store.set(
      gpuTempMapAtom,
      liveMap({ "gpu-1": { name: "NVIDIA GeForce RTX 4080", value: 140 } }),
    );

    render(
      <Provider store={store}>
        <Performance />
      </Provider>,
    );

    const cpuRow = screen.getByTestId("performance-compact-row-cpu");
    const gpuRow = screen.getByTestId("performance-compact-row-gpu");
    expect(cpuRow).toHaveTextContent("122°F");
    expect(cpuRow).not.toHaveTextContent("252°F");
    expect(gpuRow).toHaveTextContent("140°F");
    expect(gpuRow).not.toHaveTextContent("284°F");
  });

  it("keeps the two-column request collapsible to one column", () => {
    state.columns = 2;

    render(<Performance />);

    const grid = screen
      .getByTestId("performance-panel-usageGraphs")
      .closest("[data-panel-columns]");
    expect(grid).toHaveAttribute("data-panel-columns", "2");
    // Two columns are an upper bound: narrow windows still render one.
    expect(grid).toHaveClass("grid-cols-1", "xl:grid-cols-2");
  });

  it("shows panel controls and the hidden-panel strip only while editing", () => {
    render(<Performance />);

    expect(screen.queryByTestId("performance-hidden-panels")).toBeNull();

    act(() => {
      screen.getByTestId("performance-edit-toggle").click();
    });

    expect(screen.getByTestId("performance-hidden-panels")).toBeVisible();
    expect(
      screen.getAllByRole("button", {
        name: /^pages\.performance\.showPanel/,
      }),
    ).toHaveLength(2);
  });

  it("places the hidden-panel strip above the panel grid", () => {
    render(<Performance />);

    act(() => {
      screen.getByTestId("performance-edit-toggle").click();
    });

    // Below a long grid the strip would open off-screen, far from the edit
    // toggle, while the discovery badge is already cleared.
    const strip = screen.getByTestId("performance-hidden-panels");
    const grid = screen
      .getByTestId("performance-panel-usageGraphs")
      .closest("[data-panel-columns]");
    expect(grid).not.toBeNull();
    expect(
      strip.compareDocumentPosition(grid as Element) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  describe("hidden-panel discovery badge", () => {
    const editToggle = () => screen.getByTestId("performance-edit-toggle");

    it("counts undiscovered hidden panels and explains the count in the accessible name", () => {
      render(<Performance />);

      expect(screen.getByTestId("performance-edit-badge")).toHaveTextContent(
        "2",
      );
      expect(
        screen.getByRole("button", {
          name: "pages.performance.editPanelsWithUndiscovered 2",
        }),
      ).toBe(editToggle());
    });

    it("does not count Power while it is unavailable", () => {
      // Power is hidden in the layout, but with no target (or no reading) the
      // editor cannot show it, so it must not inflate the badge.
      state.customLayout = {
        ...state.customLayout,
        visible: ["usageGraphs", "processTable"],
      };
      render(<Performance />);
      expect(screen.getByTestId("performance-edit-badge")).toHaveTextContent(
        "2",
      );
      cleanup();

      settings.powerDisplayTargets = [];
      const store = createStore();
      store.set(powerDrawAvailableAtom, true);
      render(
        <Provider store={store}>
          <Performance />
        </Provider>,
      );
      expect(screen.getByTestId("performance-edit-badge")).toHaveTextContent(
        "2",
      );
    });

    it("counts a hidden Power panel once it is available", () => {
      state.customLayout = {
        ...state.customLayout,
        visible: ["usageGraphs", "processTable"],
      };
      const store = createStore();
      store.set(powerDrawAvailableAtom, true);
      render(
        <Provider store={store}>
          <Performance />
        </Provider>,
      );

      expect(screen.getByTestId("performance-edit-badge")).toHaveTextContent(
        "3",
      );
    });

    it("marks the strip's panels discovered when editing opens and drops the badge while editing", () => {
      render(<Performance />);
      expect(state.markPanelsDiscovered).not.toHaveBeenCalled();

      act(() => {
        editToggle().click();
      });

      expect(state.markPanelsDiscovered).toHaveBeenCalledWith([
        "perCore",
        "motherboardSensors",
      ]);
      expect(screen.queryByTestId("performance-edit-badge")).toBeNull();
      expect(editToggle()).not.toHaveAttribute("aria-label");
    });

    it("shows no badge for hidden panels the user has already discovered", () => {
      state.discoveredPanels = ["perCore", "motherboardSensors"];
      render(<Performance />);

      expect(screen.queryByTestId("performance-edit-badge")).toBeNull();
      expect(editToggle()).not.toHaveAttribute("aria-label");
    });

    it("badges only a newly hidden panel when the others were already discovered", () => {
      state.discoveredPanels = ["perCore"];
      render(<Performance />);

      expect(screen.getByTestId("performance-edit-badge")).toHaveTextContent(
        "1",
      );
    });

    it("offers a panel this platform's fresh layout leaves out without badging it", () => {
      state.customLayout = {
        order: [...state.customLayout.order, "externalSensorDevices"],
        visible: state.customLayout.visible,
      };
      state.discoveredPanels = ["perCore", "motherboardSensors"];
      render(<Performance />);

      expect(screen.queryByTestId("performance-edit-badge")).toBeNull();
      act(() => {
        editToggle().click();
      });
      expect(
        within(screen.getByTestId("performance-hidden-panels")).getByRole(
          "button",
          {
            name: "pages.performance.showPanel pages.performance.panels.externalSensorDevices",
          },
        ),
      ).toBeVisible();
    });

    it("badges the cooling and power devices panel where a fresh layout shows it", () => {
      state.freshVisiblePanels = [
        ...state.freshVisiblePanels,
        "externalSensorDevices",
      ];
      state.customLayout = {
        order: [...state.customLayout.order, "externalSensorDevices"],
        visible: state.customLayout.visible,
      };
      state.discoveredPanels = ["perCore", "motherboardSensors"];
      render(<Performance />);

      expect(screen.getByTestId("performance-edit-badge")).toHaveTextContent(
        "1",
      );
    });
  });
  it("reports hydrated reading visibility and defers expanded Compact guidance", () => {
    const onGuidanceContextChange = vi.fn();
    state.isPending = true;
    const { rerender, unmount } = render(
      <Performance onGuidanceContextChange={onGuidanceContextChange} />,
    );
    expect(onGuidanceContextChange).toHaveBeenLastCalledWith({
      settled: false,
      cpuTemperatureVisible: true,
      motherboardSensorsVisible: false,
      expanded: false,
    });
    state.isPending = false;
    state.customLayout.visible = [
      ...state.customLayout.visible,
      "motherboardSensors",
    ];
    rerender(<Performance onGuidanceContextChange={onGuidanceContextChange} />);
    expect(onGuidanceContextChange).toHaveBeenLastCalledWith({
      settled: true,
      cpuTemperatureVisible: true,
      motherboardSensorsVisible: true,
      expanded: false,
    });
    state.view = "monitor";
    rerender(<Performance onGuidanceContextChange={onGuidanceContextChange} />);
    expect(onGuidanceContextChange).toHaveBeenLastCalledWith({
      settled: true,
      cpuTemperatureVisible: false,
      motherboardSensorsVisible: false,
      expanded: false,
    });
    state.view = "compact";
    state.compactExpanded = true;
    rerender(<Performance onGuidanceContextChange={onGuidanceContextChange} />);
    expect(onGuidanceContextChange).toHaveBeenLastCalledWith({
      settled: true,
      cpuTemperatureVisible: true,
      motherboardSensorsVisible: false,
      expanded: true,
    });
    unmount();
    expect(onGuidanceContextChange).toHaveBeenLastCalledWith({
      settled: false,
      cpuTemperatureVisible: false,
      motherboardSensorsVisible: false,
      expanded: false,
    });
  });
});
