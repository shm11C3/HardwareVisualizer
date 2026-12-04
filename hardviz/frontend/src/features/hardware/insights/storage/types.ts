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
