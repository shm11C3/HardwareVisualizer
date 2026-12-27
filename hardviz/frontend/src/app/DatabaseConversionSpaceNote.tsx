import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { LoadFailure } from "@/components/LoadFailure";
import { formatBytes } from "@/lib/formatter";
import { commands, type DatabaseConversionSpace } from "@/rspc/bindings";
import { isError } from "@/types/result";

type SpaceRead =
  | { kind: "loading" }
  | { kind: "failed" }
  | { kind: "ready"; space: DatabaseConversionSpace };

const formatSize = (bytes: number) => formatBytes(bytes, 1).join(" ");

const readSpace = async (): Promise<SpaceRead> => {
  try {
    const result = await commands.getDatabaseConversionSpace();
    if (!isError(result)) return { kind: "ready", space: result.data };
    console.error("Failed to read the conversion space:", result.error);
  } catch (error) {
    console.error("Failed to read the conversion space:", error);
  }
  return { kind: "failed" };
};

const useConversionSpace = () => {
  const [read, setRead] = useState<SpaceRead>({ kind: "loading" });
  // Only the newest read counts; unmounting makes every read an old one.
  const latestRead = useRef(0);

  const refresh = useCallback(async () => {
    latestRead.current += 1;
    const current = latestRead.current;
    const next = await readSpace();
    if (current === latestRead.current) setRead(next);
  }, []);

  useEffect(() => {
    void refresh();
    // The user may leave to free disk space and come back.
    window.addEventListener("focus", refresh);
    return () => {
      latestRead.current += 1;
      window.removeEventListener("focus", refresh);
    };
  }, [refresh]);

  return {
    space: read.kind === "ready" ? read.space : null,
    hasError: read.kind === "failed",
    retry: refresh,
  };
};

/** How much free disk space converting now needs, and how much there is. */
export const DatabaseConversionSpaceNote = () => {
  const { t } = useTranslation();
  const { space, hasError, retry } = useConversionSpace();

  if (hasError) {
    return (
      <LoadFailure
        message={t("databaseConversionPrompt.space.failed")}
        onRetry={retry}
      />
    );
  }
  if (space === null) {
    return (
      <p className="text-sm text-muted-foreground">
        {t("databaseConversionPrompt.space.loading")}
      </p>
    );
  }

  const { requiredBytes, availableBytes } = space;
  return (
    <div className="space-y-1 text-sm">
      <p>
        {t("databaseConversionPrompt.space.summary", {
          required: formatSize(requiredBytes),
          available: formatSize(availableBytes),
        })}
      </p>
      {availableBytes < requiredBytes && (
        <p className="text-red-600 dark:text-red-400">
          {t("databaseConversionPrompt.space.insufficient")}
        </p>
      )}
    </div>
  );
};
