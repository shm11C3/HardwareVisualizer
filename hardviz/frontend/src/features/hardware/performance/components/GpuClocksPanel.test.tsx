import { cleanup, render, screen } from "@testing-library/react";
import { createStore, Provider } from "jotai";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  asLiveGpuId,
  liveGpuRecord,
  liveGpuSelection,
} from "@/features/hardware/gpuIdentity";
import {
  gpuClockHistoriesAtom,
  gpuClocksMapAtom,
  gpuNamesAtom,
} from "@/features/hardware/store/gpu";
import { selectedGpuIdAtom } from "@/features/hardware/store/selection";
import type { SensorSupport } from "@/rspc/bindings";
import { GpuClocksPanel } from "./GpuClocksPanel";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock("./GpuClockChart", () => ({
  GpuClockChart: ({
    metric,
    history,
  }: {
    metric: string;
    history: (number | null)[];
  }) => (
    <div
      data-testid={`clock-${metric}`}
      data-history={JSON.stringify(history)}
    />
  ),
}));

const NVIDIA = asLiveGpuId("nvapi:1");
const AMD = asLiveGpuId("pci:3:0:0");

const renderPanel = ({
  selected = NVIDIA,
  amdSupport = "unsupported",
  memoryMhz = [1188, 1188],
}: {
  selected?: typeof NVIDIA;
  amdSupport?: SensorSupport;
  memoryMhz?: (number | null)[];
} = {}) => {
  const store = createStore();
  store.set(
    gpuNamesAtom,
    liveGpuRecord([
      [NVIDIA, "NVIDIA GeForce RTX 5090"],
      [AMD, "AMD Radeon 780M"],
    ]),
  );
  store.set(selectedGpuIdAtom, liveGpuSelection(selected));
  store.set(
    gpuClocksMapAtom,
    liveGpuRecord([
      [NVIDIA, { coreMhz: 1800, memoryMhz: 1188, support: "supported" }],
      [AMD, { coreMhz: null, memoryMhz: null, support: amdSupport }],
    ]),
  );
  store.set(
    gpuClockHistoriesAtom,
    liveGpuRecord([[NVIDIA, { coreMhz: [2610, null], memoryMhz }]]),
  );
  render(
    <Provider store={store}>
      <GpuClocksPanel />
    </Provider>,
  );
};

describe("GpuClocksPanel", () => {
  afterEach(cleanup);

  it("charts the selected adapter's clocks and names that adapter", () => {
    renderPanel();

    expect(screen.getByTestId("clock-core")).toHaveAttribute(
      "data-history",
      "[2610,null]",
    );
    expect(screen.getByTestId("clock-memory")).toHaveAttribute(
      "data-history",
      "[1188,1188]",
    );
    expect(screen.getByText("NVIDIA GeForce RTX 5090")).toBeVisible();
  });

  it("leaves out a clock the adapter never reported", () => {
    renderPanel({ memoryMhz: [null, null] });

    expect(screen.getByTestId("clock-core")).toBeInTheDocument();
    expect(screen.queryByTestId("clock-memory")).toBeNull();
  });

  it("says an unsupported adapter has no clocks instead of charting another one", () => {
    renderPanel({ selected: AMD });

    expect(screen.queryByTestId("clock-core")).toBeNull();
    expect(
      screen.getByText("pages.performance.gpuClocks.unsupported"),
    ).toBeVisible();
    expect(screen.getByText("AMD Radeon 780M")).toBeVisible();
  });

  it("does not call missing readings unsupported while support is unknown", () => {
    renderPanel({ selected: AMD, amdSupport: "unknown" });

    expect(
      screen.getByText("pages.performance.gpuClocks.noReading"),
    ).toBeVisible();
    expect(
      screen.queryByText("pages.performance.gpuClocks.unsupported"),
    ).toBeNull();
  });
});
