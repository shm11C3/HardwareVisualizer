import { useEffect, useMemo, useState } from "react";
import {
  commands,
  type WorkloadPeriod_Serialize as WorkloadPeriod,
} from "@/rspc/bindings";
import { isError } from "@/types/result";

/** Process name to its icon as a data URL. A name without one has no entry. */
export type ProcessIcons = ReadonlyMap<string, string>;

const noIcons: ProcessIcons = new Map();

/**
 * The icons of the applications in `periods`. They only decorate the names, so
 * a failed read is logged and leaves every application with the generic icon.
 */
export const useProcessIcons = (periods: WorkloadPeriod[]): ProcessIcons => {
  const [icons, setIcons] = useState<ProcessIcons>(noIcons);
  const names = useMemo(
    () => [...new Set(periods.map((period) => period.process_name))],
    [periods],
  );

  useEffect(() => {
    if (names.length === 0) {
      return;
    }
    let current = true;
    commands
      .getProcessIcons(names)
      .then((result) => {
        if (isError(result)) {
          throw new Error(result.error);
        }
        if (current) {
          setIcons(new Map(Object.entries(result.data)));
        }
      })
      .catch((error) => console.error("Failed to fetch process icons", error));
    return () => {
      current = false;
    };
  }, [names]);

  return icons;
};
