import { useEffect, useState } from "react";
import { commands, type MotherboardSensorBlockerInfo } from "@/rspc/bindings";
import { isError } from "@/types/result";

/** Cheap: without a blocker the command does not search for its program. */
const SEARCH_POLL_MS = 2_000;
const BLOCKED_POLL_MS = 10_000;

/** The program that keeps the motherboard sensors locked, asked while `enabled`. */
export const useMotherboardSensorBlocker = (enabled: boolean) => {
  const [blocker, setBlocker] = useState<MotherboardSensorBlockerInfo | null>(
    null,
  );

  useEffect(() => {
    if (!enabled) return;
    let active = true;
    let hasFailed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const read = async () => {
      try {
        const result = await commands.getMotherboardSensorBlocker();
        if (isError(result)) throw new Error(result.error);
        hasFailed = false;
        return result.data;
      } catch (error) {
        if (!hasFailed) {
          console.error(
            "Failed to read the motherboard sensor blocker:",
            error,
          );
        }
        hasFailed = true;
        return null;
      }
    };

    const poll = async () => {
      const found = document.hidden ? null : await read();
      if (!active) return;
      if (!document.hidden) setBlocker(found);
      timer = setTimeout(poll, found ? BLOCKED_POLL_MS : SEARCH_POLL_MS);
    };

    void poll();
    return () => {
      active = false;
      clearTimeout(timer);
      setBlocker(null);
    };
  }, [enabled]);

  return blocker;
};
