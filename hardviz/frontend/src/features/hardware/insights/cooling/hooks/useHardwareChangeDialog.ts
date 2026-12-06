import { useSetAtom } from "jotai";
import { useCallback } from "react";
import {
  type HardwareChangeDialogTarget,
  hardwareChangeDialogAtom,
  hardwareChangesAtom,
} from "@/features/hardware/store/hardwareChanges";

/** Opens the Hardware Change dialog: a new record, or the record a marker
 * stands for. */
export const useOpenHardwareChangeDialog = () => {
  const setTarget = useSetAtom(hardwareChangeDialogAtom);
  return useCallback(
    (target: HardwareChangeDialogTarget) => setTarget(target),
    [setTarget],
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
