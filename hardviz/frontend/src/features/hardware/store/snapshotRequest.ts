import { atom } from "jotai";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";

/**
 * A period another Insights tab asked Insight Snapshot to show, such as a
 * Workload Period. Snapshot takes it and clears it, so it applies once.
 */
export const snapshotPeriodRequestAtom = atom<SnapshotPeriod | null>(null);
