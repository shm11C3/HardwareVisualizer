import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hoisted = vi.hoisted(() => ({
  getVolumeCapacityHistoryMock: vi.fn(),
}));

vi.mock("@/rspc/bindings", () => ({
  commands: {
    getVolumeCapacityHistory: hoisted.getVolumeCapacityHistoryMock,
  },
}));

import { useVolumeCapacityHistory } from "./useVolumeCapacityHistory";

const NOW = new Date(2026, 11, 5, 12, 0);

describe("useVolumeCapacityHistory", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers({ shouldAdvanceTime: true, toFake: ["Date"] });
    vi.setSystemTime(NOW);
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("keeps a database without capacity history apart from an empty one", async () => {
    hoisted.getVolumeCapacityHistoryMock.mockResolvedValueOnce({
      status: "ok",
      data: { kind: "needsNativeDatabase" },
    });

    const { result } = renderHook(() => useVolumeCapacityHistory(30));

    await waitFor(() =>
      expect(result.current.state).toEqual({ status: "needsNativeDatabase" }),
    );
  });

  it("charts samples over the instants the read covered", async () => {
    hoisted.getVolumeCapacityHistoryMock.mockResolvedValueOnce({
      status: "ok",
      data: { kind: "samples", volumes: [], trendRecords: [] },
    });

    const { result } = renderHook(() => useVolumeCapacityHistory(1));

    await waitFor(() =>
      expect(result.current.state).toEqual({
        status: "loaded",
        volumes: [],
        range: {
          kind: "samples",
          from: NOW.getTime() - 24 * 60 * 60 * 1000,
          to: NOW.getTime(),
        },
      }),
    );
  });

  it("charts records over the local dates the read covered", async () => {
    hoisted.getVolumeCapacityHistoryMock.mockResolvedValueOnce({
      status: "ok",
      data: { kind: "records", volumes: [], trendRecords: [] },
    });

    const { result } = renderHook(() => useVolumeCapacityHistory(90));

    await waitFor(() =>
      expect(result.current.state).toEqual({
        status: "loaded",
        volumes: [],
        range: { kind: "records", since: "2026-09-07", until: "2026-12-05" },
      }),
    );
  });

  it("reports a failed read and reads again on retry", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    hoisted.getVolumeCapacityHistoryMock
      .mockResolvedValueOnce({ status: "error", error: "read failed" })
      .mockResolvedValueOnce({
        status: "ok",
        data: { kind: "records", volumes: [], trendRecords: [] },
      });

    const { result } = renderHook(() => useVolumeCapacityHistory(90));
    await waitFor(() =>
      expect(result.current.state).toEqual({ status: "failed" }),
    );

    act(() => result.current.retry());

    await waitFor(() => expect(result.current.state.status).toBe("loaded"));
    expect(hoisted.getVolumeCapacityHistoryMock).toHaveBeenCalledTimes(2);
  });
});
