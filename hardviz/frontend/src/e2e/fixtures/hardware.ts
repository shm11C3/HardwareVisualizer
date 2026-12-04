import type {
  ExternalSensorChannel,
  ExternalSensorDevice,
  ExternalSensorDeviceCollection,
  HardwareMonitorUpdate,
  ProcessInfo_Serialize,
  StorageHealthDeviceHistory,
  StorageHealthRecord,
  StorageInfo,
  SysInfo,
} from "@/rspc/bindings";

/**
 * The inventory id and the live sampling id are deliberately different, as
 * they are on every real platform: Windows NVIDIA pairs `<nvapi id>` with
 * `nvapi:<id>`, macOS pairs `0x<registry_id>` with `iokit:<name>`, Linux
 * pairs `card<n>` with the PCI BDF. A fixture that used one id for both would
 * let id-based joins across the two sources pass here and fail on hardware.
 * The name is what the two sources actually share.
 *
 * Two GPUs are provided so the adapter selector renders and can be driven via
 * accessible selectors.
 */
export const GPU_FIXTURES = [
  {
    id: "e2e-gpu-inventory-0",
    liveId: "e2e-gpu-0",
    name: "HV Fixture GPU 8GB",
  },
  { id: "e2e-gpu-inventory-1", liveId: "e2e-gpu-1", name: "HV Fixture iGPU" },
] as const;

export const sysInfoFixture: SysInfo = {
  cpu: {
    name: "HV Fixture CPU 8-Core",
    vendor: "FixtureVendor",
    coreCount: 8,
    clock: 3600,
    clockUnit: "MHz",
    cpuName: "HV Fixture CPU 8-Core",
  },
  memory: {
    size: "32 GB",
    clock: 4800,
    clockUnit: "MHz",
    memoryCount: 2,
    totalSlots: 4,
    memoryType: "DDR5",
    isDetailed: false,
  },
  gpus: [
    {
      id: GPU_FIXTURES[0].id,
      name: GPU_FIXTURES[0].name,
      vendorName: "FixtureVendor",
      clock: 2100,
      memorySize: "8 GB",
      memorySizeDedicated: "8 GB",
      coreCount: null,
    },
    {
      id: GPU_FIXTURES[1].id,
      name: GPU_FIXTURES[1].name,
      vendorName: "FixtureVendor",
      clock: 1500,
      memorySize: "2 GB",
      memorySizeDedicated: "2 GB",
      coreCount: null,
    },
  ],
  storage: [
    {
      name: "Fixture SSD",
      size: 953,
      sizeUnit: "GB",
      free: 512,
      freeUnit: "GB",
      storageType: "ssd",
      fileSystem: "NTFS",
    },
    {
      name: "Fixture HDD",
      size: 3,
      sizeUnit: "GB",
      free: 1,
      freeUnit: "GB",
      storageType: "hdd",
      fileSystem: "NTFS",
    },
  ],
  motherboard: {
    manufacturer: "FixtureVendor",
    product: "HV Fixture Board",
    version: "1.0",
    serialNumber: "E2E-0000",
    biosVendor: "FixtureVendor",
    biosVersion: "1.0.0",
    biosReleaseDate: "2024-01-01",
  },
};

export const processListFixture: ProcessInfo_Serialize[] = [
  {
    pid: 100,
    name: "hv-fixture-app",
    cpuUsage: "12.5",
    memoryUsage: "256",
    gpuUsage: "30.2",
  },
  {
    pid: 200,
    name: "fixture-browser",
    cpuUsage: "8.1",
    memoryUsage: "1228.8",
    gpuUsage: null,
  },
  {
    pid: 300,
    name: "fixture-editor",
    cpuUsage: "4.4",
    memoryUsage: "512",
    gpuUsage: null,
  },
  {
    pid: 400,
    name: "fixture-daemon",
    cpuUsage: "1.2",
    memoryUsage: "64",
    gpuUsage: "0",
  },
  {
    pid: 500,
    name: "fixture-shell",
    cpuUsage: "0.3",
    memoryUsage: "32",
    gpuUsage: null,
  },
];

export const buildStorageInfoFixture = (count: number): StorageInfo[] =>
  Array.from({ length: Math.max(0, count) }, (_, index) => {
    if (index === 0) {
      return {
        name: "Fixture SSD",
        size: 953,
        sizeUnit: "GB",
        free: 512,
        freeUnit: "GB",
        storageType: "ssd",
        fileSystem: "NTFS",
      };
    }

    if (index === 1) {
      return {
        name: "Fixture HDD",
        size: 3,
        sizeUnit: "GB",
        free: 1,
        freeUnit: "GB",
        storageType: "hdd",
        fileSystem: "NTFS",
      };
    }

    const size = index % 4 === 0 ? 4 : 1;
    const storageType = index % 5 === 0 ? "hdd" : "ssd";

    return {
      name: `Fixture ${storageType.toUpperCase()} ${index + 1}`,
      size,
      sizeUnit: "GB",
      free: Math.max(1, size - 1),
      freeUnit: "GB",
      storageType,
      fileSystem: index % 3 === 0 ? "exFAT" : "NTFS",
    };
  });

export const buildStorageHealthFixture = (
  count: number,
  options: {
    collectedAt?: string;
    date?: string;
  } = {},
): StorageHealthRecord[] =>
  Array.from({ length: Math.max(0, count) }, (_, index) => {
    const date = options.date ?? "2026-01-01";
    const isCritical = index > 0 && index % 7 === 0;
    const isWarning = !isCritical && index > 0 && index % 3 === 0;
    const healthStatus = isCritical
      ? "critical"
      : isWarning
        ? "warning"
        : "good";
    const displayName =
      index === 0
        ? "Fixture SSD"
        : index === 1
          ? "Fixture HDD"
          : `Fixture ${index % 5 === 0 ? "HDD" : "SSD"} ${index + 1}`;
    const temperatureCelsius = 36 + ((index * 3) % 29);
    const percentageUsed = Math.min(99, 3 + index * 4);
    const warningReasons = isCritical
      ? [
          `Fixture disk ${index + 1} has critical media errors`,
          `Temperature reached ${temperatureCelsius} C`,
        ]
      : isWarning
        ? [`Fixture disk ${index + 1} is above the warning threshold`]
        : [];

    return {
      deviceId: `e2e-disk-${index}`,
      displayName,
      model:
        index === 0
          ? "FIXTURE-SSD-1TB"
          : `FIXTURE-${index % 5 === 0 ? "HDD" : "SSD"}-${String(index + 1).padStart(2, "0")}`,
      protocol: index % 5 === 0 ? "SATA" : "NVMe",
      capacityBytes: (index % 4 === 0 ? 4 : 1) * 1_024_000_000_000,
      date,
      healthStatus,
      warningLevel: healthStatus === "good" ? "none" : healthStatus,
      temperatureCelsius,
      powerOnHours: 1234 + index * 911,
      percentageUsed,
      availableSparePercent: Math.max(1, 100 - index * 3),
      reallocatedSectorCount: isCritical ? 12 + index : null,
      currentPendingSectorCount: isWarning || isCritical ? index : null,
      offlineUncorrectableCount: isCritical ? 2 : null,
      mediaErrors: isCritical ? 5 + index : 0,
      errorLogEntries: isWarning || isCritical ? index * 2 : 0,
      unsafeShutdownCount: 2 + index,
      hostWritesBytes: null,
      warningReasons,
      collectedAt: options.collectedAt ?? `${date}T00:00:00Z`,
    };
  });

export const storageHealthFixture: StorageHealthRecord[] =
  buildStorageHealthFixture(1);

/**
 * Build a deterministic series of `hardware-monitor-update` payloads.
 * Values follow fixed sine waves so charts always render the same shape.
 */
export const buildHardwareUpdateSeries = (
  length: number,
): HardwareMonitorUpdate[] =>
  Array.from({ length }, (_, i) => ({
    cpuUsage: round1(45 + 25 * Math.sin(i / 4)),
    memoryUsage: round1(62 + 6 * Math.sin(i / 6 + 1)),
    gpus: [
      {
        gpuId: GPU_FIXTURES[0].liveId,
        gpuName: GPU_FIXTURES[0].name,
        gpuUsage: round1(55 + 35 * Math.sin(i / 3 + 2)),
        gpuTemperature: round1(58 + 6 * Math.sin(i / 5)),
        gpuSource: "fixture",
        gpuDedicatedMemoryUsageKb: 4_194_304,
        gpuCoolerLevel: 42,
      },
      {
        gpuId: GPU_FIXTURES[1].liveId,
        gpuName: GPU_FIXTURES[1].name,
        gpuUsage: round1(20 + 10 * Math.sin(i / 4 + 1)),
        gpuTemperature: round1(45 + 4 * Math.sin(i / 5 + 1)),
        gpuSource: "fixture",
        gpuDedicatedMemoryUsageKb: 1_048_576,
        gpuCoolerLevel: 30,
      },
    ],
    processorsUsage: Array.from({ length: 8 }, (_, core) =>
      round1(40 + 30 * Math.sin(i / 4 + core)),
    ),
    cpuPowerWatts: round1(12 + 3 * Math.sin(i / 5)),
    gpuPowerWatts: round1(4 + 2 * Math.sin(i / 4)),
    anePowerWatts: 0.5,
    packagePowerWatts: round1(16.5 + 3 * Math.sin(i / 5) + 2 * Math.sin(i / 4)),
    cpuPowerSupport: "supported",
    cpuTemperature: Math.round(50 + 8 * Math.sin(i / 5)),
    sensorTemperatures: [
      { name: "CPUZ", value: Math.round(50 + 8 * Math.sin(i / 5)) },
      { name: "TZ01", value: Math.round(42 + 5 * Math.sin(i / 6)) },
    ],
    motherboardTemperatures: [
      {
        name: "SYSTIN",
        value: Math.round(38 + 4 * Math.sin(i / 6)),
        source: "NCT6799D / Super I/O",
      },
      {
        name: "CPUTIN",
        value: Math.round(48 + 8 * Math.sin(i / 5)),
        source: "NCT6799D / Super I/O",
      },
      {
        name: "AUXTIN0",
        value: Math.round(35 + 3 * Math.sin(i / 7)),
        source: "NCT6799D / Super I/O",
      },
    ],
    motherboardFanSpeeds: [
      {
        name: "Fan 1",
        rpm: Math.round(1200 + 120 * Math.sin(i / 4)),
        status: "active",
        source: "NCT6799D / Super I/O",
      },
      {
        name: "Fan 2",
        rpm: 0,
        status: "inactive",
        source: "NCT6799D / Super I/O",
      },
    ],
    motherboardFanSupport: "supported",
    externalComponentGuidanceCandidates: [],
  }));

const round1 = (value: number) => Math.round(value * 10) / 10;

const corsairPsuChannels = (
  values: Readonly<{ fanRpm: number; plus3V3Watts: number | null }>,
): ExternalSensorChannel[] => [
  {
    role: { kind: "psuVrm" },
    reading: { quantity: "temperature", value: 45.25 },
  },
  {
    role: { kind: "psuCase" },
    reading: { quantity: "temperature", value: 38.5 },
  },
  {
    role: { kind: "fan" },
    reading: {
      quantity: "rotationalSpeed",
      value: values.fanRpm,
      status: values.fanRpm === 0 ? "inactive" : "active",
    },
  },
  { role: { kind: "acInput" }, reading: { quantity: "voltage", value: 230 } },
  {
    role: { kind: "totalOutput" },
    reading: { quantity: "power", value: 312.5 },
  },
  ...(
    [
      ["plus12V", 12.06, 24.5, 295.5],
      ["plus5V", 5.02, 2.5, 12.5],
      ["plus3V3", 3.31, 1.25, values.plus3V3Watts],
    ] as const
  ).flatMap(([rail, volts, amperes, watts]): ExternalSensorChannel[] => [
    {
      role: { kind: "railOutput", rail },
      reading: { quantity: "voltage", value: volts },
    },
    {
      role: { kind: "railOutput", rail },
      reading: { quantity: "current", value: amperes },
    },
    {
      role: { kind: "railOutput", rail },
      reading: { quantity: "power", value: watts },
    },
  ]),
];

const corsairPsu = (
  hidSuffix: string,
  values: Parameters<typeof corsairPsuChannels>[0],
): ExternalSensorDevice => ({
  key: `linux-hid:0003:1B1C:1C05.${hidSuffix}`,
  kind: "powerSupply",
  displayName: "Corsair HX750i",
  source: "corsairpsu / Linux hwmon",
  availability: { status: "available" },
  channels: corsairPsuChannels(values),
});

/**
 * One Kraken and two identical Corsair PSUs, ordered by kind then key as the
 * backend lists them. The PSUs share their identity and display name and
 * differ only in the HID sequence suffix of their session-local keys, as two
 * identical PSUs do on real hardware.
 */
export const externalSensorDevicesFixture: ExternalSensorDeviceCollection = {
  platformSupport: "supported",
  enumeration: "complete",
  temperatureUnit: "C",
  devices: [
    {
      key: "linux-hid:0003:1E71:170E.0003",
      kind: "cooler",
      displayName: "NZXT Kraken X42–X72",
      source: "kraken2 / Linux hwmon",
      availability: { status: "available" },
      channels: [
        {
          role: { kind: "coolant" },
          reading: { quantity: "temperature", value: 31.5 },
        },
        {
          role: { kind: "fan" },
          reading: {
            quantity: "rotationalSpeed",
            value: 1180,
            status: "active",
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
    corsairPsu("0007", { fanRpm: 0, plus3V3Watts: 4.25 }),
    corsairPsu("0008", { fanRpm: 640, plus3V3Watts: null }),
  ],
};

const historyDateKey = (date: Date) =>
  `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;

/** A deterministic value in [0, 1) for one device and day. */
const historyNoise = (seed: number, day: number) => {
  let x = Math.imul(seed ^ (day + 0x9e3779b9), 0x85ebca6b);
  x ^= x >>> 13;
  x = Math.imul(x, 0xc2b2ae35);
  x ^= x >>> 16;
  return (x >>> 0) / 2 ** 32;
};

const GB = 1_000_000_000;
const TB = 1_000 * GB;

/** How far back the fixture's devices have history, longer than any period. */
const HISTORY_SPAN_DAYS = 1_100;

/**
 * Days the PC stayed off: a week-long trip, a long weekend away and a few
 * scattered days. No device has a record on them.
 */
const pcWasOff = (daysAgo: number) =>
  (daysAgo >= 150 && daysAgo <= 158) ||
  (daysAgo >= 60 && daysAgo <= 62) ||
  historyNoise(7, daysAgo) < 0.03;

type HistoryDay = { daysAgo: number; weekend: boolean };

type HistoryDevice = {
  deviceId: string;
  displayName: string;
  protocol: string;
  /** Days before today the device was last recorded; 0 is active today. */
  lastDaysAgo: number;
  isActive: boolean;
  /** Whether the device was connected on a day the PC was on. */
  connected?: (day: HistoryDay) => boolean;
  /** Bytes the host wrote and hours powered on, on one recorded day. */
  usage: (day: HistoryDay) => { writtenBytes: number; hours: number };
  record: (
    day: HistoryDay,
    totals: { writtenBytes: number; powerOnHours: number },
  ) => Partial<StorageHealthRecord>;
};

/**
 * Storage Insight's history over `periodDays` days ending today, shaped like
 * a desktop PC's drives: an NVMe system drive written most on weekdays, with
 * an occasional large update, whose media errors rise into a warning; a SATA
 * SSD for games; an HDD that reports neither Storage Wear nor host writes;
 * and a USB SSD plugged in now and then for backups until it was retired.
 */
const historyDevices: HistoryDevice[] = [
  {
    deviceId: "e2e-history-nvme",
    displayName: "Fixture NVMe SSD 1TB",
    protocol: "NVMe",
    lastDaysAgo: 0,
    isActive: true,
    usage: ({ daysAgo, weekend }) => {
      const noise = historyNoise(1, daysAgo);
      const update = historyNoise(2, daysAgo) < 0.03 ? 90 + noise * 70 : 0;
      const usual = weekend ? 12 + noise * 18 : 28 + noise * 32;
      return {
        writtenBytes: Math.round((usual + update) * GB),
        hours: weekend ? 4 + Math.round(noise * 6) : 8 + Math.round(noise * 4),
      };
    },
    record: ({ daysAgo }, totals) => {
      const errors = daysAgo <= 16 ? 3 : daysAgo <= 18 ? 1 : 0;
      return {
        healthStatus: errors > 0 ? "warning" : "good",
        warningLevel: errors > 0 ? "warning" : "none",
        warningReasons: errors > 0 ? ["Media errors are present"] : [],
        // A 600 TBW drive: one percent of wear per 6 TB written.
        percentageUsed: Math.floor(totals.writtenBytes / (6 * TB)),
        hostWritesBytes: totals.writtenBytes,
        availableSparePercent: 100,
        temperatureCelsius: 36 + Math.round(historyNoise(3, daysAgo) * 8),
        powerOnHours: totals.powerOnHours,
        mediaErrors: errors,
        errorLogEntries: errors * 2,
        unsafeShutdownCount: daysAgo >= 230 ? 41 : daysAgo >= 95 ? 42 : 43,
      };
    },
  },
  {
    deviceId: "e2e-history-sata",
    displayName: "Fixture SATA SSD 2TB",
    protocol: "SATA",
    lastDaysAgo: 0,
    isActive: true,
    usage: ({ daysAgo }) => ({
      writtenBytes: 0,
      hours: 6 + Math.round(historyNoise(4, daysAgo) * 6),
    }),
    record: ({ daysAgo }, totals) => ({
      percentageUsed: daysAgo > 140 ? 3 : 4,
      temperatureCelsius: 32 + Math.round(historyNoise(5, daysAgo) * 6),
      powerOnHours: totals.powerOnHours,
      reallocatedSectorCount: 0,
      currentPendingSectorCount: 0,
      offlineUncorrectableCount: 0,
    }),
  },
  {
    deviceId: "e2e-history-hdd",
    displayName: "Fixture HDD 4TB",
    protocol: "SATA",
    lastDaysAgo: 0,
    isActive: true,
    usage: ({ daysAgo }) => ({
      writtenBytes: 0,
      hours: 6 + Math.round(historyNoise(6, daysAgo) * 6),
    }),
    record: ({ daysAgo }, totals) => ({
      healthStatus: "unknown",
      warningLevel: "unknown",
      temperatureCelsius: 35 + Math.round(historyNoise(8, daysAgo) * 5),
      powerOnHours: totals.powerOnHours,
      reallocatedSectorCount: 0,
      currentPendingSectorCount: 0,
    }),
  },
  {
    deviceId: "e2e-history-usb",
    displayName: "Fixture USB SSD 500GB",
    protocol: "USB",
    lastDaysAgo: 120,
    isActive: false,
    connected: ({ daysAgo, weekend }) =>
      weekend && historyNoise(9, daysAgo) < 0.4,
    usage: ({ daysAgo }) => ({
      writtenBytes: 0,
      hours: 1 + Math.round(historyNoise(10, daysAgo) * 2),
    }),
    record: ({ daysAgo }, totals) => ({
      percentageUsed: 2,
      temperatureCelsius: 30 + Math.round(historyNoise(11, daysAgo) * 4),
      powerOnHours: totals.powerOnHours,
    }),
  },
];

export const buildStorageHealthHistoryFixture = (
  periodDays: number,
  now: Date = new Date(),
): StorageHealthDeviceHistory[] =>
  historyDevices.flatMap((device) => {
    const records: StorageHealthRecord[] = [];
    const totals = { writtenBytes: 30 * TB, powerOnHours: 1_200 };
    for (
      let daysAgo = HISTORY_SPAN_DAYS - 1;
      daysAgo >= device.lastDaysAgo;
      daysAgo--
    ) {
      const day = new Date(now);
      day.setDate(day.getDate() - daysAgo);
      const historyDay = {
        daysAgo,
        weekend: day.getDay() === 0 || day.getDay() === 6,
      };
      if (pcWasOff(daysAgo)) continue;
      if (device.connected && !device.connected(historyDay)) continue;
      const usage = device.usage(historyDay);
      totals.writtenBytes += usage.writtenBytes;
      totals.powerOnHours += usage.hours;
      if (daysAgo >= periodDays) continue;
      const date = historyDateKey(day);
      records.push({
        ...buildStorageHealthFixture(1, { date })[0],
        deviceId: device.deviceId,
        displayName: device.displayName,
        protocol: device.protocol,
        healthStatus: "good",
        warningLevel: "none",
        warningReasons: [],
        percentageUsed: null,
        availableSparePercent: null,
        temperatureCelsius: null,
        powerOnHours: null,
        reallocatedSectorCount: null,
        currentPendingSectorCount: null,
        offlineUncorrectableCount: null,
        mediaErrors: null,
        errorLogEntries: null,
        unsafeShutdownCount: null,
        hostWritesBytes: null,
        ...device.record(historyDay, totals),
      });
    }
    if (records.length === 0) return [];
    return [
      {
        deviceId: device.deviceId,
        isActive: device.isActive,
        lastSeenAt: records[records.length - 1].collectedAt,
        records,
      },
    ];
  });
