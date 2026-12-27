import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { LoadFailure } from "@/components/LoadFailure";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { formatBytes } from "@/lib/formatter";
import { commands, type SqliteRecoveryCopy } from "@/rspc/bindings";
import { isError } from "@/types/result";

/** The copy, `null` when there is none, or `"failed"` when unknown. */
const readCopy = async (): Promise<SqliteRecoveryCopy | null | "failed"> => {
  try {
    const result = await commands.getSqliteRecoveryCopy();
    if (!isError(result)) return result.data;
    console.error("Failed to read the SQLite recovery copy:", result.error);
  } catch (error) {
    console.error("Failed to read the SQLite recovery copy:", error);
  }
  return "failed";
};

/**
 * Lets the user delete the SQLite database a conversion left behind (#2195).
 * Shown only while that copy exists; nothing else ever removes it.
 */
export const SqliteRecoveryCopySettings = () => {
  const { t, i18n } = useTranslation();
  const [copy, setCopy] = useState<SqliteRecoveryCopy | null | "failed">(null);
  const [confirming, setConfirming] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const mountedRef = useRef(false);
  const load = useCallback(async () => {
    const next = await readCopy();
    if (mountedRef.current) setCopy(next);
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    void load();
    return () => {
      mountedRef.current = false;
    };
  }, [load]);

  if (copy === null) {
    return null;
  }

  if (copy === "failed") {
    return (
      <div className="py-4">
        <h4 className="text-xl font-bold">
          {t("pages.settings.insights.sqliteRecoveryCopy.title")}
        </h4>
        <LoadFailure
          className="mt-4"
          message={t("shared.loadFailed")}
          onRetry={load}
        />
      </div>
    );
  }

  const size = formatBytes(copy.sizeBytes, 1).join(" ");

  const changeConfirming = (open: boolean) => {
    if (removing) return;
    setError(null);
    setConfirming(open);
  };

  const remove = async () => {
    setRemoving(true);
    setError(null);
    let failure: string | null = null;
    try {
      const result = await commands.removeSqliteRecoveryCopy();
      if (isError(result)) failure = result.error;
    } catch (cause) {
      failure = String(cause);
    }
    // Part of the copy may be gone even after a failure, so its size is read
    // again. A failed read must not hide a copy that is still there.
    if (failure === null) {
      setConfirming(false);
      setCopy(null);
    } else {
      setError(failure);
      const next = await readCopy();
      if (next !== null && next !== "failed") setCopy(next);
    }
    setRemoving(false);
  };

  return (
    <div className="py-4">
      <h4 className="text-xl font-bold">
        {t("pages.settings.insights.sqliteRecoveryCopy.title")}
      </h4>
      <p className="mt-2 text-sm whitespace-pre-wrap">
        {t("pages.settings.insights.sqliteRecoveryCopy.description")}
      </p>
      <div className="mt-4 flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
        <div className="text-sm">
          <p>
            {t("pages.settings.insights.sqliteRecoveryCopy.size", { size })}
          </p>
          {copy.lastModifiedMs !== null && (
            <p className="text-muted-foreground">
              {t("pages.settings.insights.sqliteRecoveryCopy.lastUsed", {
                date: new Intl.DateTimeFormat(i18n.language, {
                  dateStyle: "long",
                }).format(copy.lastModifiedMs),
              })}
            </p>
          )}
        </div>
        <Button
          type="button"
          variant="outline"
          onClick={() => changeConfirming(true)}
        >
          {t("pages.settings.insights.sqliteRecoveryCopy.remove")}
        </Button>
      </div>

      <AlertDialog open={confirming} onOpenChange={changeConfirming}>
        <AlertDialogContent className="text-foreground">
          <AlertDialogHeader>
            <AlertDialogTitle className="text-foreground">
              {t("pages.settings.insights.sqliteRecoveryCopy.confirmTitle")}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t(
                "pages.settings.insights.sqliteRecoveryCopy.confirmDescription",
                { size },
              )}
            </AlertDialogDescription>
          </AlertDialogHeader>
          {error !== null && (
            <div className="min-w-0 text-sm" role="alert">
              <p className="text-red-600 dark:text-red-400">
                {t("pages.settings.insights.sqliteRecoveryCopy.failed")}
              </p>
              <details className="mt-2 text-xs text-muted-foreground">
                <summary className="cursor-pointer font-medium text-foreground">
                  {t(
                    "pages.settings.insights.databaseConversion.actionRequired.details",
                  )}
                </summary>
                <p className="mt-2 max-h-32 overflow-y-auto [overflow-wrap:anywhere]">
                  {error}
                </p>
              </details>
            </div>
          )}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={removing}>
              {t("pages.settings.insights.sqliteRecoveryCopy.cancel")}
            </AlertDialogCancel>
            {/* Not an AlertDialogAction, which would close before the result. */}
            <Button
              type="button"
              variant="destructive"
              disabled={removing}
              onClick={remove}
            >
              {t(
                removing
                  ? "pages.settings.insights.sqliteRecoveryCopy.removing"
                  : "pages.settings.insights.sqliteRecoveryCopy.confirm",
              )}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
};
