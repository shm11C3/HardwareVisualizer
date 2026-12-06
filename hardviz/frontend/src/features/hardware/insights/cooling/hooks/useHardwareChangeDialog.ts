import { useSetAtom } from "jotai";
import { useCallback } from "react";
import {
  type HardwareChangeDialogTarget,
  hardwareChangeDialogAtom,
  hardwareChangesAtom,
} from "@/features/hardware/store/hardwareChanges";

/**
 * Opens the Hardware Change dialog: a new record, or an existing record.
 * Every open re-reads the records, because the recordable dates come from
 * Core with them: a view left open past local midnight would otherwise
 * offer yesterday as the latest date and refuse today.
 */
export const useOpenHardwareChangeDialog = () => {
  const setTarget = useSetAtom(hardwareChangeDialogAtom);
  const refresh = useSetAtom(hardwareChangesAtom);
  return useCallback(
    (target: HardwareChangeDialogTarget) => {
      setTarget(target);
      refresh("refresh");
    },
    [setTarget, refresh],
  );
};

/** Closes the Hardware Change dialog. */
export const useCloseHardwareChangeDialog = () => {
  const setTarget = useSetAtom(hardwareChangeDialogAtom);
  return useCallback(() => setTarget(null), [setTarget]);
};

/** Re-reads the Hardware Changes: after a write, or as the retry of a failed
 * read. */
export const useRefreshHardwareChanges = () => {
  const write = useSetAtom(hardwareChangesAtom);
  return useCallback(() => {
    write("refresh");
  }, [write]);
};
