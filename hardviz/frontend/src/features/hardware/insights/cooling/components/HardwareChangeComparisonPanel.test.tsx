import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { createStore, Provider } from "jotai";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  HardwareChange_Serialize as HardwareChange,
  HardwareChangeAmbientReading_Serialize as HardwareChangeAmbientReading,
  HardwareChangeBandComparison_Serialize as HardwareChangeBandComparison,
  HardwareChangeComparison_Serialize as HardwareChangeComparison,
  HardwareChangeComparisons_Serialize as HardwareChangeComparisons,
  HardwareChangeComparisonWindow_Serialize as HardwareChangeComparisonWindow,
  HardwareChanges_Serialize as HardwareChanges,
} from "@/rspc/bindings";
import { HardwareChangeComparisonPanel } from "./HardwareChangeComparisonPanel";

const mocks = vi.hoisted(() => ({
  getHardwareChanges: vi.fn(),
  getHardwareChangeComparisons: vi.fn(),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) =>
      options == null ? key : `${key}:${JSON.stringify(options)}`,
    i18n: { language: "en" },
  }),
}));

vi.mock("@/hooks/settings/useSettingsAtom", () => ({
  useSettingsAtom: () => ({ settings: { temperatureUnit: "C" } }),
}));

vi.mock("@/rspc/bindings", () => ({
  commands: mocks,
}));

const PREFIX = "pages.insights.cooling.hardwareChange.comparison";

type ComparedState = Extract<
  HardwareChangeComparison["state"],
  { status: "compared" }
>;

const ok = <T,>(data: T) => ({ status: "ok" as const, data });

const cooler: HardwareChange = {
  date: "2026-10-24",
  parts: ["cooler"],
  note: null,
};

const records = (changes: HardwareChange[]): HardwareChanges => ({
  kind: "available",
  earliestDate: "2025-09-20",
  latestDate: "2026-11-30",
  changes,
});

const window = (
  startDate: string,
  endDate: string,
  recordedDays = 7,
  cutBy: string | null = null,
): HardwareChangeComparisonWindow => ({
  dates: { startDate, endDate },
  recordedDays,
  cutBy,
});

/** A band whose ΔT per watt has no fit on either side. */
const NO_FIT = {
  before: null,
  after: null,
  comparability: "tooFewSampleMinutes",
} as const;

const BEFORE = window("2026-10-17", "2026-10-23");
const AFTER = window("2026-10-25", "2026-10-31");

const bands: HardwareChangeBandComparison[] = [
  {
    band: "idle",
    before: { temperatureAvg: 40, sampleMinutes: 210 },
    after: { temperatureAvg: 35, sampleMinutes: 210 },
    comparability: "comparable",
  },
  {
    band: "high",
    before: { temperatureAvg: 70, sampleMinutes: 45 },
    after: { temperatureAvg: null, sampleMinutes: 12 },
    comparability: "tooFewSampleMinutes",
  },
];

const compared = (
  ambient: HardwareChangeAmbientReading = { kind: "noAmbientReading" },
  changeDate = cooler.date,
): HardwareChangeComparison => ({
  changeDate,
  windowDays: 7,
  state: {
    status: "compared",
    before: BEFORE,
    after: AFTER,
    bands,
    requiredSampleMinutes: 30,
    ambient,
    power: { kind: "notArchived" },
    fans: { kind: "notArchived" },
  },
});

const comparisons = (
  list: HardwareChangeComparison[],
): HardwareChangeComparisons => ({ kind: "available", comparisons: list });

const flush = async () => {
  await act(async () => {
    for (let i = 0; i < 8; i++) {
      await Promise.resolve();
    }
  });
};

const renderPanel = async () => {
  render(
    <Provider store={createStore()}>
      <HardwareChangeComparisonPanel />
    </Provider>,
  );
  await flush();
};

const panel = () => screen.getByTestId("hardware-change-comparison");

beforeEach(() => {
  mocks.getHardwareChanges.mockResolvedValue(ok(records([cooler])));
  mocks.getHardwareChangeComparisons.mockResolvedValue(
    ok(comparisons([compared()])),
  );
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("HardwareChangeComparisonPanel", () => {
  it("renders nothing and asks for no comparison while there are no records", async () => {
    mocks.getHardwareChanges.mockResolvedValue(ok(records([])));

    await renderPanel();

    expect(screen.queryByTestId("hardware-change-comparison")).toBeNull();
    expect(mocks.getHardwareChangeComparisons).not.toHaveBeenCalled();
  });

  it("renders nothing while the native database is not in use", async () => {
    mocks.getHardwareChanges.mockResolvedValue(
      ok({ kind: "needsNativeDatabase" }),
    );

    await renderPanel();

    expect(screen.queryByTestId("hardware-change-comparison")).toBeNull();
    expect(mocks.getHardwareChangeComparisons).not.toHaveBeenCalled();
  });

  it("states both windows and compares each band without a verdict", async () => {
    await renderPanel();

    expect(
      screen.getByTestId("hardware-change-comparison-windows").textContent,
    ).toContain(`${PREFIX}.windows:`);
    const table = screen.getByTestId("hardware-change-comparison-table");
    expect(table.textContent).toContain(`${PREFIX}.absoluteTitle`);
    expect(table.textContent).toContain("40.0°C");
    expect(table.textContent).toContain("35.0°C");
    expect(table.textContent).toContain("−5.0°C");
    // The high band is short of minutes after the change.
    expect(table.textContent).toContain(
      `${PREFIX}.withheld:${JSON.stringify({ before: 45, after: 12, required: 30 })}`,
    );
    // Without an ambient reading, the room-temperature caveat leads.
    expect(
      screen.getByTestId("hardware-change-comparison-no-ambient"),
    ).toBeTruthy();
  });

  it("reports progress and no numbers while the after window is filling", async () => {
    mocks.getHardwareChangeComparisons.mockResolvedValue(
      ok(
        comparisons([
          {
            changeDate: cooler.date,
            windowDays: 7,
            state: {
              status: "collecting",
              before: BEFORE,
              after: window("2026-10-25", "2026-10-27", 3),
            },
          },
        ]),
      ),
    );

    await renderPanel();

    expect(
      screen.getByTestId("hardware-change-comparison-collecting").textContent,
    ).toBe(`${PREFIX}.collecting:${JSON.stringify({ days: 3, required: 7 })}`);
    expect(screen.queryByTestId("hardware-change-comparison-table")).toBeNull();
  });

  it("says why a window cut by a neighbouring change is short", async () => {
    mocks.getHardwareChangeComparisons.mockResolvedValue(
      ok(
        comparisons([
          {
            ...compared(),
            state: {
              ...(compared().state as Extract<
                HardwareChangeComparison["state"],
                { status: "compared" }
              >),
              before: window("2026-10-21", "2026-10-23", 3, "2026-10-20"),
            },
          },
        ]),
      ),
    );

    await renderPanel();

    expect(
      screen.getByTestId("hardware-change-comparison-windows").textContent,
    ).toContain(`${PREFIX}.cutBy`);
  });

  it("compares the Thermal Delta beside CPU temperature when one ambient source covers both windows", async () => {
    mocks.getHardwareChangeComparisons.mockResolvedValue(
      ok(
        comparisons([
          compared({
            kind: "sameSource",
            source: "Room",
            requiredSampleMinutes: 30,
            deltaPerWattRequiredPairedMinutes: 60,
            bands: [
              {
                band: "idle",
                before: { deltaAvg: 15, sampleMinutes: 210 },
                after: { deltaAvg: 11, sampleMinutes: 210 },
                comparability: "comparable",
                deltaPerWatt: NO_FIT,
              },
              // Too few paired minutes for the Thermal Delta, while the CPU
              // temperature of the same band is still compared.
              {
                band: "low",
                before: { deltaAvg: 25, sampleMinutes: 20 },
                after: { deltaAvg: 22, sampleMinutes: 210 },
                comparability: "tooFewSampleMinutes",
                deltaPerWatt: NO_FIT,
              },
            ],
          }),
        ]),
      ),
    );

    await renderPanel();

    const [deltaTable, absoluteTable] = screen.getAllByTestId(
      "hardware-change-comparison-table",
    );
    expect(deltaTable.textContent).toContain(
      `${PREFIX}.thermalDeltaTitle:${JSON.stringify({ source: "Room" })}`,
    );
    expect(deltaTable.textContent).toContain("−4.0°C");
    expect(deltaTable.textContent).toContain(
      `${PREFIX}.withheld:${JSON.stringify({ before: 20, after: 210, required: 30 })}`,
    );
    expect(absoluteTable.textContent).toContain(`${PREFIX}.absoluteTitle`);
    expect(absoluteTable.textContent).toContain("−5.0°C");
    expect(
      screen.queryByTestId("hardware-change-comparison-no-ambient"),
    ).toBeNull();
  });

  it("names both sources and falls back to CPU temperature when they differ", async () => {
    mocks.getHardwareChangeComparisons.mockResolvedValue(
      ok(
        comparisons([
          compared({ kind: "sourceDiffers", before: null, after: "Desk" }),
        ]),
      ),
    );

    await renderPanel();

    expect(
      screen.getByTestId("hardware-change-comparison-source-differs")
        .textContent,
    ).toBe(
      `${PREFIX}.sourceDiffers:${JSON.stringify({
        before: `${PREFIX}.noSource`,
        after: "Desk",
      })}`,
    );
    expect(
      screen.getByTestId("hardware-change-comparison-table").textContent,
    ).toContain(`${PREFIX}.absoluteTitle`);
  });

  it("says a change whose records aged out can no longer be compared", async () => {
    mocks.getHardwareChangeComparisons.mockResolvedValue(
      ok(
        comparisons([
          {
            changeDate: cooler.date,
            windowDays: 7,
            state: { status: "evidenceExpired" },
          },
        ]),
      ),
    );

    await renderPanel();

    expect(panel().textContent).toContain(`${PREFIX}.evidenceExpired`);
    expect(
      screen.queryByTestId("hardware-change-comparison-windows"),
    ).toBeNull();
  });

  it("warns that load bands are not workloads across a CPU change", async () => {
    mocks.getHardwareChanges.mockResolvedValue(
      ok(records([{ ...cooler, parts: ["cpu", "cooler"] }])),
    );

    await renderPanel();

    expect(panel().textContent).toContain(`${PREFIX}.cpuCaveat`);
  });

  it("shows the latest change by default", async () => {
    const fans: HardwareChange = {
      date: "2026-09-10",
      parts: ["fan"],
      note: null,
    };
    mocks.getHardwareChanges.mockResolvedValue(ok(records([fans, cooler])));
    mocks.getHardwareChangeComparisons.mockResolvedValue(
      ok(
        comparisons([
          {
            changeDate: fans.date,
            windowDays: 7,
            state: { status: "evidenceExpired" },
          },
          compared(),
        ]),
      ),
    );

    await renderPanel();

    expect(
      screen.getByTestId("hardware-change-comparison-select"),
    ).toBeTruthy();
    expect(screen.getByTestId("hardware-change-comparison-table")).toBeTruthy();
  });

  describe("power, fans and ΔT per watt", () => {
    const metric = (
      band: "idle" | "high",
      before: number,
      after: number,
      minutes = 210,
    ) => ({
      band,
      before: { avg: before, sampleMinutes: minutes },
      after: { avg: after, sampleMinutes: minutes },
      comparability: (minutes >= 30 ? "comparable" : "tooFewSampleMinutes") as
        | "comparable"
        | "tooFewSampleMinutes",
    });

    const withPowerAndFans = (
      power: ComparedState["power"],
      fans: ComparedState["fans"],
      ambient: HardwareChangeAmbientReading = { kind: "noAmbientReading" },
    ): HardwareChangeComparison => {
      const base = compared(ambient);
      return {
        ...base,
        state: { ...(base.state as ComparedState), power, fans },
      };
    };

    it("compares package power and the first fan, and lists fans seen on one side", async () => {
      mocks.getHardwareChangeComparisons.mockResolvedValue(
        ok(
          comparisons([
            withPowerAndFans(
              { kind: "compared", bands: [metric("idle", 20, 15)] },
              {
                kind: "paired",
                fans: [
                  { fanSource: "CPU_FAN", bands: [metric("idle", 1100, 850)] },
                  { fanSource: "SYS_FAN1", bands: [metric("idle", 800, 790)] },
                ],
                beforeOnly: [],
                afterOnly: ["PUMP"],
              },
            ),
          ]),
        ),
      );

      await renderPanel();

      const power = screen.getByTestId("hardware-change-comparison-power");
      expect(power.textContent).toContain(`${PREFIX}.powerTitle`);
      expect(power.textContent).toContain("20.0 W");
      expect(power.textContent).toContain("−5.0 W");
      const fan = screen.getByTestId("hardware-change-comparison-fan");
      expect(fan.textContent).toContain(
        `${PREFIX}.fanTitle:${JSON.stringify({ fan: "CPU_FAN" })}`,
      );
      expect(fan.textContent).toContain("−250 rpm");
      expect(
        screen.getByTestId("hardware-change-comparison-fan-select"),
      ).toBeTruthy();
      expect(panel().textContent).toContain(
        `${PREFIX}.fansAfterOnly:${JSON.stringify({ fans: "PUMP" })}`,
      );
    });

    it("says power and fan speed were not archived rather than showing zero", async () => {
      await renderPanel();

      expect(
        screen.getByTestId("hardware-change-comparison-power-not-archived"),
      ).toBeTruthy();
      expect(
        screen.getByTestId("hardware-change-comparison-fans-not-archived"),
      ).toBeTruthy();
      expect(
        screen.queryByTestId("hardware-change-comparison-power"),
      ).toBeNull();
    });

    it("lists each side's fans without pairing them after a motherboard change", async () => {
      mocks.getHardwareChangeComparisons.mockResolvedValue(
        ok(
          comparisons([
            withPowerAndFans(
              { kind: "notArchived" },
              { kind: "notPaired", before: ["CPU_FAN"], after: [] },
            ),
          ]),
        ),
      );

      await renderPanel();

      expect(
        screen.getByTestId("hardware-change-comparison-fans-not-paired")
          .textContent,
      ).toBe(
        `${PREFIX}.fansNotPaired:${JSON.stringify({
          before: "CPU_FAN",
          after: `${PREFIX}.noFans`,
        })}`,
      );
      expect(screen.queryByTestId("hardware-change-comparison-fan")).toBeNull();
    });

    it("adds ΔT per watt when one ambient source covers both windows", async () => {
      mocks.getHardwareChangeComparisons.mockResolvedValue(
        ok(
          comparisons([
            compared({
              kind: "sameSource",
              source: "Room",
              requiredSampleMinutes: 30,
              deltaPerWattRequiredPairedMinutes: 60,
              bands: [
                {
                  band: "idle",
                  before: { deltaAvg: 15, sampleMinutes: 210 },
                  after: { deltaAvg: 11, sampleMinutes: 210 },
                  comparability: "comparable",
                  deltaPerWatt: {
                    before: { slope: 0.5, pairedMinutes: 210 },
                    after: { slope: 0.4, pairedMinutes: 210 },
                    comparability: "comparable",
                  },
                },
              ],
            }),
          ]),
        ),
      );

      await renderPanel();

      const table = screen.getByTestId(
        "hardware-change-comparison-delta-per-watt",
      );
      expect(table.textContent).toContain(
        `${PREFIX}.deltaPerWattTitle:${JSON.stringify({ source: "Room" })}`,
      );
      expect(table.textContent).toContain("−0.10 K/W");
    });

    it("puts package power before temperature after a CPU change", async () => {
      mocks.getHardwareChanges.mockResolvedValue(
        ok(records([{ ...cooler, parts: ["cpu"] }])),
      );
      mocks.getHardwareChangeComparisons.mockResolvedValue(
        ok(
          comparisons([
            withPowerAndFans(
              { kind: "compared", bands: [metric("idle", 20, 35)] },
              { kind: "notArchived" },
            ),
          ]),
        ),
      );

      await renderPanel();

      const power = screen.getByTestId("hardware-change-comparison-power");
      const temperature = screen.getByTestId(
        "hardware-change-comparison-table",
      );
      expect(
        power.compareDocumentPosition(temperature) &
          Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
    });
  });

  it("reports a failed read in its place and retries it", async () => {
    mocks.getHardwareChangeComparisons
      .mockResolvedValueOnce({ status: "error", error: "boom" })
      .mockResolvedValue(ok(comparisons([compared()])));
    const consoleError = vi
      .spyOn(console, "error")
      .mockImplementation(() => {});

    await renderPanel();

    expect(screen.queryByTestId("hardware-change-comparison")).toBeNull();
    fireEvent.click(screen.getByRole("button"));
    await flush();

    expect(screen.getByTestId("hardware-change-comparison-table")).toBeTruthy();
    expect(mocks.getHardwareChangeComparisons).toHaveBeenCalledTimes(2);
    consoleError.mockRestore();
  });
});
