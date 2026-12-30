import { act, cleanup, render, screen } from "@testing-library/react";
import { createStore, Provider } from "jotai";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cpuUsageHistoryAtom } from "@/features/hardware/store/liveUsage";
import { motherboardTempsAtom } from "@/features/hardware/store/sensors";
import { MotherboardSensorsPanel } from "./MotherboardSensorsPanel";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, values?: { program: string }) =>
      values ? `${key}:${values.program}` : key,
  }),
}));

vi.mock("@/hooks/settings/useSettingsAtom", () => ({
  useSettingsAtom: () => ({ settings: { temperatureUnit: "C" } }),
}));

const blocker = vi.hoisted(() => vi.fn());

vi.mock("@/rspc/bindings", () => ({
  commands: { getMotherboardSensorBlocker: blocker },
}));

describe("MotherboardSensorsPanel", () => {
  beforeEach(() => {
    blocker.mockReset().mockResolvedValue({ status: "ok", data: null });
  });
  afterEach(cleanup);

  it.each([
    ["NZXT CAM", "pages.performance.motherboardSensorsBlockedBy:NZXT CAM"],
    [null, "pages.performance.motherboardSensorsBlocked"],
  ])("says that %s blocks the sensors", async (program, text) => {
    blocker.mockResolvedValue({ status: "ok", data: { program } });
    const store = createStore();
    store.set(cpuUsageHistoryAtom, [42]);

    render(
      <Provider store={store}>
        <MotherboardSensorsPanel />
      </Provider>,
    );

    expect(await screen.findByText(text)).toBeVisible();
  });

  it("asks again until the monitor reports the failure", async () => {
    vi.useFakeTimers();
    try {
      const store = createStore();
      store.set(cpuUsageHistoryAtom, [42]);
      render(
        <Provider store={store}>
          <MotherboardSensorsPanel />
        </Provider>,
      );
      await act(() => vi.advanceTimersByTimeAsync(0));
      expect(
        screen.getByText("pages.performance.motherboardSensorsUnavailable"),
      ).toBeVisible();

      blocker.mockResolvedValue({ status: "ok", data: { program: null } });
      await act(() => vi.advanceTimersByTimeAsync(2000));
      expect(
        screen.getByText("pages.performance.motherboardSensorsBlocked"),
      ).toBeVisible();
    } finally {
      vi.useRealTimers();
    }
  });

  it("asks for a blocker only while the readings are missing", () => {
    const store = createStore();
    store.set(cpuUsageHistoryAtom, [42]);
    store.set(motherboardTempsAtom, [
      { name: "SYSTIN", value: 34, source: "NCT6799D" },
    ]);

    render(
      <Provider store={store}>
        <MotherboardSensorsPanel />
      </Provider>,
    );

    expect(blocker).not.toHaveBeenCalled();
  });

  it("waits for a sample before claiming the platform has no sensors", () => {
    const store = createStore();

    render(
      <Provider store={store}>
        <MotherboardSensorsPanel />
      </Provider>,
    );

    // Before the first hardware update, empty atoms mean "not yet", not "none".
    expect(screen.getByTestId("motherboard-sensors-loading")).toBeVisible();
    expect(
      screen.queryByText("pages.performance.motherboardSensorsUnavailable"),
    ).toBeNull();
  });

  it("reports absence once a sample arrived without sensor readings", () => {
    const store = createStore();
    store.set(cpuUsageHistoryAtom, [42]);

    render(
      <Provider store={store}>
        <MotherboardSensorsPanel />
      </Provider>,
    );

    expect(
      screen.getByText("pages.performance.motherboardSensorsUnavailable"),
    ).toBeVisible();
    expect(screen.queryByTestId("motherboard-sensors-loading")).toBeNull();
  });

  it("renders readings as soon as sensors report, regardless of sample state", () => {
    const store = createStore();
    store.set(motherboardTempsAtom, [
      { name: "SYSTIN", value: 34, source: "NCT6799D" },
    ]);

    render(
      <Provider store={store}>
        <MotherboardSensorsPanel />
      </Provider>,
    );

    expect(screen.getByText("SYSTIN")).toBeVisible();
    expect(screen.getByText("34 °C")).toBeVisible();
  });
});
