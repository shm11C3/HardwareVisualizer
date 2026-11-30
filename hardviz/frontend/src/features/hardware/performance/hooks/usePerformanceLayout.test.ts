import type { Platform } from "@tauri-apps/plugin-os";
import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useTauriStore } from "@/hooks/tauri/useTauriStore";
import type {
  PerformanceCustomLayout,
  PerformancePowerMode,
  PerformanceView,
} from "../types/performanceLayout";
import { usePerformanceLayout } from "./usePerformanceLayout";

const setView = vi.fn();
const setCustomLayout = vi.fn();
const setColumns = vi.fn();
const setCompactExpanded = vi.fn();
const setPowerMode = vi.fn();
const setDiscoveredPanels = vi.fn();
let discoveredPanels: unknown = [];
let columns: unknown = 1;
let compactExpanded: unknown = false;
let powerMode: unknown = "current" satisfies PerformancePowerMode;

let view: PerformanceView = "panels";
let customLayout: PerformanceCustomLayout = {
  order: [
    "usageGraphs",
    "processTable",
    "perCore",
    "motherboardSensors",
    "power",
    "network",
    "externalSensorDevices",
  ],
  visible: ["usageGraphs", "processTable", "power"],
};

vi.mock("@/hooks/tauri/useTauriStore", () => ({
  useTauriStore: vi.fn(),
}));

const os = vi.hoisted(() => ({ current: "windows" as Platform }));

vi.mock("@tauri-apps/plugin-os", () => ({ platform: () => os.current }));

describe("usePerformanceLayout", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    os.current = "windows";
    view = "panels";
    customLayout = {
      order: [
        "usageGraphs",
        "processTable",
        "perCore",
        "motherboardSensors",
        "power",
        "network",
        "externalSensorDevices",
      ],
      visible: ["usageGraphs", "processTable", "power"],
    };
    columns = 1;
    compactExpanded = false;
    powerMode = "current";
    setView.mockResolvedValue(undefined);
    setCustomLayout.mockResolvedValue(undefined);
    setColumns.mockResolvedValue(undefined);
    setCompactExpanded.mockResolvedValue(undefined);
    setPowerMode.mockResolvedValue(undefined);
    setDiscoveredPanels.mockResolvedValue(undefined);
    discoveredPanels = [];
    vi.mocked(useTauriStore).mockImplementation((key) => {
      if (key === "performanceLayoutPreset") {
        return [view, setView, false] as never;
      }
      if (key === "performancePanelColumns") {
        return [columns, setColumns, false] as never;
      }
      if (key === "performanceCompactExpanded") {
        return [compactExpanded, setCompactExpanded, false] as never;
      }
      if (key === "performanceMonitorPowerMode") {
        return [powerMode, setPowerMode, false] as never;
      }
      if (key === "performanceDiscoveredPanels") {
        return [discoveredPanels, setDiscoveredPanels, false] as never;
      }
      return [customLayout, setCustomLayout, false] as never;
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("persists view selection in UI-local store", async () => {
    const { result } = renderHook(() => usePerformanceLayout());

    await act(async () => result.current.setView("monitor"));

    expect(setView).toHaveBeenCalledWith("monitor");
  });

  it("persists the shared Power Draw mode and repairs unknown values", async () => {
    powerMode = "overlay";
    const { result } = renderHook(() => usePerformanceLayout());

    expect(result.current.powerMode).toBe("current");
    await waitFor(() => expect(setPowerMode).toHaveBeenCalledWith("current"));

    await act(async () => result.current.setPowerMode("graph"));

    expect(setPowerMode).toHaveBeenLastCalledWith("graph");
  });

  it("reports a rejected shared Power Draw mode repair", async () => {
    const persistenceError = new Error("store unavailable");
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => undefined);
    powerMode = "overlay";
    setPowerMode.mockRejectedValueOnce(persistenceError);

    renderHook(() => usePerformanceLayout());

    await waitFor(() =>
      expect(consoleError).toHaveBeenCalledWith(
        "Failed to persist Performance Power Draw mode:",
        persistenceError,
      ),
    );
  });

  it("reports a rejected user-selected shared Power Draw mode", async () => {
    const persistenceError = new Error("store unavailable");
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => undefined);
    setPowerMode.mockRejectedValueOnce(persistenceError);
    const { result } = renderHook(() => usePerformanceLayout());

    await act(async () => result.current.setPowerMode("graph"));

    expect(consoleError).toHaveBeenCalledWith(
      "Failed to persist Performance Power Draw mode:",
      persistenceError,
    );
  });

  it("keeps the latest shared Power Draw mode after delayed writes", async () => {
    let resolveGraphWrite: (() => void) | undefined;
    setPowerMode
      .mockImplementationOnce(
        (nextMode: PerformancePowerMode) =>
          new Promise<void>((resolve) => {
            resolveGraphWrite = () => {
              powerMode = nextMode;
              resolve();
            };
          }),
      )
      .mockImplementationOnce(async (nextMode: PerformancePowerMode) => {
        powerMode = nextMode;
      });
    const { result, rerender } = renderHook(() => usePerformanceLayout());

    let graphWrite: Promise<void> | undefined;
    let currentWrite: Promise<void> | undefined;
    act(() => {
      graphWrite = result.current.setPowerMode("graph");
      currentWrite = result.current.setPowerMode("current");
    });

    await waitFor(() => expect(setPowerMode).toHaveBeenCalledOnce());
    expect(setPowerMode).toHaveBeenLastCalledWith("graph");

    await act(async () => {
      resolveGraphWrite?.();
      await Promise.all([graphWrite, currentWrite]);
    });
    rerender();

    expect(setPowerMode).toHaveBeenCalledTimes(2);
    expect(setPowerMode).toHaveBeenLastCalledWith("current");
    expect(result.current.powerMode).toBe("current");
  });

  it("persists the panel column count and repairs unusable values", async () => {
    columns = 7;
    const { result } = renderHook(() => usePerformanceLayout());

    expect(result.current.columns).toBe(1);

    await act(async () => result.current.setColumns(2));

    expect(setColumns).toHaveBeenCalledWith(2);
  });

  it("persists the mini-monitor choice and treats a non-true value as collapsed", async () => {
    compactExpanded = true;
    const { result, rerender } = renderHook(() => usePerformanceLayout());

    expect(result.current.compactExpanded).toBe(true);

    await act(async () => result.current.setCompactExpanded(false));

    expect(setCompactExpanded).toHaveBeenCalledWith(false);

    // A store that has not resolved yet must not read as expanded.
    compactExpanded = null;
    rerender();

    expect(result.current.compactExpanded).toBe(false);
  });

  it("stays pending until the mini-monitor store resolves", () => {
    vi.mocked(useTauriStore).mockImplementation((key) => {
      if (key === "performanceLayoutPreset") {
        return [view, setView, false] as never;
      }
      if (key === "performanceCustomLayout") {
        return [customLayout, setCustomLayout, false] as never;
      }
      if (key === "performancePanelColumns") {
        return [columns, setColumns, false] as never;
      }
      if (key === "performanceMonitorPowerMode") {
        return [powerMode, setPowerMode, false] as never;
      }
      if (key === "performanceDiscoveredPanels") {
        return [[], setDiscoveredPanels, false] as never;
      }
      return [null, setCompactExpanded, true] as never;
    });

    const { result } = renderHook(() => usePerformanceLayout());

    // Otherwise the screen renders un-expanded for a frame and then snaps
    // into the mini monitor once this store resolves.
    expect(result.current.isPending).toBe(true);
  });

  it.each([
    ["linux", true],
    ["windows", false],
    ["macos", false],
  ] as const)(
    "seeds a fresh %s layout with the cooling and power devices panel visible: %s",
    (platform, shown) => {
      os.current = platform;
      const { result } = renderHook(() => usePerformanceLayout());

      const freshLayout = vi
        .mocked(useTauriStore)
        .mock.calls.find(([key]) => key === "performanceCustomLayout")?.[1] as
        | PerformanceCustomLayout
        | undefined;
      expect(freshLayout?.order).toContain("externalSensorDevices");
      expect(freshLayout?.visible.includes("externalSensorDevices")).toBe(
        shown,
      );
      expect(
        result.current.freshVisiblePanels.includes("externalSensorDevices"),
      ).toBe(shown);
    },
  );

  it("adds the cooling and power devices panel hidden to a stored layout on Linux", async () => {
    os.current = "linux";
    customLayout = {
      order: [
        "usageGraphs",
        "processTable",
        "perCore",
        "motherboardSensors",
        "power",
        "network",
      ],
      visible: ["usageGraphs", "processTable", "power"],
    };
    const { result } = renderHook(() => usePerformanceLayout());

    expect(result.current.customLayout.visible).toEqual([
      "usageGraphs",
      "processTable",
      "power",
    ]);
    await waitFor(() =>
      expect(setCustomLayout).toHaveBeenCalledWith({
        order: [...customLayout.order, "externalSensorDevices"],
        visible: ["usageGraphs", "processTable", "power"],
      }),
    );
  });

  it("keeps a panel toggled while the upgrade repair is still being written", async () => {
    const storedOrder = [
      "usageGraphs",
      "processTable",
      "perCore",
      "motherboardSensors",
      "power",
      "network",
    ] as PerformanceCustomLayout["order"];
    customLayout = {
      order: storedOrder,
      visible: ["usageGraphs", "processTable", "power"],
    };
    let resolveRepairWrite: (() => void) | undefined;
    setCustomLayout
      .mockImplementationOnce(
        (next: PerformanceCustomLayout) =>
          new Promise<void>((resolve) => {
            resolveRepairWrite = () => {
              customLayout = next;
              resolve();
            };
          }),
      )
      .mockImplementation(async (next: PerformanceCustomLayout) => {
        customLayout = next;
      });
    const { result, rerender } = renderHook(() => usePerformanceLayout());
    await waitFor(() => expect(setCustomLayout).toHaveBeenCalledOnce());

    // The user shows Per-core usage while the repair write is pending, and an
    // unrelated rerender queues the repair again behind the toggle.
    let toggle: Promise<boolean> | undefined;
    act(() => {
      toggle = result.current.togglePanel("perCore");
    });
    rerender();

    await act(async () => {
      resolveRepairWrite?.();
      await toggle;
    });
    rerender();
    await act(async () => {
      await Promise.resolve();
    });

    expect(setCustomLayout).toHaveBeenLastCalledWith({
      order: [...storedOrder, "externalSensorDevices"],
      visible: ["usageGraphs", "processTable", "power", "perCore"],
    });
    expect(customLayout).toEqual({
      order: [...storedOrder, "externalSensorDevices"],
      visible: ["usageGraphs", "processTable", "power", "perCore"],
    });
  });

  it("normalizes a stored legacy preset onto a view", () => {
    view = "detailed" as PerformanceView;
    const { result } = renderHook(() => usePerformanceLayout());

    expect(result.current.view).toBe("panels");
  });

  it("reorders panels without changing visibility", async () => {
    const { result } = renderHook(() => usePerformanceLayout());

    await act(async () => {
      result.current.handlePanelDragEnd({
        active: { id: "processTable" },
        over: { id: "usageGraphs" },
      } as never);
      await Promise.resolve();
    });

    expect(setCustomLayout).toHaveBeenCalledWith({
      order: [
        "processTable",
        "usageGraphs",
        "perCore",
        "motherboardSensors",
        "power",
        "network",
        "externalSensorDevices",
      ],
      visible: ["usageGraphs", "processTable", "power"],
    });
  });

  it("allows hiding the final visible panel because instruments stay mounted", async () => {
    customLayout = {
      order: [
        "usageGraphs",
        "processTable",
        "perCore",
        "motherboardSensors",
        "power",
        "network",
        "externalSensorDevices",
      ],
      visible: ["usageGraphs"],
    };
    const { result } = renderHook(() => usePerformanceLayout());

    let changed = false;
    await act(async () => {
      changed = await result.current.togglePanel("usageGraphs");
    });

    expect(changed).toBe(true);
    expect(setCustomLayout).toHaveBeenCalledWith({
      order: [
        "usageGraphs",
        "processTable",
        "perCore",
        "motherboardSensors",
        "power",
        "network",
        "externalSensorDevices",
      ],
      visible: [],
    });
  });

  it("serializes rapid panel mutations against the latest layout", async () => {
    let resolveFirstWrite: (() => void) | undefined;
    setCustomLayout
      .mockImplementationOnce(
        () =>
          new Promise<void>((resolve) => {
            resolveFirstWrite = resolve;
          }),
      )
      .mockResolvedValue(undefined);
    const { result, rerender } = renderHook(() => usePerformanceLayout());

    let firstMutation: Promise<boolean> | undefined;
    let secondMutation: Promise<boolean> | undefined;
    act(() => {
      firstMutation = result.current.togglePanel("usageGraphs");
      secondMutation = result.current.togglePanel("processTable");
    });

    await waitFor(() => expect(setCustomLayout).toHaveBeenCalledOnce());
    expect(setCustomLayout).toHaveBeenLastCalledWith({
      order: [
        "usageGraphs",
        "processTable",
        "perCore",
        "motherboardSensors",
        "power",
        "network",
        "externalSensorDevices",
      ],
      visible: ["processTable", "power"],
    });

    rerender();

    await act(async () => {
      resolveFirstWrite?.();
      await Promise.all([firstMutation, secondMutation]);
    });

    expect(setCustomLayout).toHaveBeenCalledTimes(2);
    expect(setCustomLayout).toHaveBeenLastCalledWith({
      order: [
        "usageGraphs",
        "processTable",
        "perCore",
        "motherboardSensors",
        "power",
        "network",
        "externalSensorDevices",
      ],
      visible: ["power"],
    });
  });

  it("handles rejected panel visibility writes without leaking the rejection", async () => {
    const persistenceError = new Error("store unavailable");
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => undefined);
    setCustomLayout.mockRejectedValueOnce(persistenceError);
    const { result } = renderHook(() => usePerformanceLayout());

    let changed = true;
    await act(async () => {
      changed = await result.current.togglePanel("usageGraphs");
    });

    expect(changed).toBe(false);
    expect(consoleError).toHaveBeenCalledWith(
      "Failed to persist custom Performance layout:",
      persistenceError,
    );
  });

  it("handles rejected panel-order writes without leaking the rejection", async () => {
    const persistenceError = new Error("store unavailable");
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => undefined);
    setCustomLayout.mockRejectedValueOnce(persistenceError);
    const { result } = renderHook(() => usePerformanceLayout());

    act(() => {
      result.current.handlePanelDragEnd({
        active: { id: "processTable" },
        over: { id: "usageGraphs" },
      } as never);
    });

    await waitFor(() =>
      expect(consoleError).toHaveBeenCalledWith(
        "Failed to persist custom Performance layout:",
        persistenceError,
      ),
    );
  });

  it("persists newly discovered panels as a union with those already seen", async () => {
    discoveredPanels = ["perCore"];
    const { result } = renderHook(() => usePerformanceLayout());

    await act(async () => {
      await result.current.markPanelsDiscovered([
        "perCore",
        "motherboardSensors",
      ]);
    });

    expect(setDiscoveredPanels).toHaveBeenCalledOnce();
    expect(setDiscoveredPanels).toHaveBeenCalledWith([
      "perCore",
      "motherboardSensors",
    ]);
  });

  it("does not write when every panel is already discovered", async () => {
    discoveredPanels = ["perCore", "motherboardSensors"];
    const { result } = renderHook(() => usePerformanceLayout());

    await act(async () => {
      await result.current.markPanelsDiscovered(["motherboardSensors"]);
    });

    expect(setDiscoveredPanels).not.toHaveBeenCalled();
  });

  it("unions two quick discoveries instead of the second overwriting the first", async () => {
    const { result } = renderHook(() => usePerformanceLayout());

    await act(async () => {
      await Promise.all([
        result.current.markPanelsDiscovered(["perCore"]),
        result.current.markPanelsDiscovered(["motherboardSensors"]),
      ]);
    });

    expect(setDiscoveredPanels).toHaveBeenLastCalledWith([
      "perCore",
      "motherboardSensors",
    ]);
  });

  it("reports a rejected discovered-panel write without leaking the rejection", async () => {
    const persistenceError = new Error("store unavailable");
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => undefined);
    setDiscoveredPanels.mockRejectedValueOnce(persistenceError);
    const { result } = renderHook(() => usePerformanceLayout());

    await act(async () => {
      await result.current.markPanelsDiscovered(["perCore"]);
    });

    expect(consoleError).toHaveBeenCalledWith(
      "Failed to persist discovered Performance panels:",
      persistenceError,
    );
  });
});
