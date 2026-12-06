import { useAtomValue } from "jotai";
import { Wrench } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useOpenHardwareChangeDialog } from "@/features/hardware/insights/cooling/hooks/useHardwareChangeDialog";
import { hardwareChangesAtom } from "@/features/hardware/store/hardwareChanges";

/**
 * The toolbar entry point for recording a Hardware Change, beside the
 * period select: the user records a change while looking at its effect.
 * Shown only once the records are readable, so it never offers a write the
 * native database cannot take; the notice below the timeline explains the
 * other states.
 */
export const HardwareChangeButton = () => {
  const { t } = useTranslation();
  const state = useAtomValue(hardwareChangesAtom);
  const openDialog = useOpenHardwareChangeDialog();

  if (state.kind !== "ready" || state.data.kind !== "available") {
    return null;
  }

  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      onClick={() => openDialog({ mode: "record" })}
      data-testid="hardware-change-record-button"
    >
      <Wrench className="size-4" aria-hidden="true" />
      {t("pages.insights.cooling.hardwareChange.recordButton")}
    </Button>
  );
};
