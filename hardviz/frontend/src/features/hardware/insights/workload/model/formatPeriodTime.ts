import type { WorkloadPeriod_Serialize as WorkloadPeriod } from "@/rspc/bindings";

// Periods are accurate to the minute, so no time shows seconds.
export const formatClock = (at: number | string): string =>
  new Date(at).toLocaleTimeString(undefined, { timeStyle: "short" });

export const formatDateTime = (at: number | string): string =>
  new Date(at).toLocaleString(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  });

const formatEnd = ({ start, end }: WorkloadPeriod): string =>
  new Date(start).toDateString() === new Date(end).toDateString()
    ? formatClock(end)
    : formatDateTime(end);

/** The period's times under a heading that already names its first day. */
export const formatClockSpan = (period: WorkloadPeriod): string =>
  `${formatClock(period.start)} – ${formatEnd(period)}`;

export const formatSpan = (period: WorkloadPeriod): string =>
  `${formatDateTime(period.start)} – ${formatEnd(period)}`;
