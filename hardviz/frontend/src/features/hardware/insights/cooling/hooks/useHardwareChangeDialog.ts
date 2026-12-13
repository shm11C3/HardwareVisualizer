import { useSetAtom } from "jotai";
import { useCallback } from "react";
import {
  type HardwareChangeDialogTarget,
  hardwareChangeComparisonsAtom,
  hardwareChangeDialogAtom,
  hardwareChangesAtom,
  nextHardwareChangeOpening,
} from "@/features/hardware/store/hardwareChanges";

/**
 * Opens the Hardware Change dialog: a new record, or an existing record.
 * Every open re-reads the records, because the recordable dates come from
 * Core with them: a view left open past local midnight would otherwise
 * offer yesterday as the latest date and refuse today.
 */
export const useOpenHardwareChangeDialog = () => {
  const setOpening = useSetAtom(hardwareChangeDialogAtom);
  const refresh = useSetAtom(hardwareChangesAtom);
  return useCallback(
    (target: HardwareChangeDialogTarget) => {
      setOpening({ target, opening: nextHardwareChangeOpening() });
      refresh("refresh");
    },
    [setOpening, refresh],
  );
};

/** Closes the Hardware Change dialog, whichever opening it shows. */
export const useCloseHardwareChangeDialog = () => {
  const setOpening = useSetAtom(hardwareChangeDialogAtom);
  return useCallback(() => setOpening(null), [setOpening]);
};

/**
 * Closes the dialog only while it still shows `opening`: a write that
 * finishes after the user cancelled and opened another draft leaves that
 * draft alone.
 */
export const useCloseHardwareChangeOpening = () => {
  const setOpening = useSetAtom(hardwareChangeDialogAtom);
  return useCallback(
    (opening: number) =>
      setOpening((current) => (current?.opening === opening ? null : current)),
    [setOpening],
  );
};

/** Re-reads the Hardware Changes: after a write, or as the retry of a failed
 * read. */
export const useRefreshHardwareChanges = () => {
  const write = useSetAtom(hardwareChangesAtom);
  return useCallback(() => {
    write("refresh");
  }, [write]);
};

/** Re-reads the before/after comparisons, as the retry of a failed read. */
export const useRefreshHardwareChangeComparisons = () => {
  const write = useSetAtom(hardwareChangeComparisonsAtom);
  return useCallback(() => {
    write("refresh");
  }, [write]);
};
