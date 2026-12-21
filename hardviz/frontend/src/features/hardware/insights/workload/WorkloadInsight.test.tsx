import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "@/lib/i18n";
import { buildWorkloadPeriods } from "@/e2e/fixtures/archive";
import { WorkloadInsight } from "./WorkloadInsight";

const mocks = vi.hoisted(() => ({
  getWorkloadPeriods: vi.fn(),
  setStore: vi.fn(),
}));

vi.mock("@/rspc/bindings", () => ({
  commands: { getWorkloadPeriods: mocks.getWorkloadPeriods },
}));
// A working store: the value changes once the write succeeds.
vi.mock("@/hooks/tauri/useTauriStore", async () => {
  const { useState } = await vi.importActual<typeof import("react")>("react");
  return {
    useTauriStore: <T,>(_key: string, fallback: T) => {
      const [value, setValue] = useState(fallback);
      const save = async (next: T) => {
        await mocks.setStore(next);
        setValue(next);
      };
      return [value, save, false];
    },
  };
});
// A native select, so a test can pick an option without a pointer.
vi.mock("@/components/ui/select", () => ({
  Select: ({
    children,
    onValueChange,
    value,
  }: {
    children: ReactNode;
    onValueChange: (value: string) => void;
    value: string;
  }) => (
    <select
      onChange={(event) => onValueChange(event.currentTarget.value)}
      value={value}
    >
      {children}
    </select>
  ),
  SelectContent: ({ children }: { children: ReactNode }) => children,
  SelectItem: ({ children, value }: { children: ReactNode; value: string }) => (
    <option value={value}>{children}</option>
  ),
  SelectTrigger: () => null,
  SelectValue: () => null,
}));
vi.mock("@/features/hardware/insights/components/SelectPeriod", () => ({
  SelectPeriod: ({ onChange }: { onChange: (range: number) => void }) => (
    <button type="button" onClick={() => onChange(43200)}>
      pick 30 days
    </button>
  ),
}));
vi.mock("@/hooks/navigation/useDatabaseConversionSettings", () => ({
  useDatabaseConversionSettings: () => vi.fn(),
  useOffersDatabaseConversionSettings: () => true,
}));

const END_AT = "2026-12-20T12:00:00.000Z";

describe("WorkloadInsight", () => {
  beforeEach(() => {
    mocks.getWorkloadPeriods.mockReset();
    mocks.setStore.mockReset();
    mocks.setStore.mockResolvedValue(undefined);
  });
  afterEach(cleanup);

  it("lists the periods newest first with their notes", async () => {
    mocks.getWorkloadPeriods.mockResolvedValue({
      status: "ok",
      data: buildWorkloadPeriods(END_AT),
    });
    render(
      <WorkloadInsight
        onOpenInSnapshot={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    const rows = await screen.findAllByTestId("workload-period-row");
    expect(
      rows.map((row) => within(row).getAllByRole("cell")[0].textContent),
    ).toEqual([
      expect.stringContaining("fixture-encoder"),
      expect.stringContaining("fixture-game"),
      expect.stringContaining("rustc"),
      expect.stringContaining("javaw.exe"),
    ]);
    expect(rows[1].textContent).toContain("Overlaps with fixture-encoder");
    expect(rows[3].textContent).toContain("Generic runtime");
    expect(rows[3].textContent).toContain(
      "GPU usage was not recorded for all of this period",
    );
    // App CPU usage is the default metric: peak, then average.
    expect(rows[2].textContent).toContain("97.4 %");
    expect(rows[2].textContent).toContain("81.3 %");
  });

  it("opens Insight Snapshot on a period's own start and end", async () => {
    const read = buildWorkloadPeriods(END_AT);
    mocks.getWorkloadPeriods.mockResolvedValue({ status: "ok", data: read });
    const onOpenInSnapshot = vi.fn().mockResolvedValue(undefined);
    render(<WorkloadInsight onOpenInSnapshot={onOpenInSnapshot} />);

    const rows = await screen.findAllByTestId("workload-period-row");
    fireEvent.click(
      within(rows[2]).getByRole("button", { name: "Open in Snapshot" }),
    );

    if (read.kind !== "available") {
      throw new Error("fixture must be available");
    }
    const rustc = read.periods.find((p) => p.process_name === "rustc");
    expect(onOpenInSnapshot).toHaveBeenCalledWith({
      start: rustc?.start,
      end: rustc?.end,
    });
  });

  it("says under the range picker when the range could not be saved", async () => {
    mocks.getWorkloadPeriods.mockResolvedValue({
      status: "ok",
      data: buildWorkloadPeriods(END_AT),
    });
    mocks.setStore.mockRejectedValueOnce(new Error("store write failed"));
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});
    render(
      <WorkloadInsight
        onOpenInSnapshot={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "pick 30 days" }));

    expect(
      await screen.findByText(
        "Could not save this setting. The previous value was restored.",
      ),
    ).toBeTruthy();
    expect(mocks.setStore).toHaveBeenCalledWith(43200);
    consoleError.mockRestore();
  });

  it("keeps the chosen reading when the range changes", async () => {
    mocks.getWorkloadPeriods.mockResolvedValue({
      status: "ok",
      data: buildWorkloadPeriods(END_AT),
    });
    render(
      <WorkloadInsight
        onOpenInSnapshot={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    await screen.findAllByTestId("workload-period-row");

    const [metricSelect] = screen.getAllByRole("combobox");
    fireEvent.change(metricSelect, { target: { value: "cpuTemperature" } });
    fireEvent.click(screen.getByRole("button", { name: "pick 30 days" }));

    // The new range is read again, and the list keeps the chosen reading.
    await waitFor(() =>
      expect(mocks.getWorkloadPeriods).toHaveBeenCalledTimes(2),
    );
    await screen.findAllByTestId("workload-period-row");
    expect(
      (screen.getAllByRole("combobox")[0] as HTMLSelectElement).value,
    ).toBe("cpuTemperature");
  });

  it("says under the row when Snapshot could not be opened", async () => {
    mocks.getWorkloadPeriods.mockResolvedValue({
      status: "ok",
      data: buildWorkloadPeriods(END_AT),
    });
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});
    render(
      <WorkloadInsight
        onOpenInSnapshot={vi
          .fn()
          .mockRejectedValue(new Error("store write failed"))}
      />,
    );

    const rows = await screen.findAllByTestId("workload-period-row");
    fireEvent.click(
      within(rows[2]).getByRole("button", { name: "Open in Snapshot" }),
    );

    expect(
      await within(rows[2]).findByText("Could not switch to Snapshot."),
    ).toBeTruthy();
    expect(
      within(rows[0]).queryByText("Could not switch to Snapshot."),
    ).toBeNull();
    consoleError.mockRestore();
  });

  it("compares applications when switched to the application view", async () => {
    mocks.getWorkloadPeriods.mockResolvedValue({
      status: "ok",
      data: buildWorkloadPeriods(END_AT),
    });
    render(
      <WorkloadInsight
        onOpenInSnapshot={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    await screen.findAllByTestId("workload-period-row");
    fireEvent.click(screen.getByRole("button", { name: "Applications" }));

    const rows = screen.getAllByTestId("workload-application-row");
    expect(rows).toHaveLength(4);
    expect(screen.queryByTestId("workload-period-table")).toBeNull();
    const javaw = rows.find((row) => row.textContent?.includes("javaw.exe"));
    expect(javaw?.textContent).toContain(
      "Generic runtime: may combine several programs",
    );
  });

  it("says the native database is needed instead of showing an empty list", async () => {
    mocks.getWorkloadPeriods.mockResolvedValue({
      status: "ok",
      data: { kind: "needsNativeDatabase" },
    });
    render(
      <WorkloadInsight
        onOpenInSnapshot={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    expect(
      await screen.findByTestId("workload-needs-native-database"),
    ).toBeTruthy();
    expect(screen.queryByTestId("workload-empty")).toBeNull();
  });

  it("shows an empty range as empty, not as a failure", async () => {
    mocks.getWorkloadPeriods.mockResolvedValue({
      status: "ok",
      data: { kind: "available", periods: [] },
    });
    render(
      <WorkloadInsight
        onOpenInSnapshot={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    expect(await screen.findByTestId("workload-empty")).toBeTruthy();
  });

  it("shows a failed read with a retry that reads again", async () => {
    mocks.getWorkloadPeriods.mockResolvedValueOnce({
      status: "error",
      error: "database closed",
    });
    mocks.getWorkloadPeriods.mockResolvedValue({
      status: "ok",
      data: buildWorkloadPeriods(END_AT),
    });
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});
    render(
      <WorkloadInsight
        onOpenInSnapshot={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    fireEvent.click(await screen.findByRole("button", { name: "Try again" }));

    await waitFor(() =>
      expect(screen.getAllByTestId("workload-period-row")).toHaveLength(4),
    );
    expect(mocks.getWorkloadPeriods).toHaveBeenCalledTimes(2);
    consoleError.mockRestore();
  });
});
