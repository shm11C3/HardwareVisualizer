import type { Platform } from "@tauri-apps/plugin-os";

export const performanceViews = ["panels", "compact", "monitor"] as const;

export type PerformanceView = (typeof performanceViews)[number];

export const performancePowerModes = ["current", "graph"] as const;

export type PerformancePowerMode = (typeof performancePowerModes)[number];

export const DEFAULT_PERFORMANCE_POWER_MODE: PerformancePowerMode = "current";

export const normalizePerformancePowerMode = (
  value: unknown,
): PerformancePowerMode =>
  performancePowerModes.includes(value as PerformancePowerMode)
    ? (value as PerformancePowerMode)
    : DEFAULT_PERFORMANCE_POWER_MODE;

export const performancePanelIds = [
  "usageGraphs",
  "processTable",
  "perCore",
  "motherboardSensors",
  "power",
  "network",
  "externalSensorDevices",
] as const;

export type PerformancePanelId = (typeof performancePanelIds)[number];

/**
 * Requested panel column count. Two columns are a maximum, not a guarantee:
 * the grid falls back to one column when the window is too narrow to hold
 * two readable panels side by side.
 */
export const performancePanelColumnOptions = [1, 2] as const;

export type PerformancePanelColumns =
  (typeof performancePanelColumnOptions)[number];

export const DEFAULT_PERFORMANCE_PANEL_COLUMNS: PerformancePanelColumns = 1;

export const normalizePerformancePanelColumns = (
  value: unknown,
): PerformancePanelColumns =>
  performancePanelColumnOptions.includes(value as PerformancePanelColumns)
    ? (value as PerformancePanelColumns)
    : DEFAULT_PERFORMANCE_PANEL_COLUMNS;

export type PerformanceCustomLayout = {
  order: PerformancePanelId[];
  visible: PerformancePanelId[];
};

export const DEFAULT_PERFORMANCE_VIEW: PerformanceView = "panels";

/**
 * Panels a fresh layout shows only on Linux. External Sensor Devices have a
 * provider only there; elsewhere the panel could only say it is unsupported,
 * so a fresh layout leaves it hidden and the user can still add it.
 */
const LINUX_ONLY_DEFAULT_PANELS: readonly PerformancePanelId[] = [
  "externalSensorDevices",
];

/**
 * Fresh layouts per platform. Hiding perCore and motherboardSensors by default
 * let them go unnoticed (#2293), so a fresh layout carries every panel the
 * platform can fill. Only visible panels mount, so hiding one still removes
 * its cost. Module-level so each platform's default keeps a stable identity
 * as a `useTauriStore` default.
 */
const LINUX_DEFAULT_LAYOUT: PerformanceCustomLayout = {
  order: [...performancePanelIds],
  visible: [...performancePanelIds],
};

const OTHER_DEFAULT_LAYOUT: PerformanceCustomLayout = {
  order: [...performancePanelIds],
  visible: performancePanelIds.filter(
    (panel) => !LINUX_ONLY_DEFAULT_PANELS.includes(panel),
  ),
};

export const defaultPerformanceCustomLayout = (
  os: Platform,
): PerformanceCustomLayout =>
  os === "linux" ? LINUX_DEFAULT_LAYOUT : OTHER_DEFAULT_LAYOUT;

/**
 * The retired Detailed and Custom Performance Layout Presets both map onto the
 * single customizable panel view; their stored values must keep resolving.
 */
const LEGACY_VIEW_ALIASES: Record<string, PerformanceView> = {
  detailed: "panels",
  custom: "panels",
};

export const normalizePerformanceView = (value: unknown): PerformanceView => {
  if (performanceViews.includes(value as PerformanceView)) {
    return value as PerformanceView;
  }

  if (typeof value === "string" && value in LEGACY_VIEW_ALIASES) {
    return LEGACY_VIEW_ALIASES[value];
  }

  return DEFAULT_PERFORMANCE_VIEW;
};

const uniqueKnownPanels = (value: unknown): PerformancePanelId[] => {
  if (!Array.isArray(value)) {
    return [];
  }

  return value.reduce<PerformancePanelId[]>((panels, candidate) => {
    if (
      performancePanelIds.includes(candidate as PerformancePanelId) &&
      !panels.includes(candidate as PerformancePanelId)
    ) {
      panels.push(candidate as PerformancePanelId);
    }
    return panels;
  }, []);
};

/**
 * Hidden panels the user has already seen in the edit strip. Unknown and
 * duplicate ids are dropped.
 */
export const normalizePerformanceDiscoveredPanels = (
  value: unknown,
): PerformancePanelId[] => uniqueKnownPanels(value);

/**
 * Normalize a stored layout: unknown panels are dropped, panels the stored
 * layout has never seen are appended to the order but stay hidden (this is how
 * a newly introduced panel arrives on an existing install). Existing
 * visibility is preserved exactly; the platform's fresh-layout visibility
 * applies only when the stored visibility is absent or malformed. An empty
 * visible set is valid because the Instrument Strip stays mounted regardless
 * of panel visibility.
 */
export const normalizePerformanceCustomLayout = (
  value: unknown,
  os: Platform,
): PerformanceCustomLayout => {
  const defaultLayout = defaultPerformanceCustomLayout(os);
  if (value == null || typeof value !== "object") {
    return {
      order: [...defaultLayout.order],
      visible: [...defaultLayout.visible],
    };
  }

  const candidate = value as Partial<PerformanceCustomLayout>;
  const knownOrder = uniqueKnownPanels(candidate.order);
  const missingPanels = performancePanelIds.filter(
    (panel) => !knownOrder.includes(panel),
  );
  const visible = Array.isArray(candidate.visible)
    ? uniqueKnownPanels(candidate.visible)
    : [...defaultLayout.visible];

  return {
    order: [...knownOrder, ...missingPanels],
    visible,
  };
};

export const performanceCustomLayoutsEqual = (
  left: unknown,
  right: PerformanceCustomLayout,
) => {
  if (left == null || typeof left !== "object") {
    return false;
  }

  const candidate = left as Partial<PerformanceCustomLayout>;
  return (
    Array.isArray(candidate.order) &&
    Array.isArray(candidate.visible) &&
    candidate.order.length === right.order.length &&
    candidate.visible.length === right.visible.length &&
    candidate.order.every((panel, index) => panel === right.order[index]) &&
    candidate.visible.every((panel, index) => panel === right.visible[index])
  );
};
