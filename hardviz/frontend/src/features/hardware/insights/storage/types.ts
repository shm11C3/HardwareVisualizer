/**
 * Storage Insight's periods. Storage Health Records are daily, so there is no
 * 24-hour or 7-day period: one or seven points do not make a trend.
 */
export const storageInsightPeriods = ["30d", "90d", "1y", "all"] as const;

export type StorageInsightPeriod = (typeof storageInsightPeriods)[number];

export const isStorageInsightPeriod = (
  value: unknown,
): value is StorageInsightPeriod =>
  storageInsightPeriods.includes(value as StorageInsightPeriod);

const fixedPeriodDays: Record<Exclude<StorageInsightPeriod, "all">, number> = {
  "30d": 30,
  "90d": 90,
  "1y": 365,
};

/** `all` reads the whole retained range, which is the retention setting. */
export const storageInsightPeriodDays = (
  period: StorageInsightPeriod,
  retentionDays: number,
): number => (period === "all" ? retentionDays : fixedPeriodDays[period]);

/**
 * The capacity section's periods. Periods up to 30 days read the
 * capacity samples, so unlike Storage Health they include 24 hours and
 * 7 days; longer ones read the daily records.
 */
export const capacityPeriods = [
  "24h",
  "7d",
  "30d",
  "90d",
  "1y",
  "all",
] as const;

export type CapacityPeriod = (typeof capacityPeriods)[number];

export const isCapacityPeriod = (value: unknown): value is CapacityPeriod =>
  capacityPeriods.includes(value as CapacityPeriod);

const fixedCapacityPeriodDays: Record<
  Exclude<CapacityPeriod, "all">,
  number
> = {
  "24h": 1,
  "7d": 7,
  "30d": 30,
  "90d": 90,
  "1y": 365,
};

/**
 * `all` reads the whole retained range. Daily capacity records share the
 * Storage Health retention setting.
 */
export const capacityPeriodDays = (
  period: CapacityPeriod,
  retentionDays: number,
): number =>
  period === "all" ? retentionDays : fixedCapacityPeriodDays[period];
