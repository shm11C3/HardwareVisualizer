import { getVersion } from "@tauri-apps/api/app";
import { useEffect, useState } from "react";
import { useTauriStore } from "@/hooks/tauri/useTauriStore";

/**
 * UI-local Tauri Store state, not an Application Preference. The older
 * `databaseConversionPromptDismissed` key is deliberately not read: a "Later"
 * from before the conversion was announced as required does not cover this.
 */
export const DATABASE_CONVERSION_REMINDER_STORE_KEY =
  "databaseConversionReminder";

export const REMINDER_INTERVAL_MS = 7 * 24 * 60 * 60 * 1000;
/** The app can stay open for weeks, so a launch is not the only check. */
const RECHECK_INTERVAL_MS = 60 * 60 * 1000;

export type DatabaseConversionReminder = {
  /** `null` when the version could not be read. */
  appVersion: string | null;
  answeredAt: number;
};

export const isReminderDue = (
  last: DatabaseConversionReminder | null,
  appVersion: string | null,
  now: number,
): boolean =>
  last === null ||
  (appVersion !== null && last.appVersion !== appVersion) ||
  now - last.answeredAt >= REMINDER_INTERVAL_MS ||
  // The clock was set back since; waiting for it to catch up could take years.
  now < last.answeredAt;

/**
 * When to remind a user who is still on SQLite: after each app update, and a
 * week after the last answer.
 */
export const useDatabaseConversionReminder = () => {
  const [stored, setStored, storePending] =
    useTauriStore<DatabaseConversionReminder | null>(
      DATABASE_CONVERSION_REMINDER_STORE_KEY,
      null,
    );
  // Held apart from the store so a failed write cannot reopen the reminder at
  // once. The weekly reminder still applies to it.
  const [answered, setAnswered] = useState<DatabaseConversionReminder | null>(
    null,
  );
  const [appVersion, setAppVersion] = useState<string | null>(null);
  const [versionPending, setVersionPending] = useState(true);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    let isCancelled = false;
    getVersion()
      .then((version) => {
        if (!isCancelled) setAppVersion(version);
      })
      .catch((error) => {
        console.error("Failed to read the app version:", error);
      })
      .finally(() => {
        if (!isCancelled) setVersionPending(false);
      });
    return () => {
      isCancelled = true;
    };
  }, []);

  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), RECHECK_INTERVAL_MS);
    return () => clearInterval(timer);
  }, []);

  const pending = storePending || versionPending;

  const answer = () => {
    const answeredAt = Date.now();
    const next = { appVersion, answeredAt };
    setNow(answeredAt);
    setAnswered(next);
    setStored(next).catch((error) => {
      console.error("Failed to save the conversion reminder answer:", error);
    });
  };

  return {
    due: !pending && isReminderDue(answered ?? stored, appVersion, now),
    pending,
    answer,
  };
};
