import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "@/lib/i18n";
import { SnapshotControls } from "./SnapshotControls";

const renderControls = (gpuNamesHasError: boolean, onRetryGpuNames = vi.fn()) =>
  render(
    <SnapshotControls
      period={{
        start: "2026-12-20T09:00:00.000Z",
        end: "2026-12-20T10:00:00.000Z",
      }}
      setPeriod={vi.fn()}
      cpuRange={{ type: "cpu", value: [0, 100] }}
      setCpuRange={vi.fn()}
      memoryRange={{ type: "memory", value: [0, 1024] }}
      setMemoryRange={vi.fn()}
      axis={{ kind: "system", hardwareType: "cpu" }}
      setAxis={vi.fn()}
      gpuNames={[]}
      gpuNamesHasError={gpuNamesHasError}
      onRetryGpuNames={onRetryGpuNames}
      selectedMemoryMaxMB={1024}
      memoryMaxOption="device"
      setMemoryMaxOption={vi.fn()}
      totalMemoryMB={1024}
    />,
  );

describe("SnapshotControls", () => {
  beforeEach(() => {
    // Radix Slider measures itself; jsdom has no ResizeObserver.
    vi.stubGlobal(
      "ResizeObserver",
      class ResizeObserver {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("says beside the picker when the GPU axes could not be loaded, with a retry", () => {
    const onRetryGpuNames = vi.fn();
    renderControls(true, onRetryGpuNames);

    expect(
      screen.getByText(
        "GPU readings could not be loaded, so they are missing from this list.",
      ),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetryGpuNames).toHaveBeenCalledOnce();
  });

  it("shows no failure when the GPU names were read, even if there are none", () => {
    renderControls(false);

    expect(screen.queryByTestId("load-failure")).toBeNull();
  });
});
