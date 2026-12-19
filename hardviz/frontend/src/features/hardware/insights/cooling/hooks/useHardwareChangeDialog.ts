import { useSetAtom } from "jotai";
import { useCallback } from "react";
import {
  baselinePeriodGenerationAtom,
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

/**
 * After a successful record, move or delete: re-reads the records, and every
 * baseline, because the write can start, move or end a Baseline Period
 * (#2544).
 */
export const useRefreshAfterHardwareChangeWrite = () => {
  const refresh = useRefreshHardwareChanges();
  const setGeneration = useSetAtom(baselinePeriodGenerationAtom);
  return useCallback(() => {
    refresh();
    setGeneration((generation) => generation + 1);
  }, [refresh, setGeneration]);
};

/** Re-reads the before/after comparisons, as the retry of a failed read. */
export const useRefreshHardwareChangeComparisons = () => {
  const write = useSetAtom(hardwareChangeComparisonsAtom);
  return useCallback(() => {
    write("refresh");
  }, [write]);
};
