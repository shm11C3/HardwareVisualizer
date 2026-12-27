import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { Provider } from "jotai";
import { createElement, type PropsWithChildren, StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Polling failure is state the process table renders; it never opens a dialog.
const dialogMessageMock = vi.fn();
vi.mock("@tauri-apps/plugin-dialog", () => ({
  message: dialogMessageMock,
  ask: dialogMessageMock,
  confirm: dialogMessageMock,
}));

vi.mock("@/rspc/bindings", () => ({
  commands: {
    getProcessList: vi.fn(),
  },
}));

import { useProcessInfo } from "@/features/hardware/hooks/useProcessInfo";
import {
  commands,
  type ProcessInfo_Serialize as ProcessInfo,
} from "@/rspc/bindings";

const getProcessListMock = vi.mocked(commands.getProcessList);

type ProcessListResult = Awaited<ReturnType<typeof commands.getProcessList>>;
const ok = (data: ProcessInfo[]): ProcessListResult => ({ status: "ok", data });

const setDocumentHidden = (hidden: boolean) => {
  Object.defineProperty(document, "hidden", {
    configurable: true,
    value: hidden,
  });
};

const setDocumentVisibility = (hidden: boolean) => {
  setDocumentHidden(hidden);
  document.dispatchEvent(new Event("visibilitychange"));
};

const flushMicrotasks = async () => {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
};

const deferred = <T>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((resolvePromise) => {
    resolve = resolvePromise;
  });
  return { promise, resolve };
};

const StrictProvider = ({ children }: PropsWithChildren) =>
  createElement(StrictMode, null, createElement(Provider, null, children));

describe("useProcessInfo", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    setDocumentHidden(false);
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
    setDocumentHidden(false);
  });

  it("returns process list on successful fetch", async () => {
    const processData = [
      {
        pid: 1,
        name: "process1",
        cpuUsage: "10",
        memoryUsage: "200",
        gpuUsage: null,
      },
      {
        pid: 2,
        name: "process2",
        cpuUsage: "5",
        memoryUsage: "100",
        gpuUsage: null,
      },
    ];
    getProcessListMock.mockResolvedValue(ok(processData));

    const { result } = renderHook(() => useProcessInfo(), {
      wrapper: Provider,
    });

    await waitFor(() => {
      expect(result.current.processes).toEqual(processData);
    });
  });

  it("starts with empty array before fetch resolves", () => {
    getProcessListMock.mockReturnValue(new Promise(() => {}));

    const { result } = renderHook(() => useProcessInfo(), {
      wrapper: Provider,
    });

    expect(result.current.processes).toEqual([]);
  });

  it("does not fetch or subscribe to shared process state when disabled", async () => {
    const { result } = renderHook(() => useProcessInfo({ enabled: false }), {
      wrapper: Provider,
    });

    await flushMicrotasks();

    expect(result.current.processes).toEqual([]);
    expect(getProcessListMock).not.toHaveBeenCalled();
  });

  it("shares one initial request and polling schedule across consumers", async () => {
    getProcessListMock.mockResolvedValue(ok([]));
    vi.useFakeTimers();

    renderHook(
      () => {
        const first = useProcessInfo();
        const second = useProcessInfo();
        return [first, second];
      },
      { wrapper: StrictProvider },
    );

    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    await act(async () => {
      vi.advanceTimersByTime(3000);
      await Promise.resolve();
    });

    expect(getProcessListMock).toHaveBeenCalledTimes(2);
  });

  it("registers and removes demand when enabled changes", async () => {
    getProcessListMock.mockResolvedValue(ok([]));
    vi.useFakeTimers();

    const { rerender } = renderHook(
      ({ enabled }) => useProcessInfo({ enabled }),
      {
        initialProps: { enabled: true },
        wrapper: Provider,
      },
    );

    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    rerender({ enabled: false });
    vi.advanceTimersByTime(9000);
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    rerender({ enabled: true });
    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(2);
  });

  it("requests GPU usage only while a GPU consumer is subscribed", async () => {
    getProcessListMock.mockResolvedValue(ok([]));
    vi.useFakeTimers();

    const { rerender } = renderHook(
      ({ gpu }) => {
        useProcessInfo();
        useProcessInfo({ enabled: gpu, includeGpu: true });
      },
      { initialProps: { gpu: false }, wrapper: Provider },
    );

    const tick = async () => {
      await act(async () => {
        vi.advanceTimersByTime(3000);
        await Promise.resolve();
      });
    };

    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenLastCalledWith(false);

    rerender({ gpu: true });
    await tick();
    expect(getProcessListMock).toHaveBeenLastCalledWith(true);

    rerender({ gpu: false });
    await tick();
    expect(getProcessListMock).toHaveBeenLastCalledWith(false);
  });

  it("keeps polling while another consumer remains active", async () => {
    getProcessListMock.mockResolvedValue(ok([]));
    vi.useFakeTimers();

    const { rerender } = renderHook(
      ({ secondEnabled }) => {
        useProcessInfo();
        useProcessInfo({ enabled: secondEnabled });
      },
      {
        initialProps: { secondEnabled: true },
        wrapper: Provider,
      },
    );

    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    rerender({ secondEnabled: false });
    await act(async () => {
      vi.advanceTimersByTime(3000);
      await Promise.resolve();
    });

    expect(getProcessListMock).toHaveBeenCalledTimes(2);
  });

  it("pauses while hidden and refreshes immediately when visible", async () => {
    getProcessListMock.mockResolvedValue(ok([]));
    vi.useFakeTimers();

    renderHook(() => useProcessInfo(), {
      wrapper: Provider,
    });

    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    act(() => setDocumentVisibility(true));
    vi.advanceTimersByTime(9000);
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    act(() => setDocumentVisibility(false));
    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(2);
  });

  it("skips periodic ticks while a request is in flight", async () => {
    const slowRequest = deferred<ProcessListResult>();
    getProcessListMock
      .mockReturnValueOnce(slowRequest.promise)
      .mockResolvedValue(ok([]));
    vi.useFakeTimers();

    renderHook(() => useProcessInfo(), {
      wrapper: Provider,
    });

    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(9000);
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    slowRequest.resolve(ok([]));
    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    await act(async () => {
      vi.advanceTimersByTime(3000);
      await Promise.resolve();
    });
    expect(getProcessListMock).toHaveBeenCalledTimes(2);
  });

  it("coalesces resumed demand and ignores a stale response", async () => {
    const staleRequest = deferred<ProcessListResult>();
    const resumedRequest = deferred<ProcessListResult>();
    const staleData = [
      {
        pid: 1,
        name: "stale",
        cpuUsage: "10",
        memoryUsage: "100",
        gpuUsage: null,
      },
    ];
    const currentData = [
      {
        pid: 2,
        name: "current",
        cpuUsage: "20",
        memoryUsage: "200",
        gpuUsage: null,
      },
    ];
    getProcessListMock
      .mockReturnValueOnce(staleRequest.promise)
      .mockReturnValueOnce(resumedRequest.promise);

    const { result } = renderHook(() => useProcessInfo(), {
      wrapper: Provider,
    });

    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    act(() => {
      setDocumentVisibility(true);
      setDocumentVisibility(false);
      setDocumentVisibility(false);
    });
    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    staleRequest.resolve(ok(staleData));
    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(2);
    expect(result.current.processes).toEqual([]);

    resumedRequest.resolve(ok(currentData));
    await waitFor(() => {
      expect(result.current.processes).toEqual(currentData);
    });
    expect(getProcessListMock).toHaveBeenCalledTimes(2);
  });

  it("reports a polling failure as shared hasError state, with no dialog, until the next poll succeeds", async () => {
    const processData = [
      {
        pid: 1,
        name: "process1",
        cpuUsage: "10",
        memoryUsage: "200",
        gpuUsage: null,
      },
    ];
    const pollingError = "Failed to fetch processes";
    getProcessListMock
      .mockResolvedValueOnce(ok(processData))
      .mockResolvedValueOnce({ status: "error", error: pollingError })
      .mockResolvedValue(ok(processData));
    const consoleErrorSpy = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});

    const { result } = renderHook(
      () => {
        useProcessInfo();
        return useProcessInfo();
      },
      { wrapper: Provider },
    );

    await waitFor(() => {
      expect(result.current.processes).toEqual(processData);
    });

    act(() => setDocumentVisibility(true));
    act(() => setDocumentVisibility(false));

    await waitFor(() => {
      expect(result.current.hasError).toBe(true);
    });

    // The last good rows are kept in state; the table decides to hide them.
    expect(result.current.processes).toEqual(processData);
    expect(dialogMessageMock).not.toHaveBeenCalled();
    expect(consoleErrorSpy).toHaveBeenCalledTimes(1);
    expect(consoleErrorSpy).toHaveBeenCalledWith(
      "Failed to fetch processes:",
      pollingError,
    );

    // Polling keeps retrying on its own; the next success clears the state.
    act(() => setDocumentVisibility(true));
    act(() => setDocumentVisibility(false));
    await waitFor(() => {
      expect(result.current.hasError).toBe(false);
    });
  });

  it("never reports hasError for a disabled consumer", async () => {
    getProcessListMock.mockRejectedValue("boom");
    vi.spyOn(console, "error").mockImplementation(() => {});

    const { result } = renderHook(
      () => ({
        live: useProcessInfo(),
        disabled: useProcessInfo({ enabled: false }),
      }),
      { wrapper: Provider },
    );

    await waitFor(() => {
      expect(result.current.live.hasError).toBe(true);
    });
    expect(result.current.disabled.hasError).toBe(false);
  });

  it("stops polling after the final consumer unmounts", async () => {
    getProcessListMock.mockResolvedValue(ok([]));
    vi.useFakeTimers();

    const { unmount } = renderHook(() => useProcessInfo(), {
      wrapper: Provider,
    });

    await flushMicrotasks();
    expect(getProcessListMock).toHaveBeenCalledTimes(1);

    unmount();
    vi.advanceTimersByTime(9000);

    expect(getProcessListMock).toHaveBeenCalledTimes(1);
  });
});
