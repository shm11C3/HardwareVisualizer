import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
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
vi.mock("@/hooks/tauri/useTauriStore", () => ({
  useTauriStore: (_key: string, fallback: unknown) => [
    fallback,
    mocks.setStore,
    false,
  ],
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
    render(<WorkloadInsight onOpenInSnapshot={vi.fn()} />);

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
    const onOpenInSnapshot = vi.fn();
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
    render(<WorkloadInsight onOpenInSnapshot={vi.fn()} />);

    fireEvent.click(screen.getByRole("button", { name: "pick 30 days" }));

    expect(
      await screen.findByText(
        "Could not save this setting. The previous value was restored.",
      ),
    ).toBeTruthy();
    expect(mocks.setStore).toHaveBeenCalledWith(43200);
    consoleError.mockRestore();
  });

  it("says the native database is needed instead of showing an empty list", async () => {
    mocks.getWorkloadPeriods.mockResolvedValue({
      status: "ok",
      data: { kind: "needsNativeDatabase" },
    });
    render(<WorkloadInsight onOpenInSnapshot={vi.fn()} />);

    expect(
      await screen.findByTestId("workload-needs-native-database"),
    ).toBeTruthy();
    expect(screen.queryByTestId("workload-empty")).toBeNull();
  });

  it("shows an empty range as empty, not as a failure", async () => {
    mocks.getWorkloadPeriods.mockResolvedValue({
      status: "ok",
      data: { kind: "available", periods: [], gpu_usage_recorded_since: null },
    });
    render(<WorkloadInsight onOpenInSnapshot={vi.fn()} />);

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
    render(<WorkloadInsight onOpenInSnapshot={vi.fn()} />);

    fireEvent.click(await screen.findByRole("button", { name: "Try again" }));

    await waitFor(() =>
      expect(screen.getAllByTestId("workload-period-row")).toHaveLength(4),
    );
    expect(mocks.getWorkloadPeriods).toHaveBeenCalledTimes(2);
    consoleError.mockRestore();
  });
});
