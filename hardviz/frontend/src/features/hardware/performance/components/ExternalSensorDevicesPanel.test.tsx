import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { externalSensorDevicesFixture } from "@/e2e/fixtures/hardware";
import en from "@/lang/en.json";
import {
  commands,
  type ExternalSensorDevice_Serialize as ExternalSensorDevice,
  type ExternalSensorDeviceCollection_Serialize as ExternalSensorDeviceCollection,
} from "@/rspc/bindings";
import { ExternalSensorDevicesPanel } from "./ExternalSensorDevicesPanel";

vi.mock("@/rspc/bindings", () => ({
  commands: { getExternalSensorDevices: vi.fn() },
}));

// Resolve real English copy so assertions read what the user would see.
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string) => {
      const template = key
        .split(".")
        .reduce<unknown>(
          (node, part) => (node as Record<string, unknown> | undefined)?.[part],
          en,
        );
      return typeof template === "string" ? template : key;
    },
  }),
}));

const getDevices = vi.mocked(commands.getExternalSensorDevices);

const collection = (
  overrides: Partial<ExternalSensorDeviceCollection> = {},
): ExternalSensorDeviceCollection => ({
  ...externalSensorDevicesFixture,
  ...overrides,
});

const [kraken, psuA, psuB] = externalSensorDevicesFixture.devices as [
  ExternalSensorDevice,
  ExternalSensorDevice,
  ExternalSensorDevice,
];

const renderWith = async (data: ExternalSensorDeviceCollection) => {
  getDevices.mockResolvedValue({ status: "ok", data });
  render(<ExternalSensorDevicesPanel visible />);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
};

const device = (title: string) => screen.getByRole("region", { name: title });

const row = (group: HTMLElement, label: string) =>
  within(group).getByText(label).parentElement as HTMLElement;

describe("ExternalSensorDevicesPanel", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    getDevices.mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("shows a loading skeleton until the first read settles", () => {
    getDevices.mockReturnValue(new Promise(() => {}));
    render(<ExternalSensorDevicesPanel visible />);

    expect(screen.getByTestId("external-sensor-devices-loading")).toBeVisible();
  });

  it("does not read while the panel is not visible", async () => {
    render(<ExternalSensorDevicesPanel visible={false} />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });

    expect(getDevices).not.toHaveBeenCalled();
  });

  it("shows a load failure with retry when the read fails", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    getDevices
      .mockResolvedValueOnce({ status: "error", error: "fixture failure" })
      .mockResolvedValue({ status: "ok", data: externalSensorDevicesFixture });
    render(<ExternalSensorDevicesPanel visible />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(screen.getByRole("alert")).toHaveTextContent(en.shared.loadFailed);
    expect(screen.queryByText("fixture failure")).toBeNull();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: en.shared.retry }));
    });

    expect(screen.queryByRole("alert")).toBeNull();
    expect(device("NZXT Kraken X42–X72")).toBeVisible();
  });

  it("shows a load failure rather than an empty state when enumeration failed", async () => {
    await renderWith(collection({ enumeration: "failed", devices: [] }));

    expect(screen.getByRole("alert")).toHaveTextContent(en.shared.loadFailed);
    expect(
      screen.queryByText(en.pages.performance.externalSensorDevices.noDevices),
    ).toBeNull();
  });

  it("says when the platform has no External Sensor Device support", async () => {
    await renderWith(
      collection({ platformSupport: "unsupported", devices: [] }),
    );

    expect(
      screen.getByText(en.pages.performance.externalSensorDevices.unsupported),
    ).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says when no supported device was found", async () => {
    await renderWith(collection({ devices: [] }));

    expect(
      screen.getByText(en.pages.performance.externalSensorDevices.noDevices),
    ).toBeVisible();
  });

  it("notes a partial read above the devices that did answer", async () => {
    await renderWith(collection({ enumeration: "partial", devices: [kraken] }));

    expect(
      screen.getByText(en.pages.performance.externalSensorDevices.partial),
    ).toBeVisible();
    expect(device("NZXT Kraken X42–X72")).toBeVisible();
  });

  it("does not claim nothing is connected after a partial read with no devices", async () => {
    await renderWith(collection({ enumeration: "partial", devices: [] }));

    expect(
      screen.getByText(en.pages.performance.externalSensorDevices.partial),
    ).toBeVisible();
    expect(
      screen.queryByText(en.pages.performance.externalSensorDevices.noDevices),
    ).toBeNull();
  });

  it("shows a cooler's coolant, fan and pump with its Source Label", async () => {
    await renderWith(collection({ devices: [kraken] }));

    const group = device("NZXT Kraken X42–X72");
    const channels = en.pages.performance.externalSensorDevices.channels;
    expect(within(group).getByText("kraken2 / Linux hwmon")).toBeVisible();
    expect(row(group, channels.coolant)).toHaveTextContent("31.5 °C");
    expect(row(group, channels.fan)).toHaveTextContent("1180 RPM (Active)");
    expect(row(group, channels.pump)).toHaveTextContent("2817 RPM (Active)");
    expect(within(group).queryByRole("table")).toBeNull();
  });

  it("shows a PSU's readings and its rail table with V, A and W columns", async () => {
    await renderWith(collection({ devices: [psuA] }));

    const group = device("Corsair HX750i");
    const channels = en.pages.performance.externalSensorDevices.channels;
    expect(row(group, channels.psuVrm)).toHaveTextContent("45.3 °C");
    expect(row(group, channels.psuCase)).toHaveTextContent("38.5 °C");
    // A stopped PSU fan at low load is an Inactive Fan Reading, not missing.
    expect(row(group, channels.fan)).toHaveTextContent("0 RPM (Inactive)");
    expect(row(group, channels.acInput)).toHaveTextContent("230.00 V");
    expect(row(group, "Total output, PSU-reported")).toHaveTextContent(
      "312.5 W",
    );

    const table = within(group).getByRole("table");
    expect(
      within(table)
        .getAllByRole("columnheader")
        .map((header) => header.textContent),
    ).toEqual(["Rail", "V", "A", "W"]);
    const rails = within(table)
      .getAllByRole("row")
      .slice(1)
      .map((tableRow) =>
        within(tableRow)
          .getAllByRole("cell")
          .map((cell) => cell.textContent),
      );
    expect(
      within(table)
        .getAllByRole("rowheader")
        .map((header) => header.textContent),
    ).toEqual(["+12 V", "+5 V", "+3.3 V"]);
    expect(rails).toEqual([
      ["12.06", "24.50", "295.5"],
      ["5.02", "2.50", "12.5"],
      ["3.31", "1.25", "4.3"],
    ]);
  });

  it("numbers two devices with the same display name in key order", async () => {
    // Listed out of key order on purpose: the ordinal follows the key.
    await renderWith(collection({ devices: [kraken, psuB, psuA] }));

    const groups = screen.getAllByTestId("external-sensor-device");
    expect(groups.map((group) => group.getAttribute("aria-label"))).toEqual([
      "NZXT Kraken X42–X72",
      "Corsair HX750i #2",
      "Corsair HX750i #1",
    ]);
    // #1 is the PSU with the lower key (suffix 0007, stopped fan).
    expect(
      row(
        device("Corsair HX750i #1"),
        en.pages.performance.externalSensorDevices.channels.fan,
      ),
    ).toHaveTextContent("0 RPM (Inactive)");
  });

  it("renders unavailable channels as N/A, never blank, zero or Invalid", async () => {
    await renderWith(
      collection({
        temperatureUnit: "F",
        devices: [
          {
            ...kraken,
            channels: [
              {
                role: { kind: "coolant" },
                reading: { quantity: "temperature", value: null },
              },
              {
                role: { kind: "fan" },
                reading: {
                  quantity: "rotationalSpeed",
                  value: null,
                  status: null,
                },
              },
              {
                role: { kind: "pump" },
                reading: {
                  quantity: "rotationalSpeed",
                  value: 2817,
                  status: "active",
                },
              },
            ],
          },
          psuB,
        ],
      }),
    );

    const channels = en.pages.performance.externalSensorDevices.channels;
    const cooler = device("NZXT Kraken X42–X72");
    expect(row(cooler, channels.coolant)).toHaveTextContent(
      en.shared.notAvailable,
    );
    expect(row(cooler, channels.fan).lastChild).toHaveTextContent(
      new RegExp(`^${en.shared.notAvailable}$`),
    );
    expect(within(cooler).queryByText(/Invalid/)).toBeNull();

    const psu = device("Corsair HX750i");
    // Values arrive in the collection's unit; the panel only labels them.
    expect(row(psu, channels.psuVrm)).toHaveTextContent("45.3 °F");
    const plus3V3 = within(psu).getByRole("rowheader", { name: "+3.3 V" })
      .parentElement as HTMLElement;
    expect(
      within(plus3V3)
        .getAllByRole("cell")
        .map((cell) => cell.textContent),
    ).toEqual(["3.31", "1.25", en.shared.notAvailable]);
  });

  it("shows the typed reason of an unavailable device", async () => {
    await renderWith(
      collection({
        devices: [
          {
            ...psuA,
            availability: { status: "unavailable", reason: "notResponding" },
            channels: [],
          },
        ],
      }),
    );

    const group = device("Corsair HX750i");
    expect(
      within(group).getByText(
        en.pages.performance.externalSensorDevices.unavailable.notResponding,
      ),
    ).toBeVisible();
    expect(within(group).queryByRole("table")).toBeNull();
  });
});
