import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { externalSensorDevicesFixture } from "@/e2e/fixtures/hardware";
import { commands } from "@/rspc/bindings";
import {
  EXTERNAL_SENSOR_DEVICE_POLL_MS,
  useExternalSensorDevices,
} from "./useExternalSensorDevices";

vi.mock("@/rspc/bindings", () => ({
  commands: { getExternalSensorDevices: vi.fn() },
}));

const getDevices = vi.mocked(commands.getExternalSensorDevices);

const advance = async (ms: number) => {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
};

describe("useExternalSensorDevices", () => {
  let hidden = false;

  const changeDocumentVisibility = async (value: boolean) => {
    await act(async () => {
      hidden = value;
      document.dispatchEvent(new Event("visibilitychange"));
    });
  };

  beforeEach(() => {
    vi.useFakeTimers();
    hidden = false;
    vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
    getDevices.mockReset();
    getDevices.mockResolvedValue({
      status: "ok",
      data: externalSensorDevicesFixture,
    });
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("polls every fixed 2 seconds while the panel is visible", async () => {
    expect(EXTERNAL_SENSOR_DEVICE_POLL_MS).toBe(2000);
    const { result } = renderHook(() => useExternalSensorDevices(true));

    await advance(0);
    expect(getDevices).toHaveBeenCalledOnce();
    expect(result.current.collection).toEqual(externalSensorDevicesFixture);

    await advance(1999);
    expect(getDevices).toHaveBeenCalledOnce();
    await advance(1);
    expect(getDevices).toHaveBeenCalledTimes(2);
    await advance(2000);
    expect(getDevices).toHaveBeenCalledTimes(3);
  });

  it("never reads while the panel is not visible in the layout", async () => {
    const { result, rerender } = renderHook(
      ({ visible }) => useExternalSensorDevices(visible),
      { initialProps: { visible: false } },
    );

    await advance(10_000);
    expect(getDevices).not.toHaveBeenCalled();
    expect(result.current.collection).toBeNull();

    rerender({ visible: true });
    await advance(0);
    expect(getDevices).toHaveBeenCalledOnce();

    // Hiding the panel stops the reads and drops the live sample.
    rerender({ visible: false });
    expect(result.current.collection).toBeNull();
    await advance(10_000);
    expect(getDevices).toHaveBeenCalledOnce();
  });

  it("never reads while the document is hidden", async () => {
    hidden = true;
    const { result, unmount } = renderHook(() =>
      useExternalSensorDevices(true),
    );

    await advance(10_000);
    expect(getDevices).not.toHaveBeenCalled();

    await changeDocumentVisibility(false);
    expect(getDevices).toHaveBeenCalledOnce();
    expect(result.current.collection).toEqual(externalSensorDevicesFixture);

    await changeDocumentVisibility(true);
    expect(result.current.collection).toBeNull();
    await advance(10_000);
    expect(getDevices).toHaveBeenCalledOnce();

    unmount();
    await changeDocumentVisibility(false);
    await advance(10_000);
    expect(getDevices).toHaveBeenCalledOnce();
  });

  it("reports a failed read and recovers through retry", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    getDevices.mockResolvedValueOnce({
      status: "error",
      error: "fixture failure",
    });
    const { result } = renderHook(() => useExternalSensorDevices(true));

    await advance(0);
    expect(result.current.hasError).toBe(true);
    expect(result.current.collection).toBeNull();

    await act(async () => {
      result.current.retry();
    });

    expect(getDevices).toHaveBeenCalledTimes(2);
    expect(result.current.hasError).toBe(false);
    expect(result.current.collection).toEqual(externalSensorDevicesFixture);
  });
});
