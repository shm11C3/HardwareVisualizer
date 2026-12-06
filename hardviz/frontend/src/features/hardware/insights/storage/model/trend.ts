/**
 * The recent trend Storage Insight's projected lines continue: a straight
 * line fitted to daily values, shared by the capacity and Storage Wear
 * charts so both project by the same rules.
 */

const DAY_MS = 24 * 60 * 60 * 1000;

/**
 * How far a chart reaches past now for its projected line, as a share of
 * the shown period: six hours on 24 hours, about three months on a year.
 */
export const PROJECTION_HORIZON_SHARE = 0.25;

/**
 * How many local dates, today included, a projection is fitted to: the
 * backend's `TREND_RECORD_DAYS`, which the capacity answer already applies.
 */
export const TREND_DAYS = 30;

/** The fewest daily values in the trend window a projection is fitted to. */
export const MIN_TREND_RECORDS = 14;

/** One local date's value, `date` as `YYYY-MM-DD`. */
export type TrendPoint = { date: string; value: number };

const dateKeyToUtc = (key: string) => {
  const [year, month, day] = key.split("-").map(Number);
  return Date.UTC(year, month - 1, day);
};

/**
 * The growth per day, fitted by least squares to one value per local date.
 * Null with fewer than {@link MIN_TREND_RECORDS} values, or when the value
 * did not grow: a flat or shrinking trend projects nothing rather than a
 * line that never ends (DP-02).
 */
export const trendPerDay = (points: TrendPoint[]): number | null => {
  if (points.length < MIN_TREND_RECORDS) return null;
  const days = points.map((point) => dateKeyToUtc(point.date) / DAY_MS);
  const values = points.map((point) => point.value);
  const meanDay = days.reduce((sum, day) => sum + day, 0) / days.length;
  const meanValue =
    values.reduce((sum, value) => sum + value, 0) / values.length;
  let covariance = 0;
  let variance = 0;
  for (let index = 0; index < days.length; index += 1) {
    covariance += (days[index] - meanDay) * (values[index] - meanValue);
    variance += (days[index] - meanDay) ** 2;
  }
  if (variance === 0) return null;
  const slope = covariance / variance;
  return slope > 0 ? slope : null;
};
