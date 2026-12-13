import { useAtom } from "jotai";
import { useEffect, useState } from "react";
import { selectedStorageDeviceIdAtom } from "@/features/hardware/store/selection";
import { useTauriStore } from "@/hooks/tauri/useTauriStore";

const STORE_KEY = "selectedStorageDeviceId";

/**
 * Persist the explicitly selected Storage Device id via Tauri Store so it
 * survives app restarts. No device-existence check is performed here: the
 * storage health records live inside the dashboard view, and
 * `buildStorageHealthSummary` already falls back to the Focus Storage Device
 * when the stored id is absent, so a stale id stays harmless and is restored
 * if the device is reconnected.
 */
export const useSelectedStorageDevicePersistence = () => {
  const [storedId, setStoredId, isPending, loadFailed] = useTauriStore<
    string | null
  >(STORE_KEY, null);
  const [selectedStorageDeviceId, setSelectedStorageDeviceId] = useAtom(
    selectedStorageDeviceIdAtom,
  );
  // State, not a ref: a ref flipped inside the hydration effect is already
  // true when the write-back effect runs later in the *same* commit, where
  // `selectedStorageDeviceId` is still null — so it would overwrite the
  // restored choice on disk with null (DP-06).
  const [hydrated, setHydrated] = useState(false);

  useEffect(() => {
    if (isPending || hydrated) return;
    if (storedId) {
      setSelectedStorageDeviceId(storedId);
    }
    setHydrated(true);
  }, [isPending, hydrated, storedId, setSelectedStorageDeviceId]);

  useEffect(() => {
    // A failed read settles `storedId` to null without knowing what is on
    // disk; writing the fallback selection back would replace the stored
    // intent for good (DP-06).
    if (!hydrated || loadFailed) return;
    if (selectedStorageDeviceId === storedId) return;
    setStoredId(selectedStorageDeviceId);
  }, [hydrated, loadFailed, selectedStorageDeviceId, storedId, setStoredId]);
};
