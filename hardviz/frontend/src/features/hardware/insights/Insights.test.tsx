import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { createStore, Provider } from "jotai";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "@/lib/i18n";
import { snapshotPeriodRequestAtom } from "@/features/hardware/store/snapshotRequest";
import { Insights } from "./Insights";

const mocks = vi.hoisted(() => ({
  record: vi.fn(),
  gpuNames: [] as string[],
  gpuNamesSettled: true,
  target: "main",
  pending: false,
  setTarget: vi.fn(),
  openInSnapshot: null as
    | ((period: { start: string; end: string }) => Promise<void>)
    | null,
}));

vi.mock("@/hooks/analytics/useProductEvent", () => ({
  useProductEvent: () => mocks.record,
}));
vi.mock("@/hooks/tauri/useTauriStore", () => ({
  useTauriStore: (key: string, fallback: unknown) =>
    key === "insightDisplayTarget"
      ? [mocks.target, mocks.setTarget, mocks.pending]
      : [fallback, vi.fn(), false],
}));
vi.mock("@/features/hardware/hooks/useGpuNames", () => ({
  useGpuNames: () => ({
    gpuNames: mocks.gpuNames,
    hasError: false,
    settled: mocks.gpuNamesSettled,
    retry: vi.fn(),
  }),
}));
vi.mock("@/features/hardware/hooks/useHardwareInfoAtom", () => ({
  useHardwareInfoAtom: () => ({ init: vi.fn() }),
}));
vi.mock("@/features/hardware/insights/hooks/useArchivePeriodOptions", () => ({
  useArchivePeriodOptions: () => [],
}));
vi.mock("@/features/hardware/insights/components/InsightChart", () => ({
  InsightChart: ({ offset }: { offset: number }) => (
    <div data-testid="insight-chart" data-offset={offset} />
  ),
  GpuInsightChart: ({ offset }: { offset: number }) => (
    <div data-testid="gpu-insight-chart" data-offset={offset} />
  ),
}));
vi.mock("./components/RetentionNote", () => ({ RetentionNote: () => null }));
vi.mock("./components/SelectPeriod", () => ({ SelectPeriod: () => null }));
vi.mock("./cooling/CoolingInsightView", () => ({
  CoolingInsightView: () => null,
}));
vi.mock("./storage/StorageInsightView", () => ({
  StorageInsightView: () => null,
}));
vi.mock("./process/ProcessInsight", () => ({ ProcessInsight: () => null }));
vi.mock("./snapshot/Snapshot", () => ({ Snapshot: () => null }));
// Exposes the tab's Open in Snapshot callback so a test can call it.
vi.mock("./workload/WorkloadInsight", () => ({
  WorkloadInsight: ({
    onOpenInSnapshot,
  }: {
    onOpenInSnapshot: (period: { start: string; end: string }) => Promise<void>;
  }) => {
    mocks.openInSnapshot = onOpenInSnapshot;
    return null;
  },
}));

// jsdom has no layout, so it implements neither of these.
const scrollIntoView = vi.fn();
Element.prototype.scrollIntoView = scrollIntoView;
vi.stubGlobal(
  "ResizeObserver",
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
  },
);

describe("Insights selected tab scrolling", () => {
  beforeEach(() => {
    mocks.gpuNames = [];
    mocks.gpuNamesSettled = true;
    mocks.target = "snapshot";
    mocks.pending = false;
    scrollIntoView.mockClear();
  });
  afterEach(cleanup);

  it("scrolls to the stored tab, and again only when the tabs change", () => {
    const { rerender } = render(<Insights />);
    expect(scrollIntoView.mock.contexts).toEqual([
      screen.getByRole("tab", { name: /Snapshot/ }),
    ]);

    // An unrelated rerender must not undo the user's own scrolling.
    rerender(<Insights />);
    expect(scrollIntoView).toHaveBeenCalledTimes(1);

    mocks.gpuNames = ["GPU A"];
    rerender(<Insights />);
    expect(scrollIntoView).toHaveBeenCalledTimes(2);

    mocks.target = "GPU A";
    rerender(<Insights />);
    expect(scrollIntoView.mock.contexts.at(-1)).toBe(
      screen.getByRole("tab", { name: "GPU A" }),
    );
  });
});

describe("Insights help", () => {
  beforeEach(() => {
    mocks.gpuNames = ["GPU A"];
    mocks.gpuNamesSettled = true;
    mocks.pending = false;
  });
  afterEach(cleanup);

  it.each([
    ["workload", "Help: Workload"],
    ["GPU A", "Help: GPU"],
  ])("explains the selected tab: %s", (target, title) => {
    mocks.target = target;
    render(<Insights />);

    fireEvent.click(screen.getByRole("button", { name: "Help" }));

    expect(screen.getByRole("dialog", { name: title })).toBeTruthy();
  });
});

describe("Insights product events", () => {
  beforeEach(() => {
    mocks.gpuNames = [];
    mocks.gpuNamesSettled = true;
    mocks.target = "main";
    mocks.pending = false;
    mocks.setTarget.mockReset();
  });
  afterEach(() => {
    cleanup();
    mocks.record.mockClear();
  });

  it("records the first resolved tab once, mapping main to hardware", () => {
    const { rerender } = render(<Insights />);

    expect(mocks.record).toHaveBeenCalledTimes(1);
    expect(mocks.record).toHaveBeenCalledWith({
      capability: { insightOpened: "hardware" },
    });

    // A rerender of the same resolved tab is not a new view.
    rerender(<Insights />);
    expect(mocks.record).toHaveBeenCalledTimes(1);
  });

  it("records nothing while the stored tab is still loading", () => {
    mocks.pending = true;
    const { rerender } = render(<Insights />);
    expect(mocks.record).not.toHaveBeenCalled();

    mocks.pending = false;
    mocks.target = "cooling";
    rerender(<Insights />);
    expect(mocks.record).toHaveBeenCalledTimes(1);
    expect(mocks.record).toHaveBeenCalledWith({
      capability: { insightOpened: "cooling" },
    });
  });

  it("records each tab change, with every GPU tab counted as gpu", () => {
    mocks.gpuNames = ["GPU A", "GPU B"];
    mocks.target = "GPU A";
    const { rerender } = render(<Insights />);
    mocks.target = "GPU B";
    rerender(<Insights />);
    mocks.target = "process";
    rerender(<Insights />);

    expect(mocks.record.mock.calls.map(([event]) => event)).toEqual([
      { capability: { insightOpened: "gpu" } },
      { capability: { insightOpened: "gpu" } },
      { capability: { insightOpened: "process" } },
    ]);
  });

  it("records the storage tab as storage", () => {
    mocks.target = "storage";
    render(<Insights />);

    expect(mocks.record).toHaveBeenCalledTimes(1);
    expect(mocks.record).toHaveBeenCalledWith({
      capability: { insightOpened: "storage" },
    });
  });

  it("records the Workload Periods tab as workload", () => {
    mocks.target = "workload";
    render(<Insights />);

    expect(screen.getByRole("tab", { name: "Workload" })).toBeTruthy();
    expect(mocks.record.mock.calls.map(([event]) => event)).toEqual([
      { capability: { insightOpened: "workload" } },
    ]);
  });

  it("records the tab a stored target resolves to, not the stored name", () => {
    // A stored GPU tab that no longer exists falls back to the main tab.
    mocks.target = "Removed GPU";
    render(<Insights />);

    expect(mocks.record).toHaveBeenCalledTimes(1);
    expect(mocks.record).toHaveBeenCalledWith({
      capability: { insightOpened: "hardware" },
    });
  });

  it("waits for the GPU names so a stored GPU tab is not counted as hardware", () => {
    // Until the names load, a stored GPU tab is shown as the main tab.
    mocks.gpuNamesSettled = false;
    mocks.target = "GPU A";
    const { rerender } = render(<Insights />);
    expect(mocks.record).not.toHaveBeenCalled();

    mocks.gpuNames = ["GPU A"];
    mocks.gpuNamesSettled = true;
    rerender(<Insights />);

    expect(mocks.record.mock.calls.map(([event]) => event)).toEqual([
      { capability: { insightOpened: "gpu" } },
    ]);
  });
});

describe("Insights chart navigation", () => {
  beforeEach(() => {
    mocks.gpuNames = ["GPU A"];
    mocks.gpuNamesSettled = true;
    mocks.target = "main";
    mocks.pending = false;
    mocks.setTarget.mockReset();
  });

  afterEach(() => {
    vi.useRealTimers();
    cleanup();
    mocks.record.mockClear();
  });

  it("renders the GPU tab without duplicate React key warnings", () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.target = "GPU A";

    render(<Insights />);

    expect(screen.getAllByTestId("gpu-insight-chart")).toHaveLength(15);
    const duplicateKeyCalls = errorSpy.mock.calls.filter((args) =>
      args.some(
        (arg) =>
          typeof arg === "string" &&
          arg.includes("Encountered two children with the same key"),
      ),
    );
    expect(duplicateKeyCalls).toHaveLength(0);
    errorSpy.mockRestore();
  });

  it("disables the newer-offset button at 0 and never produces negative offsets", () => {
    mocks.target = "main";
    render(<Insights />);

    const charts = screen.getAllByTestId("insight-chart");
    expect(charts[0]).toHaveAttribute("data-offset", "0");

    const buttons = within(screen.getByRole("tabpanel")).getAllByRole("button");
    const olderButton = buttons[0];
    const newerButton = buttons[1];

    expect(newerButton).toBeDisabled();

    fireEvent.click(olderButton);
    expect(charts[0]).toHaveAttribute("data-offset", "1");
    expect(newerButton).toBeEnabled();

    fireEvent.click(newerButton);
    expect(charts[0]).toHaveAttribute("data-offset", "0");
    expect(newerButton).toBeDisabled();
  });

  it("clears an active scrub interval when unmounted while holding the button", () => {
    // Only intervals: the scroll area leaves its own timeout pending.
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    mocks.target = "main";
    const { unmount } = render(<Insights />);

    const olderButton = within(screen.getByRole("tabpanel")).getAllByRole(
      "button",
    )[0];
    fireEvent.mouseDown(olderButton);
    expect(vi.getTimerCount()).toBeGreaterThan(0);

    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("Insights opening Snapshot from the Workload tab", () => {
  beforeEach(() => {
    mocks.target = "workload";
    mocks.pending = false;
    mocks.setTarget.mockReset();
  });
  afterEach(cleanup);

  const period = {
    start: "2026-12-20T09:00:00.000Z",
    end: "2026-12-20T10:00:00.000Z",
  };

  it("requests the period, then switches to the Snapshot tab", async () => {
    mocks.setTarget.mockResolvedValue(undefined);
    const store = createStore();
    render(
      <Provider store={store}>
        <Insights />
      </Provider>,
    );

    await mocks.openInSnapshot?.(period);

    expect(mocks.setTarget).toHaveBeenCalledWith("snapshot");
    expect(store.get(snapshotPeriodRequestAtom)).toEqual(period);
  });

  it("withdraws the request and rejects when the switch cannot be saved", async () => {
    mocks.setTarget.mockRejectedValue(new Error("store write failed"));
    const store = createStore();
    render(
      <Provider store={store}>
        <Insights />
      </Provider>,
    );

    await expect(mocks.openInSnapshot?.(period)).rejects.toThrow(
      "store write failed",
    );
    expect(store.get(snapshotPeriodRequestAtom)).toBeNull();
  });
});
