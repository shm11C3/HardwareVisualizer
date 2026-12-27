import { useTranslation } from "react-i18next";
import { LoadFailure } from "@/components/LoadFailure";
import { Skeleton } from "@/components/ui/skeleton";
import { useExternalSensorDevices } from "@/features/hardware/performance/hooks/useExternalSensorDevices";
import type {
  ExternalSensorChannel_Serialize as ExternalSensorChannel,
  ExternalSensorChannelRole,
  ExternalSensorDevice_Serialize as ExternalSensorDevice,
  ExternalSensorReading_Serialize as ExternalSensorReading,
  Rail,
  TemperatureUnit,
} from "@/rspc/bindings";

type ScalarRole = Exclude<ExternalSensorChannelRole["kind"], "railOutput">;
type RailQuantity = Extract<
  ExternalSensorReading["quantity"],
  "voltage" | "current" | "power"
>;

/**
 * Display order of the single-value rows. One list serves every kind: a
 * cooler offers coolant, fan and pump, a PSU the rest, and a row appears only
 * for a channel the device offers.
 */
const SCALAR_ROLES: readonly ScalarRole[] = [
  "coolant",
  "psuVrm",
  "psuCase",
  "fan",
  "pump",
  "acInput",
  "totalOutput",
];

const RAILS: readonly { rail: Rail; label: string }[] = [
  { rail: "plus12V", label: "+12 V" },
  { rail: "plus5V", label: "+5 V" },
  { rail: "plus3V3", label: "+3.3 V" },
];

const RAIL_COLUMNS: readonly { quantity: RailQuantity; unit: string }[] = [
  { quantity: "voltage", unit: "V" },
  { quantity: "current", unit: "A" },
  { quantity: "power", unit: "W" },
];

const FRACTION_DIGITS: Record<
  Exclude<ExternalSensorReading["quantity"], "rotationalSpeed">,
  number
> = {
  temperature: 1,
  voltage: 2,
  current: 2,
  power: 1,
};

/**
 * Device titles for this list only. Two devices with the same display name
 * (two identical PSUs) get `#1`, `#2` in key order. The ordinal may shift
 * after a hot plug, which is fine because nothing refers to it later.
 */
const deviceTitles = (devices: readonly ExternalSensorDevice[]) => {
  const keysByName = new Map<string, string[]>();
  for (const { displayName, key } of devices) {
    keysByName.set(displayName, [...(keysByName.get(displayName) ?? []), key]);
  }

  return new Map(
    devices.map(({ displayName, key }) => {
      const keys = keysByName.get(displayName) ?? [];
      if (keys.length < 2) {
        return [key, displayName];
      }
      const ordinal = [...keys].sort().indexOf(key) + 1;
      return [key, `${displayName} #${ordinal}`];
    }),
  );
};

const ReadingValue = ({
  reading,
  temperatureUnit,
}: {
  reading: ExternalSensorReading | undefined;
  temperatureUnit: TemperatureUnit;
}) => {
  const { t } = useTranslation();
  const notAvailable = t("shared.notAvailable");

  // An absent channel inside a rail row and an unavailable one both read
  // N/A: never a blank cell or an invented zero.
  if (reading == null || reading.value == null) {
    return notAvailable;
  }

  if (reading.quantity === "rotationalSpeed") {
    // A null status only comes with a null value; it is unavailable, not
    // an Invalid Fan Reading.
    if (reading.status == null) {
      return notAvailable;
    }
    return `${reading.value} RPM (${t(
      `pages.dashboard.motherboardSensors.status.${reading.status}`,
    )})`;
  }

  const value = reading.value.toFixed(FRACTION_DIGITS[reading.quantity]);
  switch (reading.quantity) {
    case "temperature":
      return `${value} °${temperatureUnit}`;
    case "voltage":
      return `${value} V`;
    case "current":
      return `${value} A`;
    case "power":
      return `${value} W`;
  }
};

const railReading = (
  channels: readonly ExternalSensorChannel[],
  rail: Rail,
  quantity: RailQuantity,
) =>
  channels.find(
    ({ role, reading }) =>
      role.kind === "railOutput" &&
      role.rail === rail &&
      reading.quantity === quantity,
  )?.reading;

const RailTable = ({ channels }: { channels: ExternalSensorChannel[] }) => {
  const { t } = useTranslation();
  const rails = RAILS.filter(({ rail }) =>
    channels.some(
      ({ role }) => role.kind === "railOutput" && role.rail === rail,
    ),
  );

  if (rails.length === 0) {
    return null;
  }

  return (
    // Capped so the three columns stay next to their rail on a wide panel.
    <table className="w-full max-w-md text-sm">
      <thead>
        <tr className="border-b border-border/60 text-xs text-muted-foreground">
          <th scope="col" className="py-1.5 text-left font-normal">
            {t("pages.performance.externalSensorDevices.rails.rail")}
          </th>
          {RAIL_COLUMNS.map(({ quantity, unit }) => (
            <th
              key={quantity}
              scope="col"
              className="py-1.5 text-right font-normal"
            >
              <abbr
                title={t(
                  `pages.performance.externalSensorDevices.rails.${quantity}`,
                )}
                className="no-underline"
              >
                {unit}
              </abbr>
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {rails.map(({ rail, label }) => (
          <tr key={rail} className="border-b border-border/60">
            <th
              scope="row"
              className="py-1.5 text-left font-normal text-muted-foreground"
            >
              {label}
            </th>
            {RAIL_COLUMNS.map(({ quantity }) => {
              const reading = railReading(channels, rail, quantity);
              return (
                <td
                  key={quantity}
                  className="py-1.5 text-right font-mono tabular-nums"
                >
                  {reading?.value == null
                    ? t("shared.notAvailable")
                    : reading.value.toFixed(FRACTION_DIGITS[quantity])}
                </td>
              );
            })}
          </tr>
        ))}
      </tbody>
    </table>
  );
};

const DeviceGroup = ({
  device,
  title,
  temperatureUnit,
}: {
  device: ExternalSensorDevice;
  title: string;
  temperatureUnit: TemperatureUnit;
}) => {
  const { t } = useTranslation();
  const rows = SCALAR_ROLES.flatMap((role) => {
    const channel = device.channels.find(
      (candidate) => candidate.role.kind === role,
    );
    return channel ? [{ role, reading: channel.reading }] : [];
  });

  return (
    <section
      aria-label={title}
      className="space-y-2"
      data-testid="external-sensor-device"
    >
      <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
        <h4 className="text-sm font-semibold">{title}</h4>
        <span className="inline-block rounded-sm bg-muted/80 px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground">
          {device.source}
        </span>
      </div>
      {device.availability.status === "unavailable" && (
        <p className="text-sm text-muted-foreground">
          {t(
            `pages.performance.externalSensorDevices.unavailable.${device.availability.reason}`,
          )}
        </p>
      )}
      {rows.length > 0 && (
        // Same width-driven reflow as the Motherboard Sensors panel.
        <div className="grid grid-cols-[repeat(auto-fill,minmax(13rem,1fr))] gap-x-8 gap-y-1">
          {rows.map(({ role, reading }) => (
            <div
              key={role}
              className="flex items-baseline justify-between gap-4 border-b border-border/60 py-1.5 text-sm"
            >
              <span className="text-muted-foreground">
                {t(`pages.performance.externalSensorDevices.channels.${role}`)}
              </span>
              <span className="text-right font-mono whitespace-nowrap tabular-nums">
                <ReadingValue
                  reading={reading}
                  temperatureUnit={temperatureUnit}
                />
              </span>
            </div>
          ))}
        </div>
      )}
      <RailTable channels={device.channels} />
    </section>
  );
};

const PanelMessage = ({ children }: { children: string }) => (
  <p className="px-4 pb-4 text-sm text-muted-foreground">{children}</p>
);

/**
 * Live readings of USB cooling and power devices, one group per device. The
 * readings are not motherboard sensors and not Power Draw, and nothing here
 * is persisted: the device key is only a React key.
 */
export const ExternalSensorDevicesPanel = ({
  visible,
}: {
  visible: boolean;
}) => {
  const { t } = useTranslation();
  const { collection, hasError, retry } = useExternalSensorDevices(visible);

  if (hasError || collection?.enumeration === "failed") {
    return (
      <div className="px-4 pb-4">
        <LoadFailure message={t("shared.loadFailed")} onRetry={retry} />
      </div>
    );
  }

  if (collection == null) {
    return (
      <div className="px-4 pb-4">
        <Skeleton
          className="h-16 w-full rounded-md"
          data-testid="external-sensor-devices-loading"
        />
      </div>
    );
  }

  if (collection.platformSupport === "unsupported") {
    return (
      <PanelMessage>
        {t("pages.performance.externalSensorDevices.unsupported")}
      </PanelMessage>
    );
  }

  const partial = collection.enumeration === "partial";
  // A partial read cannot claim that nothing is connected.
  if (collection.devices.length === 0 && !partial) {
    return (
      <PanelMessage>
        {t("pages.performance.externalSensorDevices.noDevices")}
      </PanelMessage>
    );
  }

  const titles = deviceTitles(collection.devices);

  return (
    <div className="space-y-5 p-4 pt-2">
      {partial && (
        <p className="text-xs text-muted-foreground">
          {t("pages.performance.externalSensorDevices.partial")}
        </p>
      )}
      {collection.devices.map((device) => (
        <DeviceGroup
          key={device.key}
          device={device}
          title={titles.get(device.key) ?? device.displayName}
          temperatureUnit={collection.temperatureUnit}
        />
      ))}
    </div>
  );
};
