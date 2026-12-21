import { act, renderHook } from "@testing-library/react";
import { createStore, Provider } from "jotai";
import { createElement, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { getArchivedRecord } from "@/features/hardware/insights/snapshot/hooks/snapshotReads";
import { useSnapshot } from "@/features/hardware/insights/snapshot/hooks/useSnapshot";
import { snapshotPeriodRequestAtom } from "@/features/hardware/store/snapshotRequest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

vi.mock("@/features/hardware/insights/snapshot/hooks/snapshotReads");

const mockGetArchivedRecord = vi.mocked(getArchivedRecord);

import { getProcessStatsInPeriod } from "@/features/hardware/insights/snapshot/hooks/snapshotReads";

const mockGetProcessStatsInPeriod = vi.mocked(getProcessStatsInPeriod);

// Use a mutable reference so individual tests can override memory size
let mockMemorySize: string | undefined = "32 GB";

vi.mock("@/features/hardware/hooks/useHardwareInfoAtom", () => ({
  useHardwareInfoAtom: () => ({
    hardwareInfo: {
      memory: mockMemorySize ? { size: mockMemorySize } : undefined,
    },
  }),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string) => key,
  }),
}));

describe("useSnapshot - Branch Coverage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockMemorySize = "32 GB";
    mockGetArchivedRecord.mockResolvedValue([]);
    mockGetProcessStatsInPeriod.mockResolvedValue([]);
  });

  it("takes a period another tab requested, once", async () => {
    const store = createStore();
    const requested = {
      start: "2026-12-20T09:00:00.000Z",
      end: "2026-12-20T11:30:00.000Z",
    };
    store.set(snapshotPeriodRequestAtom, requested);
    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(Provider, { store }, children);

    const { result } = renderHook(() => useSnapshot(), { wrapper });
    await act(async () => {});

    expect(result.current.period).toEqual(requested);
    expect(store.get(snapshotPeriodRequestAtom)).toBeNull();
    expect(mockGetArchivedRecord).toHaveBeenLastCalledWith(
      { kind: "system", hardwareType: "cpu" },
      new Date(requested.start),
      new Date(requested.end),
      90_000,
    );

    // A request made while Snapshot is mounted replaces the shown period.
    const later = {
      start: "2026-12-20T13:00:00.000Z",
      end: "2026-12-20T14:00:00.000Z",
    };
    act(() => {
      store.set(snapshotPeriodRequestAtom, later);
    });
    expect(result.current.period).toEqual(later);
    expect(store.get(snapshotPeriodRequestAtom)).toBeNull();
  });

  it("should preserve null points returned by the archive series", async () => {
    mockGetArchivedRecord.mockResolvedValue([
      {
        value: null,
        timestamp: new Date("2023-01-01T10:00:00Z").getTime(),
      },
      {
        value: 75,
        timestamp: new Date("2023-01-01T10:01:00Z").getTime(),
      },
    ]);

    const { result } = renderHook(() => useSnapshot());

    act(() => {
      result.current.setPeriod({
        start: "2023-01-01T09:00:00Z",
        end: "2023-01-01T11:00:00Z",
      });
    });

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });

    expect(result.current.filledChartData).toContain(null);
    const nonNullValues = result.current.filledChartData.filter(
      (v) => v !== null,
    );
    expect(nonNullValues.length).toBeGreaterThan(0);
    expect(nonNullValues.every((v) => v === 75)).toBe(true);
  });

  it("should return empty arrays when period start is equal to end", async () => {
    const { result } = renderHook(() => useSnapshot());

    act(() => {
      result.current.setPeriod({
        start: "2023-01-01T10:00:00Z",
        end: "2023-01-01T10:00:00Z",
      });
    });

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });

    expect(result.current.filledLabels).toHaveLength(0);
    expect(result.current.filledChartData).toHaveLength(0);
  });

  it("should return empty arrays when period start is after end", async () => {
    const { result } = renderHook(() => useSnapshot());

    act(() => {
      result.current.setPeriod({
        start: "2023-01-01T12:00:00Z",
        end: "2023-01-01T08:00:00Z",
      });
    });

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });

    expect(result.current.filledLabels).toHaveLength(0);
    expect(result.current.filledChartData).toHaveLength(0);
  });

  it("should return empty filteredProcessData when processData is null", async () => {
    // getProcessStatsInPeriod returning null simulates a defensive guard scenario
    mockGetProcessStatsInPeriod.mockResolvedValue(
      null as unknown as Awaited<ReturnType<typeof getProcessStatsInPeriod>>,
    );

    const { result } = renderHook(() => useSnapshot());

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });

    expect(result.current.filteredProcessData).toEqual([]);
  });

  it("should filter processData by cpuRange and memoryRange", async () => {
    mockGetProcessStatsInPeriod.mockResolvedValue([
      {
        pid: 1,
        process_name: "high_cpu",
        avg_cpu_usage: 80,
        avg_memory_usage: 1024, // 1 MB
        total_execution_sec: 100,
        latest_timestamp: "2023-01-01T10:00:00Z",
      },
      {
        pid: 2,
        process_name: "low_cpu",
        avg_cpu_usage: 10,
        avg_memory_usage: 512, // 0.5 MB
        total_execution_sec: 50,
        latest_timestamp: "2023-01-01T10:00:00Z",
      },
    ]);

    const { result } = renderHook(() => useSnapshot());

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });

    // Default cpuRange is [0, 100] and memoryRange [0, 32768] so both pass
    expect(result.current.filteredProcessData).toHaveLength(2);

    // Narrow CPU range to exclude low_cpu
    act(() => {
      result.current.setCpuRange({ type: "cpu", value: [50, 100] });
    });

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });

    expect(result.current.filteredProcessData).toHaveLength(1);
    expect(result.current.filteredProcessData[0].process_name).toBe("high_cpu");
  });

  it("should still request a 60-second step when the period is empty", async () => {
    const { result } = renderHook(() => useSnapshot());

    act(() => {
      result.current.setPeriod({
        start: "2023-01-01T10:00:00Z",
        end: "2023-01-01T10:00:00Z",
      });
    });

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });

    // The hook does not return the step; it is observable as the bucket width
    // requested from the archive.
    expect(mockGetArchivedRecord).toHaveBeenLastCalledWith(
      { kind: "system", hardwareType: "cpu" },
      new Date("2023-01-01T10:00:00Z"),
      new Date("2023-01-01T10:00:00Z"),
      60_000,
    );

    // With equal start/end, filledChartData and filledLabels are both empty.
    expect(result.current.filledLabels).toHaveLength(0);
    expect(result.current.filledChartData).toHaveLength(0);
  });

  it("should round the bucket width up for non-divisible periods", async () => {
    const start = new Date("2023-01-01T00:00:00.000Z");
    const end = new Date(start.getTime() + 6_000_001);
    const { result } = renderHook(() => useSnapshot());

    act(() => {
      result.current.setPeriod({
        start: start.toISOString(),
        end: end.toISOString(),
      });
    });

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });

    expect(mockGetArchivedRecord).toHaveBeenLastCalledWith(
      { kind: "system", hardwareType: "cpu" },
      start,
      end,
      60_001,
    );
  });

  it.each([
    ["128MB", 128],
    ["256MB", 256],
    ["512MB", 512],
    ["1GB", 1024],
    ["2GB", 2048],
    ["8GB", 8192],
  ] as const)(
    "should return %s (%i MB) for memoryMaxOption %s",
    async (option, expectedMB) => {
      const { result } = renderHook(() => useSnapshot());

      act(() => {
        result.current.setMemoryMaxOption(option);
      });

      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0));
      });

      expect(result.current.selectedMemoryMaxMB).toBe(expectedMB);
    },
  );

  it("should use MB value directly when memory size is in MB", async () => {
    mockMemorySize = "8192 MB";
    const { result } = renderHook(() => useSnapshot());

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    expect(result.current.totalMemoryMB).toBe(8192);
  });

  it("should return default 32768 MB when memory size unit is unknown", async () => {
    mockMemorySize = "32 TB";
    const { result } = renderHook(() => useSnapshot());

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    expect(result.current.totalMemoryMB).toBe(32768);
  });

  it("should return default 32768 MB when memory size is absent", async () => {
    mockMemorySize = undefined;
    const { result } = renderHook(() => useSnapshot());

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    expect(result.current.totalMemoryMB).toBe(32768);
  });

  it("moves the memory range max with the selected max and keeps its lower bound", () => {
    const { result } = renderHook(() => useSnapshot());

    act(() => {
      result.current.setMemoryRange({ type: "memory", value: [10, 5000] });
    });
    expect(result.current.memoryRange.value).toEqual([10, 5000]);

    act(() => {
      result.current.setMemoryMaxOption("2GB");
    });

    expect(result.current.memoryRange.value).toEqual([10, 2048]);
  });

  it("follows the device memory total when it arrives after the first render", () => {
    mockMemorySize = undefined;
    const { result, rerender } = renderHook(() => useSnapshot());
    expect(result.current.memoryRange.value).toEqual([0, 32768]);

    mockMemorySize = "8192 MB";
    rerender();

    expect(result.current.memoryRange.value).toEqual([0, 8192]);
  });

  it("reports a failed read as hasError, clears stale data, and refetches on retry", async () => {
    const consoleErrorSpy = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});
    mockGetArchivedRecord.mockRejectedValueOnce(new Error("db locked"));
    mockGetArchivedRecord.mockResolvedValue([
      { value: 75, timestamp: new Date("2023-01-01T10:00:00Z").getTime() },
    ]);

    const { result } = renderHook(() => useSnapshot());
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });

    expect(result.current.hasError).toBe(true);
    expect(result.current.filledChartData).toEqual([]);
    expect(result.current.processData).toEqual([]);

    act(() => {
      result.current.retry();
    });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });

    expect(result.current.hasError).toBe(false);
    expect(result.current.filledChartData).toEqual([75]);
    consoleErrorSpy.mockRestore();
  });
});
