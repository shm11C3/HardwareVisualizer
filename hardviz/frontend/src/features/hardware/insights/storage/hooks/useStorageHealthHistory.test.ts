import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hoisted = vi.hoisted(() => ({
  getStorageHealthHistoryMock: vi.fn(),
}));

vi.mock("@/rspc/bindings", () => ({
  commands: {
    getStorageHealthHistory: hoisted.getStorageHealthHistoryMock,
  },
}));

import { useStorageHealthHistory } from "./useStorageHealthHistory";

describe("useStorageHealthHistory", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers({ shouldAdvanceTime: true, toFake: ["Date"] });
    vi.setSystemTime(new Date(2026, 11, 4, 23, 59));
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("charts the date range of the read that loaded, even when retried on a later day", async () => {
    hoisted.getStorageHealthHistoryMock.mockResolvedValueOnce({
      status: "error",
      error: "read failed",
    });
    const { result } = renderHook(() => useStorageHealthHistory(30));
    await waitFor(() => expect(result.current.state.status).toBe("failed"));

    vi.setSystemTime(new Date(2026, 11, 5, 0, 1));
    hoisted.getStorageHealthHistoryMock.mockResolvedValueOnce({
      status: "ok",
      data: [],
    });
    act(() => result.current.retry());

    await waitFor(() =>
      expect(result.current.state).toEqual({
        status: "loaded",
        histories: [],
        since: "2026-11-06",
        until: "2026-12-05",
      }),
    );
  });
});
