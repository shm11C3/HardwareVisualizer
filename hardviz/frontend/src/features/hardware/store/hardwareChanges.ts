import { atom } from "jotai";
import { createSharedRead } from "@/features/hardware/store/sharedRead";
import {
  commands,
  type HardwareChange,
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
 * Which Hardware Change dialog is open: a new record from the toolbar, or
 * an existing record opened from its timeline marker. `null` while closed.
 * UI-local state, never a preference.
 */
export type HardwareChangeDialogTarget =
  | { mode: "record" }
  | { mode: "edit"; change: HardwareChange };

export const hardwareChangeDialogAtom = atom<HardwareChangeDialogTarget | null>(
  null,
);
