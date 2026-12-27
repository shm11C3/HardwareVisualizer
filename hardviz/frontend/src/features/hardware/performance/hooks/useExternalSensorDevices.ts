import { useEffect, useRef, useState } from "react";
import {
  commands,
  type ExternalSensorDeviceCollection_Serialize as ExternalSensorDeviceCollection,
} from "@/rspc/bindings";

/**
 * Fixed rather than the user's monitor interval: it stays above the
 * collector's one-second floor, which bounds the PSU traffic each read costs.
 */
export const EXTERNAL_SENSOR_DEVICE_POLL_MS = 2000;

/**
 * Live External Sensor Device readings for the Performance panel, its only
 * consumer, so the state stays here. Reads run only while the panel is
 * visible in the layout and the document is visible: being mounted is not
 * enough, and every read costs USB exchanges with the devices.
 */
export const useExternalSensorDevices = (visible: boolean) => {
  const [collection, setCollection] =
    useState<ExternalSensorDeviceCollection | null>(null);
  const [hasError, setHasError] = useState(false);
  const refresh = useRef<() => void>(() => {});

  useEffect(() => {
    if (!visible) {
      return;
    }

    let generation = 0;
    let active = true;
    let inFlight = false;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const poll = async () => {
      clearTimeout(timer);
      if (!active || document.hidden || inFlight) {
        return;
      }

      inFlight = true;
      const requestGeneration = generation;
      const isCurrent = () =>
        active && !document.hidden && requestGeneration === generation;

      try {
        const result = await commands.getExternalSensorDevices();
        if (result.status === "error") {
          throw new Error(result.error);
        }
        if (isCurrent()) {
          setCollection(result.data);
          setHasError(false);
        }
      } catch (error) {
        if (isCurrent()) {
          setCollection(null);
          setHasError(true);
          console.error("Failed to fetch external sensor devices:", error);
        }
      } finally {
        inFlight = false;
        if (active && !document.hidden) {
          timer = setTimeout(
            poll,
            requestGeneration === generation
              ? EXTERNAL_SENSOR_DEVICE_POLL_MS
              : 0,
          );
        }
      }
    };

    // Live-only readings: a sample from before the window was hidden is not
    // shown again once it is visible.
    const onVisibilityChange = () => {
      generation += 1;
      if (document.hidden) {
        clearTimeout(timer);
        setCollection(null);
        setHasError(false);
      } else {
        void poll();
      }
    };

    refresh.current = () => void poll();
    timer = setTimeout(poll, 0);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      active = false;
      clearTimeout(timer);
      refresh.current = () => {};
      document.removeEventListener("visibilitychange", onVisibilityChange);
      setCollection(null);
      setHasError(false);
    };
  }, [visible]);

  return { collection, hasError, retry: () => refresh.current() };
};
