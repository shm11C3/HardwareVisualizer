import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  buildArchiveSeries,
  buildProcessGpuStats,
  buildProcessIcons,
  buildProcessStats,
  buildWorkloadPeriods,
} from "@/e2e/fixtures/archive";
import {
  buildAmbientArchiveSeriesFixture,
  buildCoolingDailyTrendFixture,
  buildCoolingFanTrendFixture,
  buildFanArchiveSeriesFixture,
  coolingBandComparisonAmbientFixture,
  coolingBandComparisonEstablishingFixture,
  coolingBandComparisonFixture,
  coolingBaselineDeltaAmbientFixture,
  coolingBaselineDeltaEstablishingFixture,
  coolingBaselineDeltaFixture,
  coolingBaselineDeltaLargeRiseFixture,
  coolingBaselineDeltaMildRiseFixture,
  coolingBaselineDeltaNotComparableFixture,
  coolingCovariateComparisonAmbientOnlyFixture,
  coolingCovariateComparisonEstablishingFixture,
  coolingCovariateComparisonFixture,
  coolingCovariateComparisonNoAmbientFixture,
  coolingLoadTemperatureExplorerEstablishingFixture,
  coolingLoadTemperatureExplorerFixture,
} from "@/e2e/fixtures/cooling";
import {
  buildHardwareUpdateSeries,
  buildStorageHealthFixture,
  buildStorageHealthHistoryFixture,
  buildStorageInfoFixture,
  buildVolumeCapacityHistoryFixture,
  externalSensorDevicesFixture,
  GPU_FIXTURES,
  processListFixture,
  storageHealthFixture,
  sysInfoFixture,
} from "@/e2e/fixtures/hardware";
import {
  baselinePeriodsAnswer,
  createHardwareChangeMockState,
  deleteHardwareChange,
  type HardwareChangeAmbientScenario,
  type HardwareChangeMockState,
  type HardwareChangeScenario,
  hardwareChangeAmbientScenario,
  hardwareChangeComparisonsAnswer,
  hardwareChangeScenario,
  hardwareChangesAnswer,
  recordHardwareChange,
  updateHardwareChange,
} from "@/e2e/fixtures/hardwareChanges";
import { settingsFixture } from "@/e2e/fixtures/settings";
import { storeFixture } from "@/e2e/fixtures/store";
import type {
  ArchiveBucketTimestamp,
  CpuDetailTemperatures_Serialize as CpuDetailTemperatures,
  DatabaseConversionState,
  ExternalComponentGuidanceCandidate_Serialize as ExternalComponentGuidanceCandidate,
  HardwareChange_Serialize as HardwareChange,
  HardwareMonitorUpdate_Serialize as HardwareMonitorUpdate,
  MemoryDetails,
  ProductAnalyticsClientSettings,
  ProductAnalyticsDecision,
  ProductEvent,
} from "@/rspc/bindings";

declare global {
  interface Window {
    __E2E__?: {
      /** Emit a single `hardware-monitor-update` event (fixture payload by default). */
      emitHardwareUpdate: (payload?: HardwareMonitorUpdate) => Promise<void>;
      /** Emit a deterministic series of updates so charts build up history. */
      emitHardwareUpdateSeries: (count?: number) => Promise<void>;
      /** Number of mocked IPC invocations observed for a command. */
      getInvokeCount: (command: string) => number;
      /** Payloads of every mocked `record_product_event` call, in order. */
      getProductEvents: () => ProductEvent[];
      setGuidanceCandidates: (
        candidates: ExternalComponentGuidanceCandidate[],
      ) => void;
      requestFirstClose: () => void;
      /**
       * Start a deterministic event stream through the mocked Tauri event IPC.
       * Used by long-running frontend memory tests.
       */
      startHardwareUpdateStream: (options?: {
        intervalMs?: number;
      }) => Promise<void>;
      stopHardwareUpdateStream: () => Promise<{ emittedCount: number }>;
      /**
       * Deterministically finish the #2136 database conversion mock: sets
       * `get_database_conversion_state`'s answer to `nativeAuthoritative`
       * immediately, regardless of scenario. Explicit rather than a timer
       * so a test that needs the whole Convert-now -> converting ->
       * completed flow controls exactly when the transition happens,
       * instead of racing it against however many
       * `useDatabaseConversion` instances happen to be polling this same
       * mock at once (the Settings section's and the always-mounted
       * app-root prompt dialog's) and however long page navigation itself
       * takes under load - both of which a fixed wall-clock deadline
       * proved flaky against under parallel test execution.
       */
      completeDatabaseConversion: () => Promise<void>;
      /** End the running mocked conversion in a retryable failure. */
      failDatabaseConversion: () => Promise<void>;
      /** Start or stop `?archiveReadFailure=1` at runtime (see its docs). */
      setArchiveReadFailure: (failing: boolean) => void;
      /** Start or stop `?settingsWriteFailure=1` at runtime (see its docs). */
      setSettingsWriteFailure: (failing: boolean) => void;
    };
  }
}

type InvokeHandler = (args?: unknown) => unknown;

/** Survives closing the page like the real settings file, so a test can tell a saved
 * dismissal from a session-only hide. */
const NSIS_MIGRATION_NOTICE_DISMISSED_KEY = "e2e:nsisMigrationNoticeDismissed";
/** Same, for Elevated Startup Mode under `?elevation=unprotected`. */
const ELEVATED_STARTUP_MODE_KEY = "e2e:elevatedStartupMode";
type EventListenArgs = { event: string; handler: number };
type EventEmitArgs = { event: string; payload?: unknown };
type EventUnlistenArgs = { event: string; eventId?: number; id?: number };
type FixtureOverrides = {
  storageDeviceCount: number | null;
  /** `?hardwareChanges=recorded` seeds three Hardware Changes (#2543) so the
   * timeline markers and the edit dialog can be captured;
   * `?hardwareChanges=adjacent` seeds records on adjacent days, whose labels
   * would overlap if placed side by side (#2969). */
  hardwareChangeScenario: HardwareChangeScenario;
  /** `?hardwareChangeAmbient=sameSource|sourceDiffers` gives the mocked
   * before/after comparisons that ambient reading; none by default. */
  hardwareChangeAmbient: HardwareChangeAmbientScenario;
  showNavigationNotice: boolean;
  processElevated: boolean;
  motherboardChipUnrecognized: boolean;
  sensorServiceMissing: boolean;
  firstClose: boolean;
  settingsReadFailure: boolean;
  /** `?elevation=unprotected` reports an install outside Program Files with
   * Elevated Startup Mode saved as on, so the refused-elevation UI (#2216)
   * can be captured. */
  elevationUnprotected: boolean;
  /** `?nsisMigrationNotice=1` reports the NSIS bundle and an undismissed
   * migration notice so the notice can be captured. */
  nsisMigrationNotice: boolean;
  classicNavigation: boolean;
  /** A synthetic mixed-availability result for the core temperature panel. */
  cpuCoreTemperatures: string | null;
  cpuCcdTemperatures: boolean;
  dimmTemperature: string | null;
  /** `?platform=linux` reports Linux from `platform()` instead of Windows. */
  linuxPlatform: boolean;
  /** Seeds `store.json`'s `display` so upgrade paths can be exercised. */
  storedDisplayTarget: string | null;
  /** `?legacyPerformanceLayout=1` seeds the pre-#2293 default Performance
   * layout (Per-core and Motherboard sensors hidden) and no discovered-panel
   * key, simulating an upgraded install. */
  legacyPerformanceLayout: boolean;
  /** `?coolingBaseline=establishing` switches the Cooling tab's idle-baseline
   * fixtures (`get_cooling_baseline_delta`/`get_cooling_band_comparison`)
   * from "established" to "establishing" so both empty states are
   * reachable from a URL. */
  coolingBaselineEstablishing: boolean;
  /** `?coolingObservation=notComparable|sustainedMildRise|sustainedLargeRise`
   * swaps `get_cooling_baseline_delta`'s established-baseline fixture to
   * exercise the other `CoolingDeltaObservation` states from a URL. Ignored
   * when `coolingBaselineEstablishing` is set; unset/unrecognized falls
   * back to the default `withinRange` fixture. */
  coolingObservationOverride: CoolingObservationOverride;
  /** `?coolingPower=none` empties every CPU-power source the Cooling tab
   * reads (the archive `cpuPower` series and the daily trend's `power`),
   * simulating a machine whose platform publishes no CPU package power.
   * The timeline then draws no power lane and the sensor-status note reports
   * the explicit hardware-support state. */
  coolingPowerUnsupported: boolean;
  /** Power readings are omitted from history for unsupported and uncollected fixtures. */
  coolingPowerMissing: boolean;
  /** `?coolingFan=none` empties every fan source the Cooling tab reads
   * (the archived fan series and the daily fan trend), simulating a machine
   * with no readable fan. The timeline then draws no fan lane and the
   * sensor-status note reports the explicit hardware-support state. */
  coolingFanUnsupported: boolean;
  /** Fan readings are omitted from history for unsupported and uncollected fixtures. */
  coolingFanMissing: boolean;
  /** `?coolingAmbient=present` gives the Cooling tab a machine with an
   * environmental sensor: the ambient archive answers with a real series,
   * and both baseline-delta and band-comparison fixtures carry their
   * ambient-adjusted reading. `?coolingAmbient=only` additionally empties
   * every hardware archive source, simulating a window where only the
   * room was measured - the two archives are written independently, so
   * the timeline must degrade rather than report an empty period.
   * Unset is the default everywhere else, which is exactly the machine
   * that must render as it did before #2046. */
  coolingAmbientOverride: CoolingAmbientOverride;
  /** `?databaseConversion=sqliteAuthoritative|converting|actionRequired|notSupported`
   * selects the #2136 native database conversion lifecycle state the
   * Settings screen's `DatabaseConversionSettings` section (and the
   * app-root prompt dialog) starts from; until it completes, native-only
   * reads (Process Insight GPU usage) answer `needsNativeDatabase`. Unset
   * (the default, matching a production build with the `duckdb-archive`
   * feature off) reports `notSupported`, which hides both entirely, while
   * native-only reads still answer with data; the explicit `notSupported`
   * scenario is that feature-off build including its native-only answer,
   * `needsNativeDatabase`. Reaching
   * `nativeAuthoritative` from any of these is driven explicitly by
   * `window.__E2E__.completeDatabaseConversion()` (see below), not by a
   * timer - see that helper's own documentation for why. */
  databaseConversionScenario: DatabaseConversionScenario;
  /** `?sqliteRecoveryCopy=present|refused` reports a retired SQLite copy.
   * `refused` makes its removal fail. */
  sqliteRecoveryCopy: string | null;
  /** `?insightsRecording=disabled` flips the mocked `get_settings`
   * response's `hardwareArchive.enabled` to `false`, so a test can show the
   * #2136 conversion is required with recording off too.
   * Unset (the default) matches the fixture's own `enabled: true`. */
  insightsRecordingDisabled: boolean;
  /** `?archiveReadFailure=1` makes every Insights read command listed in
   * `ARCHIVE_READ_COMMANDS` reject, so a capture or test can render each
   * panel's failure state ("Failure Reporting" in the frontend architecture
   * doc). It is mutable at runtime: `window.__E2E__.setArchiveReadFailure`
   * clears it so the retry path can be exercised against the same page. */
  archiveReadFailure: boolean;
  /** `?settingsWriteFailure=1` makes the Application Preference writes listed
   * in `SETTINGS_WRITE_FAILURE_COMMANDS` reject, so a capture or test can
   * render the inline failure line under a settings row. Mutable at runtime
   * through `window.__E2E__.setSettingsWriteFailure`. */
  settingsWriteFailure: boolean;
  /** `?productAnalytics=undecided` starts the mocked Analytics Consent as
   * `undecided` so the startup consent dialog can be exercised. Unset, the
   * fixture is `declined`, so no other spec meets the dialog. */
  productAnalyticsUndecided: boolean;
};
type CoolingAmbientOverride = "present" | "only" | null;
/** See `FixtureOverrides.databaseConversionScenario`. `"converting"` and
 * `"actionRequired"` are fixed states, unless and until a test calls
 * `window.__E2E__.completeDatabaseConversion()`. `"sqliteAuthoritative"`
 * and `"actionRequired"` progress to `converting` once
 * `start_database_conversion` is invoked, matching a Convert or Retry click.
 * `"actionRequired"` is also how a test reaches the app on SQLite: the
 * required conversion dialog covers it in `"sqliteAuthoritative"`. */
type DatabaseConversionScenario =
  | "notSupported"
  | "sqliteAuthoritative"
  | "converting"
  | "actionRequired"
  | null;
type CoolingObservationOverride =
  "notComparable" | "sustainedMildRise" | "sustainedLargeRise" | null;
type TauriInternalsWindow = Window & {
  __TAURI_INTERNALS__?: {
    runCallback?: (id: number, data: unknown) => void;
  };
};

const applySensorSupportOverrides = (
  payload: HardwareMonitorUpdate,
  overrides: FixtureOverrides,
): HardwareMonitorUpdate => ({
  ...payload,
  cpuPowerSupport: overrides.coolingPowerUnsupported
    ? "unsupported"
    : payload.cpuPowerSupport,
  motherboardFanSupport: overrides.coolingFanUnsupported
    ? "unsupported"
    : payload.motherboardFanSupport,
});

/** Writes that `?settingsWriteFailure=1` rejects. One row is enough to prove
 * the user-action tier; every other `set_*` keeps succeeding. */
const SETTINGS_WRITE_FAILURE_COMMANDS: ReadonlySet<string> = new Set([
  "set_text_selectable",
]);

/** Reads that `?archiveReadFailure=1` rejects. Operation commands and the
 * live hardware stream stay healthy: the point is a failed panel read on an
 * otherwise working app. */
const ARCHIVE_READ_COMMANDS: ReadonlySet<string> = new Set([
  "get_data_archive_series",
  "get_gpu_archive_names",
  "get_gpu_archive_series",
  "get_fan_archive_series",
  "get_ambient_archive_series",
  "get_process_stats",
  "get_process_gpu_stats",
  "get_process_stats_in_period",
  "get_workload_periods",
  "get_process_icons",
  "get_cooling_trend",
  "get_cooling_fan_trend",
  "get_cooling_band_comparison",
  "get_cooling_covariate_comparison",
  "get_cooling_load_temperature_explorer",
  "get_cooling_baseline_delta",
  "get_cooling_baseline_periods",
  "get_volume_capacity_history",
  "get_hardware_changes",
]);

const STORE_RID = 1;
const MAX_STORAGE_DEVICE_STUB_COUNT = 32;

const storeKey = (args?: unknown) => (args as { key: string }).key;

const readFixtureOverrides = (): FixtureOverrides => {
  const rawStorageDeviceCount = new URLSearchParams(window.location.search).get(
    "storageDevices",
  );
  const parsedStorageDeviceCount =
    rawStorageDeviceCount == null
      ? Number.NaN
      : Number.parseInt(rawStorageDeviceCount, 10);

  return {
    hardwareChangeScenario: hardwareChangeScenario(
      new URLSearchParams(window.location.search).get("hardwareChanges"),
    ),
    hardwareChangeAmbient: hardwareChangeAmbientScenario(
      new URLSearchParams(window.location.search).get("hardwareChangeAmbient"),
    ),
    storageDeviceCount: Number.isFinite(parsedStorageDeviceCount)
      ? Math.max(
          0,
          Math.min(MAX_STORAGE_DEVICE_STUB_COUNT, parsedStorageDeviceCount),
        )
      : null,
    showNavigationNotice:
      new URLSearchParams(window.location.search).get(
        "showNavigationNotice",
      ) === "1",
    processElevated:
      new URLSearchParams(window.location.search).get("processElevated") ===
      "1",
    motherboardChipUnrecognized:
      new URLSearchParams(window.location.search).get("motherboardChip") ===
      "unrecognized",
    sensorServiceMissing:
      new URLSearchParams(window.location.search).get("sensorService") ===
      "missing",
    firstClose:
      new URLSearchParams(window.location.search).get("firstClose") === "1",
    productAnalyticsUndecided:
      new URLSearchParams(window.location.search).get("productAnalytics") ===
      "undecided",
    settingsReadFailure:
      new URLSearchParams(window.location.search).get("settingsReadFailure") ===
      "1",
    elevationUnprotected:
      new URLSearchParams(window.location.search).get("elevation") ===
      "unprotected",
    nsisMigrationNotice:
      new URLSearchParams(window.location.search).get("nsisMigrationNotice") ===
      "1",
    classicNavigation:
      new URLSearchParams(window.location.search).get("navigationLayout") ===
      "classic",
    cpuCoreTemperatures: new URLSearchParams(window.location.search).get(
      "cpuCoreTemperatures",
    ),
    cpuCcdTemperatures:
      new URLSearchParams(window.location.search).get("cpuCcdTemperatures") ===
      "1",
    dimmTemperature: new URLSearchParams(window.location.search).get(
      "dimmTemperature",
    ),
    linuxPlatform:
      new URLSearchParams(window.location.search).get("platform") === "linux",
    storedDisplayTarget: new URLSearchParams(window.location.search).get(
      "storedDisplay",
    ),
    legacyPerformanceLayout:
      new URLSearchParams(window.location.search).get(
        "legacyPerformanceLayout",
      ) === "1",
    coolingBaselineEstablishing:
      new URLSearchParams(window.location.search).get("coolingBaseline") ===
      "establishing",
    coolingObservationOverride: readCoolingObservationOverride(),
    coolingPowerUnsupported:
      new URLSearchParams(window.location.search).get("coolingPower") ===
      "none",
    coolingPowerMissing: ["none", "uncollected"].includes(
      new URLSearchParams(window.location.search).get("coolingPower") ?? "",
    ),
    coolingFanUnsupported:
      new URLSearchParams(window.location.search).get("coolingFan") === "none",
    coolingFanMissing: ["none", "uncollected"].includes(
      new URLSearchParams(window.location.search).get("coolingFan") ?? "",
    ),
    coolingAmbientOverride: readCoolingAmbientOverride(),
    databaseConversionScenario: readDatabaseConversionScenario(),
    sqliteRecoveryCopy: new URLSearchParams(window.location.search).get(
      "sqliteRecoveryCopy",
    ),
    insightsRecordingDisabled:
      new URLSearchParams(window.location.search).get("insightsRecording") ===
      "disabled",
    archiveReadFailure:
      new URLSearchParams(window.location.search).get("archiveReadFailure") ===
      "1",
    settingsWriteFailure:
      new URLSearchParams(window.location.search).get(
        "settingsWriteFailure",
      ) === "1",
  };
};

const readDatabaseConversionScenario = (): DatabaseConversionScenario => {
  const raw = new URLSearchParams(window.location.search).get(
    "databaseConversion",
  );
  return raw === "notSupported" ||
    raw === "sqliteAuthoritative" ||
    raw === "converting" ||
    raw === "actionRequired"
    ? raw
    : null;
};

const readCoolingAmbientOverride = (): CoolingAmbientOverride => {
  const raw = new URLSearchParams(window.location.search).get("coolingAmbient");
  return raw === "present" || raw === "only" ? raw : null;
};

const readCoolingObservationOverride = (): CoolingObservationOverride => {
  const raw = new URLSearchParams(window.location.search).get(
    "coolingObservation",
  );
  return raw === "notComparable" ||
    raw === "sustainedMildRise" ||
    raw === "sustainedLargeRise"
    ? raw
    : null;
};

/** `?externalComponentModules=outdated` reports two module files from an
 * earlier PawnIO.Modules release, so Settings offers the update (#2284). */
const readExternalComponentModulesOverride = (): "outdated" | null =>
  new URLSearchParams(window.location.search).get(
    "externalComponentModules",
  ) === "outdated"
    ? "outdated"
    : null;

const externalComponentModuleFiles = () =>
  readExternalComponentModulesOverride() === "outdated"
    ? [
        { fileName: "IntelMSR.bin", condition: "outdated" },
        { fileName: "RyzenSMU.bin", condition: "current" },
        { fileName: "AMDFamily17.bin", condition: "current" },
        { fileName: "LpcIO.bin", condition: "outdated" },
      ]
    : [
        { fileName: "IntelMSR.bin", condition: "current" },
        { fileName: "RyzenSMU.bin", condition: "current" },
        { fileName: "AMDFamily17.bin", condition: "current" },
        { fileName: "LpcIO.bin", condition: "missing" },
      ];

const externalComponentSetupStatus = () => ({
  component: "pawnio",
  support: "supported",
  runtime: {
    state: "installed",
    version: "2.2.0",
    installLocation: "C:\\Program Files\\PawnIO",
    detail: null,
  },
  moduleFiles: externalComponentModuleFiles(),
  pinnedRuntimeVersion: "2.2.0",
  pinnedModulesVersion: "0.2.11",
  complete: false,
  setupBlocker: null,
});

/** Mutable holder for the #2136 conversion mock's current answer, so
 * `start_database_conversion`/`cancel_database_conversion` can change what
 * `get_database_conversion_state` reports next - the same "the handler
 * answers from state the test's action already changed" shape a real
 * lifecycle owner has, without reimplementing the driver. */
type DatabaseConversionMockState = {
  current: DatabaseConversionState;
  scenario: DatabaseConversionScenario;
};

const initialDatabaseConversionState = (
  scenario: DatabaseConversionScenario,
): DatabaseConversionState => {
  switch (scenario) {
    case "sqliteAuthoritative":
      return { kind: "sqliteAuthoritative" };
    case "converting":
      return { kind: "converting", step: "reconciling" };
    case "actionRequired":
      return {
        kind: "actionRequired",
        reason: "conversionFailed",
        diagnostic:
          'ConversionFailed { step: Reconciling, message: "disk full while writing the reconciled candidate" }',
      };
    default:
      return { kind: "notSupported" };
  }
};

/**
 * Dispatch table mapping invoke commands to their mocked handlers:
 * Tauri plugin commands (`plugin:<name>|<command>`) and generated
 * tauri-specta commands (raw or typedError-boxed by the bindings).
 */

type GuidanceMockState = {
  candidates: ExternalComponentGuidanceCandidate[];
  deferred: Set<string>;
  acknowledged: Set<string>;
};

/** Mutable Analytics Consent answer, so `get_settings` reflects a decision
 * made through `set_product_analytics_consent` the way the real service does. */
type ProductAnalyticsMockState = {
  settings: ProductAnalyticsClientSettings;
  events: ProductEvent[];
};

const buildInvokeHandlers = (
  store: Map<string, unknown>,
  eventListeners: Map<string, Set<number>>,
  fixtureOverrides: FixtureOverrides,
  databaseConversion: DatabaseConversionMockState,
  guidance: GuidanceMockState,
  productAnalytics: ProductAnalyticsMockState,
  hardwareChanges: HardwareChangeMockState,
): Record<string, InvokeHandler> => ({
  // --- @tauri-apps/plugin-event ---
  "plugin:event|listen": (args) => {
    const a = args as EventListenArgs;
    if (!eventListeners.has(a.event)) {
      eventListeners.set(a.event, new Set());
    }
    eventListeners.get(a.event)?.add(a.handler);
    return a.handler;
  },
  "plugin:event|emit": (args) => {
    dispatchTauriEvent(eventListeners, args as EventEmitArgs);
    return null;
  },
  "plugin:event|unlisten": (args) => {
    const a = args as EventUnlistenArgs;
    eventListeners.get(a.event)?.delete(a.eventId ?? a.id ?? -1);
    return null;
  },

  // --- @tauri-apps/plugin-store (rid-based key-value store) ---
  "plugin:store|load": () => STORE_RID,
  "plugin:store|has": (args) => store.has(storeKey(args)),
  "plugin:store|get": (args) => [
    store.get(storeKey(args)) ?? null,
    store.has(storeKey(args)),
  ],
  "plugin:store|set": (args) => {
    const a = args as { key: string; value?: unknown };
    store.set(a.key, a.value);
    return null;
  },
  "plugin:store|delete": (args) => store.delete(storeKey(args)),
  "plugin:store|keys": () => [...store.keys()],
  "plugin:store|values": () => [...store.values()],
  "plugin:store|entries": () => [...store.entries()],
  "plugin:store|length": () => store.size,
  "plugin:store|save": () => null,
  "plugin:store|reload": () => null,
  // clear() empties the store; reset() restores the configured defaults
  // (falling back to clear() when no defaults exist) — see plugin-store v2.
  "plugin:store|clear": () => {
    store.clear();
    return null;
  },
  "plugin:store|reset": () => {
    store.clear();
    for (const [key, value] of Object.entries(storeFixture)) {
      store.set(key, value);
    }
    return null;
  },

  // --- window/plugin surface ---
  "plugin:window|theme": () => "dark",
  "plugin:dialog|message": () => null,
  "plugin:autostart|is_enabled": () => false,
  "plugin:app|version": () => "1.0.0",
  "plugin:app|bundle_type": () =>
    fixtureOverrides.nsisMigrationNotice ? "nsis" : "msi",

  // --- generated commands ---
  get_settings: () => ({
    ...settingsFixture,
    productAnalytics: productAnalytics.settings,
    closeToTrayChoiceMade: fixtureOverrides.firstClose
      ? false
      : settingsFixture.closeToTrayChoiceMade,
    navigationLayout: fixtureOverrides.classicNavigation
      ? "classic"
      : settingsFixture.navigationLayout,
    uiAnnouncementVersion: fixtureOverrides.showNavigationNotice
      ? 0
      : settingsFixture.uiAnnouncementVersion,
    elevatedStartupMode: fixtureOverrides.elevationUnprotected
      ? window.localStorage.getItem(ELEVATED_STARTUP_MODE_KEY) !== "false"
      : window.localStorage.getItem(ELEVATED_STARTUP_MODE_KEY) === "true",
    nsisMigrationNoticeDismissed: fixtureOverrides.nsisMigrationNotice
      ? window.localStorage.getItem(NSIS_MIGRATION_NOTICE_DISMISSED_KEY) === "1"
      : settingsFixture.nsisMigrationNoticeDismissed,
    hardwareArchive: {
      ...settingsFixture.hardwareArchive,
      enabled: fixtureOverrides.insightsRecordingDisabled
        ? false
        : settingsFixture.hardwareArchive.enabled,
    },
  }),
  record_product_event: (args) => {
    productAnalytics.events.push((args as { event: ProductEvent }).event);
    return null;
  },
  set_product_analytics_consent: (args) => {
    const { decision } = args as { decision: ProductAnalyticsDecision };
    productAnalytics.settings = {
      ...productAnalytics.settings,
      consent: decision,
      consentVersion: productAnalytics.settings.currentConsentVersion,
    };
    return null;
  },
  dismiss_nsis_migration_notice: () => {
    window.localStorage.setItem(NSIS_MIGRATION_NOTICE_DISMISSED_KEY, "1");
    return null;
  },
  get_hardware_info: () =>
    fixtureOverrides.storageDeviceCount == null
      ? sysInfoFixture
      : {
          ...sysInfoFixture,
          storage: buildStorageInfoFixture(fixtureOverrides.storageDeviceCount),
        },
  get_memory_info_detail: (): MemoryDetails => ({
    memory: {
      size: "8.0 GB",
      clock: 2400,
      clockUnit: "MHz",
      memoryCount: 1,
      totalSlots: 1,
      memoryType: "DDR5",
      isDetailed: true,
    },
    dimmTemperature:
      fixtureOverrides.dimmTemperature === "available"
        ? {
            status: "available",
            locator: "DIMM 0",
            temperature: 40.25,
            temperatureUnit: "C",
          }
        : {
            status:
              fixtureOverrides.dimmTemperature === null
                ? "unsupported"
                : "unavailable",
          },
  }),
  get_process_list: () => processListFixture,
  get_cpu_detail_temperatures: (): CpuDetailTemperatures => ({
    temperatureUnit: "C",
    ccds: fixtureOverrides.cpuCcdTemperatures
      ? [
          { packageIndex: 0, ccdSlot: 1, temperature: null },
          { packageIndex: 0, ccdSlot: 2, temperature: 54 },
        ]
      : [],
    cores:
      fixtureOverrides.cpuCoreTemperatures === "2"
        ? [
            { processorGroup: 0, logicalProcessor: 0, temperature: 37 },
            { processorGroup: 1, logicalProcessor: 0, temperature: null },
          ]
        : fixtureOverrides.cpuCoreTemperatures === "1"
          ? [
              { processorGroup: 0, logicalProcessor: 0, temperature: 43 },
              { processorGroup: 0, logicalProcessor: 1, temperature: 42 },
              { processorGroup: 0, logicalProcessor: 2, temperature: null },
              { processorGroup: 0, logicalProcessor: 3, temperature: 47 },
              { processorGroup: 0, logicalProcessor: 4, temperature: 46 },
              { processorGroup: 0, logicalProcessor: 5, temperature: 45 },
              { processorGroup: 0, logicalProcessor: 6, temperature: 41 },
              { processorGroup: 0, logicalProcessor: 7, temperature: 44 },
            ]
          : [],
  }),
  get_hardware_compatibility_report: () =>
    [
      "# Hardware Compatibility Report",
      "",
      "- App version: 1.0.0",
      "- OS family: windows",
      "- OS version: 11",
      "- CPU architecture: x86_64",
      "- CPU model: Example CPU",
      "- GPU models: Example GPU",
      "- Motherboard vendor: Example vendor",
      "- Motherboard model: Example board",
      "- Super I/O identification: NCT6799D",
      "",
      "## Sensor providers",
      "",
      "- PawnIO CPU package temperature: Available",
      "- Super I/O: Available",
      "- Platform thermal zones: Available",
      "- smartctl (recorded guidance): Not recorded",
      "- SwitchBot Meter: Not recorded",
      "",
      "## Readings available to the app",
      "",
      "- CPU temperature: Yes",
      "- CPU power: Not recorded",
      "- GPU temperature: Yes",
      "- Motherboard temperatures: Yes",
      "- Motherboard fans: Yes",
      "- Storage Health records: Yes",
      "",
    ].join("\n"),
  save_hardware_compatibility_report: () => null,
  "plugin:clipboard-manager|write_text": () => null,
  get_storage_health_latest_records: () =>
    fixtureOverrides.storageDeviceCount == null
      ? storageHealthFixture
      : buildStorageHealthFixture(fixtureOverrides.storageDeviceCount, {
          date: new Date().toISOString().slice(0, 10),
        }),
  get_storage_health_history: (args) =>
    buildStorageHealthHistoryFixture(
      (args as { periodDays: number }).periodDays,
    ),
  // Capacity history is native-only (ADR 0030), answered like GPU history.
  get_volume_capacity_history: (args) =>
    databaseConversion.scenario != null &&
    databaseConversion.current.kind !== "nativeAuthoritative"
      ? { kind: "needsNativeDatabase" }
      : buildVolumeCapacityHistoryFixture(
          (args as { periodDays: number }).periodDays,
        ),
  get_live_storage_health: () => [],
  get_external_sensor_devices: () => externalSensorDevicesFixture,
  refresh_storage_devices: () =>
    fixtureOverrides.storageDeviceCount == null
      ? storageHealthFixture
      : buildStorageHealthFixture(fixtureOverrides.storageDeviceCount, {
          date: new Date().toISOString().slice(0, 10),
        }),
  get_external_component_guidance_candidates: () =>
    guidance.candidates.filter(
      (candidate) =>
        candidate.component === "smartctl" &&
        !guidance.deferred.has(candidate.key) &&
        !guidance.acknowledged.has(candidate.key),
    ),
  defer_external_component_guidance_for_session: (args) => {
    guidance.deferred.add((args as { key: string }).key);
    return null;
  },
  acknowledge_external_component_guidance_key: (args) => {
    guidance.acknowledged.add((args as { key: string }).key);
    window.localStorage.setItem(
      "e2e:guidanceAcknowledged",
      JSON.stringify([...guidance.acknowledged]),
    );
    return null;
  },
  hide_main_window_to_tray: () => null,
  quit_app: () => null,
  // External Component Setup (ADR 0024): a machine with the PawnIO runtime
  // installed and one module file still missing, so the Settings capture
  // shows the install action.
  get_sensor_service_status: () =>
    !fixtureOverrides.elevationUnprotected &&
    !fixtureOverrides.sensorServiceMissing,
  is_motherboard_chip_unrecognized: () =>
    fixtureOverrides.motherboardChipUnrecognized,
  get_motherboard_sensor_blocker: () => null,
  "plugin:shell|open": () => null,
  is_process_elevated: () => fixtureOverrides.processElevated,
  set_elevated_startup_mode: (args) => {
    const { newValue } = args as { newValue: boolean };
    window.localStorage.setItem(ELEVATED_STARTUP_MODE_KEY, String(newValue));
    return null;
  },
  get_elevation_availability: () =>
    fixtureOverrides.elevationUnprotected ? "unprotectedLocation" : "available",
  get_external_component_setup_components: () => ["pawnio"],
  get_external_component_setup_status: () => externalComponentSetupStatus(),
  run_external_component_setup: () => ({
    component: "pawnio",
    outcome: "cancelled",
    failureStage: null,
    detail: null,
    status: externalComponentSetupStatus(),
  }),
  get_background_images: () => [],
  get_network_info: () => [],
  // No pending update — keeps the updater UI out of captures.
  fetch_update: () => null,
  is_v2_supported: () => true,
  // true keeps the settings capture free of the tray-unavailable warning,
  // matching a typical desktop session.
  is_close_to_tray_available: () => true,
  mark_close_to_tray_listener_ready: () => null,

  // --- insights archive commands (synthesized from requested range) ---
  get_gpu_archive_names: () => GPU_FIXTURES.map((gpu) => gpu.name),
  get_data_archive_series: (args) => {
    const a = args as {
      hardwareType: string;
      dataStats: string;
      start: string;
      end: string;
      bucketWidthMs: number;
      bucketTimestamp: ArchiveBucketTimestamp;
    };
    // A window the hardware archive holds nothing for while the ambient
    // archive does: the two are written independently, so this is a real
    // state and not an empty period.
    if (fixtureOverrides.coolingAmbientOverride === "only") {
      return [];
    }
    // Separate the avg/max/min series the way a real archive does, so a
    // chart drawing all three (the Cooling tab's temperature lane) shows a
    // real band instead of three identical curves.
    const spread = (width: number) =>
      a.dataStats === "max" ? width : a.dataStats === "min" ? -width : 0;

    if (a.hardwareType === "cpu") {
      return buildArchiveSeries(
        a.start,
        a.end,
        a.bucketWidthMs,
        a.bucketTimestamp,
        45 + spread(18),
        20,
        // The CPU series shares the temperature series' gaps so the Cooling
        // tab's two lanes break at the same buckets.
        { gapEvery: 17 },
      );
    }
    if (a.hardwareType === "cpuTemperature") {
      return buildArchiveSeries(
        a.start,
        a.end,
        a.bucketWidthMs,
        a.bucketTimestamp,
        58 + spread(7),
        6,
        { gapEvery: 17 },
      );
    }
    if (a.hardwareType.endsWith("Power")) {
      if (fixtureOverrides.coolingPowerMissing) {
        // The archive returns no buckets at all when nothing was ever
        // recorded - not buckets holding zero.
        return [];
      }
      return buildArchiveSeries(
        a.start,
        a.end,
        a.bucketWidthMs,
        a.bucketTimestamp,
        18 + spread(5),
        7,
        // The power series is archived from the same one-minute rows as
        // the temperature and CPU series, so it must break at the same
        // buckets - the Cooling tab's three lanes share one axis.
        { gapEvery: 17 },
      );
    }
    return buildArchiveSeries(
      a.start,
      a.end,
      a.bucketWidthMs,
      a.bucketTimestamp,
      60 + spread(10),
      8,
    );
  },
  get_fan_archive_series: (args) => {
    const a = args as {
      start: string;
      end: string;
      bucketWidthMs: number;
      bucketTimestamp: ArchiveBucketTimestamp;
    };
    // A machine with no readable fan answers with no series at all - not
    // with series holding zero, which is a real Inactive Fan Reading.
    return fixtureOverrides.coolingFanMissing ||
      fixtureOverrides.coolingAmbientOverride === "only"
      ? []
      : buildFanArchiveSeriesFixture(
          a.start,
          a.end,
          a.bucketWidthMs,
          a.bucketTimestamp,
        );
  },
  get_ambient_archive_series: (args) => {
    const a = args as {
      start: string;
      end: string;
      bucketWidthMs: number;
      bucketTimestamp: ArchiveBucketTimestamp;
    };
    // A machine with no environmental sensor answers with no sources and
    // no buckets - not buckets holding a room temperature of zero.
    return fixtureOverrides.coolingAmbientOverride != null
      ? buildAmbientArchiveSeriesFixture(
          a.start,
          a.end,
          a.bucketWidthMs,
          a.bucketTimestamp,
        )
      : { sources: [], buckets: [] };
  },
  get_gpu_archive_series: (args) => {
    const a = args as {
      dataType: string;
      start: string;
      end: string;
      bucketWidthMs: number;
      bucketTimestamp: ArchiveBucketTimestamp;
    };
    if (a.dataType === "temp") {
      return buildArchiveSeries(
        a.start,
        a.end,
        a.bucketWidthMs,
        a.bucketTimestamp,
        58,
        6,
      );
    }
    if (a.dataType === "dedicatedMemory") {
      return buildArchiveSeries(
        a.start,
        a.end,
        a.bucketWidthMs,
        a.bucketTimestamp,
        4_194_304,
        524_288,
      );
    }
    if (a.dataType === "coreClock" || a.dataType === "memoryClock") {
      const isCore = a.dataType === "coreClock";
      return buildArchiveSeries(
        a.start,
        a.end,
        a.bucketWidthMs,
        a.bucketTimestamp,
        isCore ? 1800 : 7000,
        isCore ? 600 : 1,
      );
    }
    return buildArchiveSeries(
      a.start,
      a.end,
      a.bucketWidthMs,
      a.bucketTimestamp,
      55,
      25,
    );
  },
  get_process_stats: (args) =>
    buildProcessStats((args as { endAt: string }).endAt),
  get_process_stats_in_period: (args) =>
    buildProcessStats((args as { end: string }).end),
  // GPU history is native-only (ADR 0030). A `?databaseConversion=` scenario
  // keeps SQLite authoritative until the mocked conversion completes, so it
  // answers `needsNativeDatabase`; the default (no scenario) serves history
  // as a native database would.
  get_process_gpu_stats: (args) =>
    databaseConversion.scenario != null &&
    databaseConversion.current.kind !== "nativeAuthoritative"
      ? { kind: "needsNativeDatabase" }
      : buildProcessGpuStats((args as { endAt: string }).endAt),
  // Derived from GPU history, so native-only in the same way.
  get_workload_periods: (args) =>
    databaseConversion.scenario != null &&
    databaseConversion.current.kind !== "nativeAuthoritative"
      ? { kind: "needsNativeDatabase" }
      : buildWorkloadPeriods((args as { end: string }).end),
  get_process_icons: (args) =>
    buildProcessIcons((args as { names: string[] }).names),

  // --- cooling insight commands (#2018) ---
  get_cooling_trend: (args) =>
    buildCoolingDailyTrendFixture(
      (args as { days: number }).days,
      undefined,
      !fixtureOverrides.coolingPowerMissing,
    ),
  get_cooling_fan_trend: (args) =>
    fixtureOverrides.coolingFanMissing
      ? // No summarized fan and nothing in the one-minute archive establish
        // period absence; hardware support is supplied by the live fixture.
        { series: [], archiveHasReadings: false }
      : {
          series: buildCoolingFanTrendFixture((args as { days: number }).days),
          archiveHasReadings: true,
        },
  get_cooling_band_comparison: () => {
    if (fixtureOverrides.coolingBaselineEstablishing) {
      return coolingBandComparisonEstablishingFixture;
    }
    return fixtureOverrides.coolingAmbientOverride != null
      ? coolingBandComparisonAmbientFixture
      : coolingBandComparisonFixture;
  },
  get_cooling_covariate_comparison: () => {
    // No environmental sensor: the ΔT baseline never establishes, and the
    // panel hides on the zero-day answer rather than on a missing command.
    if (fixtureOverrides.coolingAmbientOverride == null) {
      return coolingCovariateComparisonNoAmbientFixture;
    }
    // The ambient archive alone: a sensor with a qualified baseline, but a
    // window in which no minute paired a Thermal Delta with package power,
    // so the comparison is established and not comparable (DP-02).
    if (fixtureOverrides.coolingAmbientOverride === "only") {
      return coolingCovariateComparisonAmbientOnlyFixture;
    }
    return fixtureOverrides.coolingBaselineEstablishing
      ? coolingCovariateComparisonEstablishingFixture
      : coolingCovariateComparisonFixture;
  },
  // Hardware Changes are native-only (ADR 0030), answered like GPU history.
  get_hardware_changes: () =>
    hardwareChangesAnswer(
      hardwareChanges,
      databaseConversion.scenario != null &&
        databaseConversion.current.kind !== "nativeAuthoritative",
    ),
  record_hardware_change: (args) =>
    recordHardwareChange(
      hardwareChanges,
      (args as { change: HardwareChange }).change,
    ),
  update_hardware_change: (args) => {
    const { originalDate, change } = args as {
      originalDate: string;
      change: HardwareChange;
    };
    return updateHardwareChange(hardwareChanges, originalDate, change);
  },
  delete_hardware_change: (args) =>
    deleteHardwareChange(hardwareChanges, (args as { date: string }).date),
  get_hardware_change_comparisons: () =>
    hardwareChangeComparisonsAnswer(
      hardwareChanges,
      databaseConversion.scenario != null &&
        databaseConversion.current.kind !== "nativeAuthoritative",
      fixtureOverrides.hardwareChangeAmbient,
    ),
  // The Explorer (#2023) only invokes this once expanded, so a capture
  // that never opens it must never reach this handler.
  get_cooling_load_temperature_explorer: () =>
    fixtureOverrides.coolingBaselineEstablishing
      ? coolingLoadTemperatureExplorerEstablishingFixture
      : coolingLoadTemperatureExplorerFixture,
  // One entry per Baseline Period (#2544), from the recorded changes.
  get_cooling_baseline_periods: () => baselinePeriodsAnswer(hardwareChanges),
  get_cooling_baseline_delta: () => {
    if (fixtureOverrides.coolingBaselineEstablishing) {
      return coolingBaselineDeltaEstablishingFixture;
    }
    if (fixtureOverrides.coolingAmbientOverride != null) {
      return coolingBaselineDeltaAmbientFixture;
    }
    switch (fixtureOverrides.coolingObservationOverride) {
      case "notComparable":
        return coolingBaselineDeltaNotComparableFixture;
      case "sustainedMildRise":
        return coolingBaselineDeltaMildRiseFixture;
      case "sustainedLargeRise":
        return coolingBaselineDeltaLargeRiseFixture;
      default:
        return coolingBaselineDeltaFixture;
    }
  },

  // --- #2195 SQLite recovery copy ---
  get_sqlite_recovery_copy: () =>
    fixtureOverrides.sqliteRecoveryCopy === null
      ? null
      : {
          sizeBytes: 1.2 * 1024 ** 3,
          lastModifiedMs: Date.UTC(2026, 8, 13, 12),
        },
  remove_sqlite_recovery_copy: () => {
    if (fixtureOverrides.sqliteRecoveryCopy === "refused") {
      return Promise.reject(
        "C:\\Users\\e2e\\AppData\\Roaming\\HardwareVisualizer\\hv-database.db.retired: The process cannot access the file because it is being used by another process. (os error 32)",
      );
    }
    fixtureOverrides.sqliteRecoveryCopy = null;
    return null;
  },

  // --- #2136 native database conversion ---
  get_database_conversion_state: () => databaseConversion.current,
  get_database_conversion_space: () => ({
    requiredBytes: 3 * 1024 ** 3,
    availableBytes: 120 * 1024 ** 3,
  }),
  start_database_conversion: () => {
    if (
      databaseConversion.scenario === "sqliteAuthoritative" ||
      databaseConversion.scenario === "actionRequired"
    ) {
      databaseConversion.current = { kind: "converting", step: "preflight" };
    }
    return null;
  },
  rebuild_native_database_from_sqlite: () => {
    databaseConversion.current = { kind: "converting", step: "preflight" };
    return null;
  },
  cancel_database_conversion: () => {
    databaseConversion.current = {
      kind: "actionRequired",
      reason: "conversionCancelled",
      diagnostic: "ConversionCancelled { step: Reconciling }",
    };
    return null;
  },
});

const dispatchTauriEvent = (
  eventListeners: Map<string, Set<number>>,
  args: EventEmitArgs,
) => {
  const runCallback = (window as TauriInternalsWindow).__TAURI_INTERNALS__
    ?.runCallback;
  if (!runCallback) {
    return;
  }

  for (const handler of eventListeners.get(args.event) ?? []) {
    runCallback(handler, {
      event: args.event,
      id: handler,
      payload: args.payload,
    });
  }
};

/**
 * Install Tauri IPC/event/window mocks so the React app runs in a plain
 * browser with deterministic fixture data. Loaded from `src/main.e2e.tsx`,
 * which Vite serves only in `--mode e2e`.
 *
 * Mock layers:
 * - `mockWindows("main")` fakes the current window label.
 * - `__TAURI_OS_PLUGIN_INTERNALS__` backs the synchronous `platform()` API
 *   of @tauri-apps/plugin-os (not an IPC call).
 * - `mockIPC(..., { shouldMockEvents: true })` routes commands to the
 *   dispatch table above and implements `plugin:event|listen/emit/unlisten`.
 */
export const installTauriMocks = () => {
  mockWindows("main");
  const fixtureOverrides = readFixtureOverrides();
  // The DIMM temperature fixtures model a Linux host.
  const isLinuxFixture =
    fixtureOverrides.dimmTemperature !== null || fixtureOverrides.linuxPlatform;

  (
    window as Window & { __TAURI_OS_PLUGIN_INTERNALS__?: unknown }
  ).__TAURI_OS_PLUGIN_INTERNALS__ = {
    platform: isLinuxFixture ? "linux" : "windows",
    version: "10.0.26100",
    family: isLinuxFixture ? "unix" : "windows",
    os_type: isLinuxFixture ? "linux" : "windows",
    arch: "x86_64",
    exe_extension: "exe",
    eol: "\r\n",
  };

  const store = new Map<string, unknown>(Object.entries(storeFixture));
  const eventListeners = new Map<string, Set<number>>();
  if (fixtureOverrides.storedDisplayTarget != null) {
    store.set("display", fixtureOverrides.storedDisplayTarget);
  }
  if (fixtureOverrides.legacyPerformanceLayout) {
    store.set("performanceCustomLayout", {
      order: [
        "usageGraphs",
        "processTable",
        "perCore",
        "motherboardSensors",
        "power",
      ],
      visible: ["usageGraphs", "processTable", "power"],
    });
  }
  const databaseConversion: DatabaseConversionMockState = {
    current: initialDatabaseConversionState(
      fixtureOverrides.databaseConversionScenario,
    ),
    scenario: fixtureOverrides.databaseConversionScenario,
  };
  const guidance: GuidanceMockState = {
    candidates: [],
    deferred: new Set(),
    acknowledged: new Set(
      JSON.parse(
        window.localStorage.getItem("e2e:guidanceAcknowledged") ?? "[]",
      ) as string[],
    ),
  };
  const productAnalytics: ProductAnalyticsMockState = {
    settings: fixtureOverrides.productAnalyticsUndecided
      ? {
          ...settingsFixture.productAnalytics,
          consent: "undecided",
          consentVersion: 0,
        }
      : settingsFixture.productAnalytics,
    events: [],
  };
  const handlers = buildInvokeHandlers(
    store,
    eventListeners,
    fixtureOverrides,
    databaseConversion,
    guidance,
    productAnalytics,
    createHardwareChangeMockState(fixtureOverrides.hardwareChangeScenario),
  );
  const invokeCounts = new Map<string, number>();
  let streamTimer: number | undefined;
  let streamIndex = 0;
  let streamRunning = false;

  const emitMonitorUpdate = (payload: HardwareMonitorUpdate) => {
    const update = applySensorSupportOverrides(payload, fixtureOverrides);
    // A dismissal hides guidance, not the underlying collection gap.
    for (const candidate of guidance.candidates) {
      if (candidate.component !== "pawnio") continue;
      if (candidate.usage === "cpuPackageTemperature") {
        update.cpuTemperature = null;
        update.sensorTemperatures = [];
      } else if (candidate.usage === "motherboardSensors") {
        update.motherboardTemperatures = [];
        update.motherboardFanSpeeds = [];
        update.motherboardFanSupport = "unknown";
      }
    }
    dispatchTauriEvent(eventListeners, {
      event: "hardware-monitor-update",
      payload: {
        ...update,
        externalComponentGuidanceCandidates: guidance.candidates.filter(
          (item) =>
            item.component === "pawnio" &&
            !guidance.deferred.has(item.key) &&
            !guidance.acknowledged.has(item.key),
        ),
      },
    });
  };
  const emitHardwareUpdateAt = async (index: number) =>
    emitMonitorUpdate(buildHardwareUpdateSeries(index + 1)[index]);
  const stopHardwareUpdateStream = () => {
    streamRunning = false;
    if (streamTimer !== undefined) {
      window.clearTimeout(streamTimer);
      streamTimer = undefined;
    }
    return { emittedCount: streamIndex };
  };

  mockIPC((cmd: string, args?: unknown) => {
    invokeCounts.set(cmd, (invokeCounts.get(cmd) ?? 0) + 1);

    if (fixtureOverrides.settingsReadFailure && cmd === "get_settings") {
      throw new Error("[e2e-mock] Simulated settings load failure");
    }
    if (fixtureOverrides.archiveReadFailure && ARCHIVE_READ_COMMANDS.has(cmd)) {
      throw new Error(`[e2e-mock] Simulated read failure: ${cmd}`);
    }

    if (
      fixtureOverrides.settingsWriteFailure &&
      SETTINGS_WRITE_FAILURE_COMMANDS.has(cmd)
    ) {
      throw new Error(`[e2e-mock] Simulated write failure: ${cmd}`);
    }

    if (Object.hasOwn(handlers, cmd)) {
      return handlers[cmd](args);
    }

    // Settings mutators (`set_theme`, `set_language`, ...) succeed silently
    // so settings-screen scenarios can interact without enumerating them.
    if (cmd.startsWith("set_")) {
      return null;
    }

    if (cmd === "acknowledge_navigation_restructure_announcement") {
      return null;
    }

    throw new Error(`[e2e-mock] Unhandled invoke: ${cmd}`);
  });

  window.__E2E__ = {
    getInvokeCount: (command) => invokeCounts.get(command) ?? 0,
    getProductEvents: () => [...productAnalytics.events],
    setGuidanceCandidates: (candidates) => {
      guidance.candidates = candidates;
      emitMonitorUpdate(buildHardwareUpdateSeries(1)[0]);
    },
    requestFirstClose: () =>
      dispatchTauriEvent(eventListeners, {
        event: "close-to-tray-choice-requested",
        payload: null,
      }),
    emitHardwareUpdate: async (payload) =>
      emitMonitorUpdate(payload ?? buildHardwareUpdateSeries(1)[0]),
    emitHardwareUpdateSeries: async (count = 30) => {
      for (const payload of buildHardwareUpdateSeries(count))
        emitMonitorUpdate(payload);
    },
    startHardwareUpdateStream: async ({ intervalMs = 1_000 } = {}) => {
      stopHardwareUpdateStream();
      streamIndex = 0;
      streamRunning = true;

      const tick = async () => {
        if (!streamRunning) return;

        await emitHardwareUpdateAt(streamIndex);
        streamIndex += 1;

        if (streamRunning) {
          streamTimer = window.setTimeout(tick, intervalMs);
        }
      };

      await tick();
    },
    stopHardwareUpdateStream: async () => stopHardwareUpdateStream(),
    completeDatabaseConversion: async () => {
      databaseConversion.current = { kind: "nativeAuthoritative" };
    },
    failDatabaseConversion: async () => {
      databaseConversion.current =
        initialDatabaseConversionState("actionRequired");
    },
    setArchiveReadFailure: (failing) => {
      fixtureOverrides.archiveReadFailure = failing;
    },
    setSettingsWriteFailure: (failing) => {
      fixtureOverrides.settingsWriteFailure = failing;
    },
  };
};
