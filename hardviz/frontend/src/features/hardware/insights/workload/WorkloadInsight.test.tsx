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
import {
  buildProcessIcons,
  buildWorkloadPeriods,
} from "@/e2e/fixtures/archive";
import { WorkloadInsight } from "./WorkloadInsight";

const mocks = vi.hoisted(() => ({
  getWorkloadPeriods: vi.fn(),
  getProcessIcons: vi.fn(),
  getDataArchiveSeries: vi.fn(),
  getGpuArchiveSeries: vi.fn(),
  setStore: vi.fn(),
}));

vi.mock("@/rspc/bindings", () => ({
  commands: {
    getWorkloadPeriods: mocks.getWorkloadPeriods,
    getProcessIcons: mocks.getProcessIcons,
    getDataArchiveSeries: mocks.getDataArchiveSeries,
    getGpuArchiveSeries: mocks.getGpuArchiveSeries,
  },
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

// Local noon, so the fixture's days do not depend on the time zone.
const END_AT = new Date(2026, 11, 20, 12).toISOString();

const renderReady = async (
  onOpenInSnapshot = vi.fn().mockResolvedValue(undefined),
) => {
  mocks.getWorkloadPeriods.mockResolvedValue({
    status: "ok",
    data: buildWorkloadPeriods(END_AT),
  });
  render(<WorkloadInsight onOpenInSnapshot={onOpenInSnapshot} />);
  await screen.findAllByTestId("activity-day");
  return onOpenInSnapshot;
};

const compareApps = () =>
  fireEvent.click(screen.getByRole("button", { name: "Compare apps" }));

describe("WorkloadInsight", () => {
  beforeEach(() => {
    mocks.getWorkloadPeriods.mockReset();
    mocks.getProcessIcons.mockReset();
    mocks.getProcessIcons.mockImplementation(async (names: string[]) => ({
      status: "ok",
      data: buildProcessIcons(names),
    }));
    mocks.setStore.mockReset();
    mocks.getDataArchiveSeries.mockReset();
    mocks.getDataArchiveSeries.mockResolvedValue({ status: "ok", data: [] });
    mocks.getGpuArchiveSeries.mockReset();
    mocks.getGpuArchiveSeries.mockResolvedValue({ status: "ok", data: [] });
    mocks.setStore.mockResolvedValue(undefined);
  });
  afterEach(cleanup);

  it("opens on the newest day, with a card per period", async () => {
    await renderReady();

    const days = screen.getAllByTestId("activity-day");
    // The game and encoder today, the compile yesterday, Java the day before.
    expect(days).toHaveLength(3);
    const cards = screen.getAllByTestId("activity-card");
    expect(cards).toHaveLength(2);
    expect(cards[0].textContent).toContain("fixture-encoder");
    expect(cards[0].textContent).toContain(
      "Active at the same time: fixture-game",
    );
    // A closed day still names what ran.
    expect(days[1].textContent).toContain("rustc");
    expect(
      within(days[0]).getAllByTestId("activity-timeline-bar"),
    ).toHaveLength(2);
  });

  it("shows each application's icon, or a generic one when none is recorded", async () => {
    await renderReady();

    const [encoder, game] = screen.getAllByTestId("activity-card");
    expect(
      (await within(game).findByTestId("process-icon")).getAttribute("src"),
    ).toBe(buildProcessIcons(["fixture-game"])["fixture-game"]);
    expect(within(encoder).getByTestId("process-icon-generic")).toBeDefined();
    // Every name is asked for once, however many periods it has.
    expect(mocks.getProcessIcons).toHaveBeenCalledTimes(1);
    expect(new Set(mocks.getProcessIcons.mock.calls[0][0]).size).toBe(
      mocks.getProcessIcons.mock.calls[0][0].length,
    );

    compareApps();
    const rows = screen.getAllByTestId("workload-application-row");
    expect(within(rows[3]).getByTestId("process-icon")).toBeDefined();
  });

  it("gives a name shared with an Object member the generic icon", async () => {
    const workload = buildWorkloadPeriods(END_AT);
    if (workload.kind !== "available") {
      throw new Error("the fixture has periods");
    }
    mocks.getWorkloadPeriods.mockResolvedValue({
      status: "ok",
      data: {
        ...workload,
        periods: workload.periods.map((period) => ({
          ...period,
          process_name: "constructor",
        })),
      },
    });
    render(<WorkloadInsight onOpenInSnapshot={vi.fn()} />);

    const [card] = await screen.findAllByTestId("activity-card");
    expect(within(card).getByTestId("process-icon-generic")).toBeDefined();
  });

  it("keeps the history when the icons cannot be read", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.getProcessIcons.mockResolvedValue({ status: "error", error: "no" });
    await renderReady();

    await waitFor(() => expect(logged).toHaveBeenCalled());
    expect(screen.getAllByTestId("activity-card")).toHaveLength(2);
    expect(screen.queryByTestId("process-icon")).toBeNull();
    logged.mockRestore();
  });

  it("shows the GPU usage that lists an app whose CPU usage is low", async () => {
    await renderReady();

    // The encoder's CPU usage stays under the rule; its GPU usage does not.
    const [encoder] = screen.getAllByTestId("activity-card");
    expect(encoder.textContent).toContain("Avg 3.1 % / Max 4.8 %");
    expect(encoder.textContent).toContain("Avg 24.0 % / Max 31.0 %");
    expect(encoder.textContent).toContain("Mainly GPU");
    expect(encoder.textContent).not.toContain("CPU threads on average");
    expect(
      screen.getByText(
        /about one CPU thread \(5\.6% of this PC's CPU\) or 20% of the GPU/,
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(/at least 25% of the CPU or 50% of the GPU, 1 minute/),
    ).toBeTruthy();
  });

  it("explains a low CPU percentage as the threads it amounts to", async () => {
    await renderReady();

    fireEvent.click(screen.getByRole("button", { name: /javaw\.exe/ }));

    const card = screen
      .getAllByTestId("activity-card")
      .find((candidate) => candidate.textContent?.includes("javaw.exe"));
    expect(card?.textContent).toContain("Avg 6.4 % / Max 8.1 %");
    expect(card?.textContent).toContain(
      "Equal to about 1.0 CPU threads on average",
    );
  });

  it("reads a day's load only once the day is open", async () => {
    await renderReady();
    await waitFor(() =>
      expect(mocks.getDataArchiveSeries).toHaveBeenCalledTimes(1),
    );

    fireEvent.click(screen.getByRole("button", { name: /rustc/ }));

    expect(screen.getAllByTestId("activity-card")).toHaveLength(3);
    await waitFor(() =>
      expect(mocks.getDataArchiveSeries).toHaveBeenCalledTimes(2),
    );
  });

  it("keeps the bars and the other lane when one load cannot be read", async () => {
    mocks.getDataArchiveSeries.mockResolvedValue({
      status: "error",
      error: "database closed",
    });
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});
    await renderReady();

    const timeline = screen.getByTestId("activity-timeline");
    expect(await within(timeline).findByText("PC GPU usage")).toBeTruthy();
    expect(within(timeline).queryByText("PC CPU usage")).toBeNull();
    expect(screen.getAllByTestId("activity-timeline-bar")).toHaveLength(2);
    expect(consoleError).toHaveBeenCalled();
    consoleError.mockRestore();
  });

  it("names the GPU the history reads and lets the user change it", async () => {
    await renderReady();
    const select = screen.getByRole("combobox") as HTMLSelectElement;
    expect(select.value).toBe("HV Fixture GPU 8GB");
    const timeline = screen.getByTestId("activity-timeline");
    await within(timeline).findByText("PC GPU usage");

    // The new GPU's readings stay pending: the old GPU's must not stand in.
    mocks.getGpuArchiveSeries.mockReturnValue(new Promise(() => {}));

    fireEvent.change(select, { target: { value: "HV Fixture iGPU" } });

    await waitFor(() =>
      expect(mocks.getGpuArchiveSeries.mock.lastCall?.[2]).toBe(
        "HV Fixture iGPU",
      ),
    );
    expect(within(timeline).queryByText("PC GPU usage")).toBeNull();
    expect(within(timeline).getByText("PC CPU usage")).toBeTruthy();
  });

  it("opens Insight Snapshot on a period's own start and end", async () => {
    const onOpenInSnapshot = await renderReady();

    const [encoder] = screen.getAllByTestId("activity-card");
    fireEvent.click(
      within(encoder).getByRole("button", { name: "See graphs for this time" }),
    );

    const read = buildWorkloadPeriods(END_AT);
    if (read.kind !== "available") {
      throw new Error("fixture must be available");
    }
    const period = read.periods.find(
      (p) => p.process_name === "fixture-encoder",
    );
    expect(onOpenInSnapshot).toHaveBeenCalledWith({
      start: period?.start,
      end: period?.end,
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

  it("keeps the chosen view and reading when the range changes", async () => {
    await renderReady();
    compareApps();
    fireEvent.change(screen.getByRole("combobox"), {
      target: { value: "cpuPower" },
    });
    fireEvent.click(screen.getByRole("button", { name: "pick 30 days" }));

    await waitFor(() =>
      expect(mocks.getWorkloadPeriods).toHaveBeenCalledTimes(2),
    );
    await screen.findByTestId("workload-table");
    expect((screen.getByRole("combobox") as HTMLSelectElement).value).toBe(
      "cpuPower",
    );
  });

  it("says on the card when Snapshot could not be opened", async () => {
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});
    await renderReady(
      vi.fn().mockRejectedValue(new Error("store write failed")),
    );

    const cards = screen.getAllByTestId("activity-card");
    fireEvent.click(
      within(cards[1]).getByRole("button", {
        name: "See graphs for this time",
      }),
    );

    expect(
      await within(cards[1]).findByText("Could not open the graphs."),
    ).toBeTruthy();
    expect(
      within(cards[0]).queryByText("Could not open the graphs."),
    ).toBeNull();
    consoleError.mockRestore();
  });

  it("compares applications and lists one's times when it is opened", async () => {
    await renderReady();
    compareApps();

    const rows = screen.getAllByTestId("workload-application-row");
    expect(rows).toHaveLength(4);
    expect(screen.queryByTestId("workload-period-row")).toBeNull();
    expect(rows[3].textContent).toContain(
      "Generic runtime: may combine several programs",
    );

    const java = within(rows[3]).getByRole("button", { name: /javaw/ });
    fireEvent.click(java);
    expect(java.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByTestId("workload-period-row").textContent).toContain(
      "GPU usage was not recorded for all of this time",
    );
  });

  it("orders applications by the column that is clicked", async () => {
    await renderReady();
    compareApps();

    // App CPU, app GPU, then the PC reading: CPU temperature.
    const maxima = screen.getAllByRole("button", { name: "Max" });
    fireEvent.click(maxima[2]);
    expect(
      screen.getAllByTestId("workload-application-row")[0].textContent,
    ).toContain("rustc");

    // The order follows the reading that replaces it.
    fireEvent.change(screen.getByRole("combobox"), {
      target: { value: "gpuTemperature" },
    });
    expect(
      screen
        .getAllByRole("columnheader")
        .filter((th) => th.getAttribute("aria-sort") === "descending"),
    ).toHaveLength(1);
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
      data: { ...buildWorkloadPeriods(END_AT), periods: [] },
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
      expect(screen.getAllByTestId("activity-day")).toHaveLength(3),
    );
    expect(mocks.getWorkloadPeriods).toHaveBeenCalledTimes(2);
    consoleError.mockRestore();
  });
});
