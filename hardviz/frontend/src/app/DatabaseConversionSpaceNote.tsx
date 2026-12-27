import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { formatBytes } from "@/lib/formatter";
import { commands, type DatabaseConversionSpace } from "@/rspc/bindings";
import { isError } from "@/types/result";

type SpaceRead =
  | { kind: "loading" }
  | { kind: "failed" }
  | { kind: "ready"; space: DatabaseConversionSpace };

const formatSize = (bytes: number) => formatBytes(bytes, 1).join(" ");

/** How much free disk space converting now needs, and how much there is. */
export const DatabaseConversionSpaceNote = () => {
  const { t } = useTranslation();
  const [read, setRead] = useState<SpaceRead>({ kind: "loading" });

  useEffect(() => {
    let isCancelled = false;
    const load = async () => {
      let next: SpaceRead = { kind: "failed" };
      try {
        const result = await commands.getDatabaseConversionSpace();
        if (isError(result)) {
          console.error("Failed to read the conversion space:", result.error);
        } else {
          next = { kind: "ready", space: result.data };
        }
      } catch (error) {
        console.error("Failed to read the conversion space:", error);
      }
      if (!isCancelled) setRead(next);
    };
    const refresh = () => void load();
    refresh();
    // The user may leave to free disk space and come back.
    window.addEventListener("focus", refresh);
    return () => {
      isCancelled = true;
      window.removeEventListener("focus", refresh);
    };
  }, []);

  if (read.kind === "loading") {
    return (
      <p className="text-sm text-muted-foreground">
        {t("databaseConversionPrompt.space.loading")}
      </p>
    );
  }
  if (read.kind === "failed") {
    return (
      <p className="text-sm text-muted-foreground">
        {t("databaseConversionPrompt.space.failed")}
      </p>
    );
  }

  const { requiredBytes, availableBytes } = read.space;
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
