import { atom } from "jotai";
import { createSharedRead } from "@/features/hardware/store/sharedRead";
import {
  commands,
  type HardwareChange,
  type HardwareChangeComparisons,
  type HardwareChanges,
} from "@/rspc/bindings";
import { isError } from "@/types/result";

/**
 * The Hardware Change records (#2543): the toolbar button, the timeline
 * markers, the dialog and the native-database notice all read them. A
 * successful write refreshes this read rather than patching it, so every
 * reader shows what Core stored.
 */
export const hardwareChangesAtom = createSharedRead<"current", HardwareChanges>(
  {
    // The records are not a range the period selector drives: every record
    // is read, and each view places the ones its window covers.
    params: atom<"current">("current"),
    fetch: async () => {
      const result = await commands.getHardwareChanges();
      if (isError(result)) {
        throw new Error(`Failed to fetch hardware changes: ${result.error}`);
      }
      return result.data;
    },
  },
);

/**
 * Which Hardware Changes divide history into Baseline Periods (#2544): their
 * dates, or `"none"` while there are none, while they are still being read,
 * or while the native database is not in use. Every read of a baseline is
 * keyed by it, so a write that adds, moves or deletes a record asks them
 * again: the current period, and with it every baseline, may have changed.
 */
export const baselinePeriodKeyAtom = atom((get): string => {
  const state = get(hardwareChangesAtom);
  if (state.kind !== "ready" || state.data.kind !== "available") {
    return "none";
  }
  const dates = state.data.changes.map((change) => change.date);
  return dates.length === 0 ? "none" : dates.join(",");
});

/**
 * The dates of the recorded changes, as the comparison read's params: a
 * write that adds, moves or deletes a record refreshes the records, and the
 * comparisons follow. `null`, so nothing is asked, until the records are
 * read, while the native database is not in use, and when there are none.
 */
const recordedChangeDatesAtom = atom((get): string | null => {
  const state = get(hardwareChangesAtom);
  if (state.kind !== "ready" || state.data.kind !== "available") {
    return null;
  }
  const dates = state.data.changes.map((change) => change.date);
  return dates.length === 0 ? null : dates.join(",");
});

/**
 * The before/after comparison of every Hardware Change (#2543 slice 2). The
 * panel reads it; the records read above decides when it is asked again.
 */
export const hardwareChangeComparisonsAtom = createSharedRead<
  string,
  HardwareChangeComparisons
>({
  params: recordedChangeDatesAtom,
  fetch: async () => {
    const result = await commands.getHardwareChangeComparisons();
    if (isError(result)) {
      throw new Error(
        `Failed to fetch hardware change comparisons: ${result.error}`,
      );
    }
    return result.data;
  },
});

/**
 * Which Hardware Change dialog is open: a new record from the toolbar, or
 * an existing record. UI-local state, never a preference.
 */
export type HardwareChangeDialogTarget =
  | { mode: "record" }
  | { mode: "edit"; change: HardwareChange };

/**
 * An open dialog: its target, and which opening it is. A save that lands
 * after its dialog was closed or replaced by another opening closes nothing,
 * so it cannot discard a newer draft. `null` while closed.
 */
export type HardwareChangeDialogOpening = {
  target: HardwareChangeDialogTarget;
  opening: number;
};

export const hardwareChangeDialogAtom =
  atom<HardwareChangeDialogOpening | null>(null);

let lastOpening = 0;

/** A number no earlier opening of the dialog had. */
export const nextHardwareChangeOpening = (): number => {
  lastOpening += 1;
  return lastOpening;
};
