import { useAtomValue } from "jotai";
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { ActionFailure } from "@/components/ActionFailure";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  useCloseHardwareChangeDialog,
  useCloseHardwareChangeOpening,
  useOpenHardwareChangeDialog,
  useRefreshAfterHardwareChangeWrite,
  useRefreshHardwareChanges,
} from "@/features/hardware/insights/cooling/hooks/useHardwareChangeDialog";
import { deleteConsequence } from "@/features/hardware/insights/cooling/model/baselinePeriods";
import {
  formatHardwareChangeDate,
  HARDWARE_CHANGE_PARTS,
  hardwareChangeDateState,
} from "@/features/hardware/insights/cooling/model/hardwareChanges";
import { coolingBaselinePeriodsAtom } from "@/features/hardware/store/coolingReads";
import {
  type HardwareChangeDialogTarget,
  hardwareChangeDialogAtom,
  hardwareChangesAtom,
} from "@/features/hardware/store/hardwareChanges";
import { cn } from "@/lib/utils";
import {
  commands,
  type HardwareChange_Serialize as HardwareChange,
  type HardwareChangePart,
  type HardwareChangeWriteOutcome,
} from "@/rspc/bindings";
import { isError } from "@/types/result";

type Available = {
  earliestDate: string;
  latestDate: string;
  changes: HardwareChange[];
};

/** Why the last save or delete did not happen, as translated copy keys. */
type WriteFailure =
  "saveFailed" | "deleteFailed" | "notFound" | "needsNativeDatabase";

const PREFIX = "pages.insights.cooling.hardwareChange";

/**
 * The record and edit dialog for a Hardware Change (#2543). Opened by the
 * toolbar button (a new record) or by a timeline marker (that record). A
 * record whose marker no timeline window shows, including one that aged out
 * of the recordable dates, is reached by choosing its date in a new record
 * and opening it from there. The rules are Core's; the dialog only shows
 * them before saving:
 *
 * - at least one part;
 * - a date from the oldest kept cooling day to today;
 * - a new record on a date that already has one adds its parts to that
 *   record, with the existing parts shown checked;
 * - an edit onto another record's date is a field error and Save stays
 *   disabled, because merging would delete a record nobody asked to delete.
 *
 * Fields the user has not touched follow the latest read (the default date,
 * the note of the record a new one adds to); touched fields keep the user's
 * value across re-reads.
 */
export const HardwareChangeDialog = () => {
  const opening = useAtomValue(hardwareChangeDialogAtom);
  const close = useCloseHardwareChangeDialog();
  const closeOpening = useCloseHardwareChangeOpening();
  const state = useAtomValue(hardwareChangesAtom);
  const available =
    state.kind === "ready" && state.data.kind === "available"
      ? state.data
      : null;
  // A re-read that fails, or is retried, keeps the open draft on the last
  // records read. Records that answer they need the native database close
  // it, because no write could land.
  const [lastAvailable, setLastAvailable] = useState(available);
  if (available != null && available !== lastAvailable) {
    setLastAvailable(available);
  }
  const shown = state.kind === "ready" ? available : lastAvailable;

  return (
    <Dialog
      open={opening != null && shown != null}
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      {opening != null && shown != null && (
        <HardwareChangeForm
          // A fresh form per opening, so no field outlives its dialog.
          key={opening.opening}
          target={opening.target}
          available={shown}
          onCancel={close}
          onSaved={() => closeOpening(opening.opening)}
        />
      )}
    </Dialog>
  );
};

/**
 * What deleting the change on `date` does (#2544). When it starts the
 * current Baseline Period, the present goes back to the period before it,
 * with the baseline that period pinned (said without the window while the
 * periods are not read or that period never established one). When a later
 * change starts the current period, the current baseline stays and only the
 * two earlier periods join. Either way its before/after comparison goes.
 */
const DeleteConsequence = ({
  date,
  available,
}: {
  date: string;
  available: Available;
}) => {
  const { t } = useTranslation();
  const periodsState = useAtomValue(coolingBaselinePeriodsAtom);
  const consequence = deleteConsequence(
    periodsState.kind === "ready" ? periodsState.data : null,
    available.changes,
    date,
    // Core's today: the latest date a change can be recorded for.
    available.latestDate,
  );
  return (
    <p
      className="text-xs text-muted-foreground"
      data-testid="hardware-change-delete-consequence"
    >
      {consequence.kind === "earlier"
        ? t(`${PREFIX}.dialog.deleteConsequenceEarlier`)
        : consequence.before == null
          ? t(`${PREFIX}.dialog.deleteConsequenceNoBaseline`)
          : t(`${PREFIX}.dialog.deleteConsequence`, {
              start: formatHardwareChangeDate(
                consequence.before.windowStartDate,
              ),
              end: formatHardwareChangeDate(consequence.before.windowEndDate),
            })}
    </p>
  );
};

const HardwareChangeForm = ({
  target,
  available,
  onCancel,
  onSaved,
}: {
  target: HardwareChangeDialogTarget;
  available: Available;
  onCancel: () => void;
  onSaved: () => void;
}) => {
  const { t } = useTranslation();
  const refresh = useRefreshHardwareChanges();
  const refreshAfterWrite = useRefreshAfterHardwareChangeWrite();
  const open = useOpenHardwareChangeDialog();
  const ids = {
    date: useId(),
    dateMessage: useId(),
    note: useId(),
  };

  const original = target.mode === "edit" ? target.change : null;

  // `null` until the user picks a date or writes a note: until then the
  // field shows what the latest read says.
  const [chosenDate, setChosenDate] = useState<string | null>(null);
  const [writtenNote, setWrittenNote] = useState<string | null>(null);
  const [selected, setSelected] = useState<ReadonlySet<HardwareChangePart>>(
    () => new Set(original?.parts ?? []),
  );
  const [pending, setPending] = useState(false);
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const [failure, setFailure] = useState<WriteFailure | null>(null);
  // A rejection Core answered with, shown on the date field until the date
  // changes. Covers a record another write added since the list was read.
  const [rejectedDate, setRejectedDate] = useState<{
    date: string;
    outcome: "dateTaken" | "dateOutOfRange";
  } | null>(null);

  const date = chosenDate ?? original?.date ?? available.latestDate;
  const dateState = hardwareChangeDateState(
    date,
    available,
    available.changes,
    original?.date ?? null,
  );
  // Adding to an existing record keeps its note unless the user wrote one:
  // the note the dialog saves replaces the record's note.
  const note =
    writtenNote ??
    original?.note ??
    (dateState.kind === "adds" ? (dateState.existing.note ?? "") : "");
  // Another record on the chosen date, which a new record can open instead.
  const openable =
    original == null &&
    (dateState.kind === "adds" || dateState.kind === "outOfRange")
      ? dateState.existing
      : null;
  // Records Core still lists can be older than the recordable dates; the
  // field reaches back to them so they can be opened.
  const earliestSelectable =
    available.changes[0] != null &&
    available.changes[0].date < available.earliestDate
      ? available.changes[0].date
      : available.earliestDate;
  const existingParts =
    dateState.kind === "adds" ? new Set(dateState.existing.parts) : null;
  const parts = HARDWARE_CHANGE_PARTS.filter(
    (part) => selected.has(part) || existingParts?.has(part),
  );
  const coreRejection =
    rejectedDate?.date === date ? rejectedDate.outcome : null;
  const dateBlocked =
    dateState.kind === "outOfRange" ||
    dateState.kind === "taken" ||
    coreRejection != null;
  const canSave = !pending && !dateBlocked && parts.length > 0;

  const partList = (change: HardwareChange) =>
    change.parts.map((part) => t(`${PREFIX}.parts.${part}`)).join(", ");

  const changeDate = (next: string) => {
    setChosenDate(next);
    setFailure(null);
  };

  const togglePart = (part: HardwareChangePart, checked: boolean) => {
    setFailure(null);
    setSelected((current) => {
      const next = new Set(current);
      if (checked) next.add(part);
      else next.delete(part);
      return next;
    });
  };

  const settle = (
    outcome: HardwareChangeWriteOutcome,
    failed: "saveFailed" | "deleteFailed",
  ) => {
    switch (outcome) {
      case "saved":
        refreshAfterWrite();
        onSaved();
        return;
      case "dateTaken":
      case "dateOutOfRange":
        setRejectedDate({ date, outcome });
        refresh();
        return;
      case "notFound":
      case "needsNativeDatabase":
        setFailure(outcome);
        refresh();
        return;
      default:
        setFailure(failed);
    }
  };

  const save = async () => {
    if (!canSave) return;
    setPending(true);
    setFailure(null);
    const change: HardwareChange = {
      date,
      parts,
      note: note.trim() === "" ? null : note,
    };
    try {
      const result =
        original == null
          ? await commands.recordHardwareChange(change)
          : await commands.updateHardwareChange(original.date, change);
      if (isError(result)) {
        throw new Error(`Failed to save hardware change: ${result.error}`);
      }
      settle(result.data, "saveFailed");
    } catch (error) {
      console.error(error);
      setFailure("saveFailed");
    } finally {
      setPending(false);
    }
  };

  const remove = async () => {
    if (original == null) return;
    setPending(true);
    setFailure(null);
    try {
      const result = await commands.deleteHardwareChange(original.date);
      if (isError(result)) {
        throw new Error(`Failed to delete hardware change: ${result.error}`);
      }
      settle(result.data, "deleteFailed");
    } catch (error) {
      console.error(error);
      setFailure("deleteFailed");
    } finally {
      setPending(false);
      setConfirmingDelete(false);
    }
  };

  const dateMessage =
    dateState.kind === "outOfRange" || coreRejection === "dateOutOfRange"
      ? {
          tone: "error" as const,
          text: t(`${PREFIX}.dialog.dateOutOfRange`, {
            earliest: formatHardwareChangeDate(available.earliestDate),
            latest: formatHardwareChangeDate(available.latestDate),
          }),
        }
      : dateState.kind === "taken" || coreRejection === "dateTaken"
        ? {
            tone: "error" as const,
            text: t(`${PREFIX}.dialog.dateTaken`, {
              date: formatHardwareChangeDate(date),
              parts:
                dateState.kind === "taken" ? partList(dateState.existing) : "",
            }),
          }
        : dateState.kind === "adds"
          ? {
              tone: "info" as const,
              text: t(`${PREFIX}.dialog.addsToExisting`, {
                date: formatHardwareChangeDate(date),
                parts: partList(dateState.existing),
              }),
            }
          : null;

  return (
    <DialogContent className="max-w-md" data-testid="hardware-change-dialog">
      <DialogHeader>
        <DialogTitle>
          {t(
            original == null
              ? `${PREFIX}.dialog.recordTitle`
              : `${PREFIX}.dialog.editTitle`,
          )}
        </DialogTitle>
        <DialogDescription>
          {t(`${PREFIX}.dialog.consequence`)}
        </DialogDescription>
      </DialogHeader>

      <form
        className="grid gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          void save();
        }}
      >
        <div className="grid gap-1.5">
          <Label htmlFor={ids.date}>{t(`${PREFIX}.dialog.date`)}</Label>
          <Input
            id={ids.date}
            type="date"
            value={date}
            min={earliestSelectable}
            max={available.latestDate}
            required
            aria-invalid={dateMessage?.tone === "error" ? true : undefined}
            aria-describedby={dateMessage == null ? undefined : ids.dateMessage}
            onChange={(event) => changeDate(event.target.value)}
            data-testid="hardware-change-date"
          />
          {dateMessage != null && (
            <p
              id={ids.dateMessage}
              className={cn(
                "text-sm",
                dateMessage.tone === "error"
                  ? "text-destructive"
                  : "text-muted-foreground",
              )}
              data-testid={`hardware-change-date-${dateMessage.tone}`}
            >
              {dateMessage.text}
            </p>
          )}
          {openable != null && (
            <Button
              type="button"
              variant="link"
              size="sm"
              className="h-auto justify-self-start p-0"
              onClick={() => open({ mode: "edit", change: openable })}
              data-testid="hardware-change-edit-existing"
            >
              {t(`${PREFIX}.dialog.editExisting`)}
            </Button>
          )}
        </div>

        <fieldset className="grid gap-2">
          <legend className="mb-1.5 text-sm font-medium">
            {t(`${PREFIX}.dialog.parts`)}
          </legend>
          <div className="grid grid-cols-2 gap-x-4 gap-y-2">
            {HARDWARE_CHANGE_PARTS.map((part) => {
              const kept = existingParts?.has(part) ?? false;
              return (
                <Label
                  key={part}
                  className="flex items-center gap-2 font-normal"
                >
                  <Checkbox
                    checked={kept || selected.has(part)}
                    disabled={kept}
                    onCheckedChange={(checked) =>
                      togglePart(part, checked === true)
                    }
                    data-testid={`hardware-change-part-${part}`}
                  />
                  {t(`${PREFIX}.parts.${part}`)}
                </Label>
              );
            })}
          </div>
          <p className="text-xs text-muted-foreground">
            {t(`${PREFIX}.dialog.partsHint`)}
          </p>
        </fieldset>

        <div className="grid gap-1.5">
          <Label htmlFor={ids.note}>{t(`${PREFIX}.dialog.note`)}</Label>
          <textarea
            id={ids.note}
            rows={2}
            value={note}
            placeholder={t(`${PREFIX}.dialog.notePlaceholder`)}
            onChange={(event) => setWrittenNote(event.target.value)}
            className="w-full min-w-0 resize-none rounded-md border border-muted-foreground/50 bg-background px-3 py-2 text-sm shadow-xs outline-none placeholder:text-muted-foreground hover:border-foreground/40 focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 dark:border-input dark:bg-input/30"
            data-testid="hardware-change-note"
          />
        </div>

        {failure != null && (
          <ActionFailure message={t(`${PREFIX}.dialog.${failure}`)} />
        )}

        {confirmingDelete && original != null ? (
          <div
            className="grid gap-3 rounded-md border border-destructive/40 p-3"
            data-testid="hardware-change-delete-confirm"
          >
            <p className="text-sm">
              {t(`${PREFIX}.dialog.deleteConfirm`, {
                date: formatHardwareChangeDate(original.date),
              })}
            </p>
            <DeleteConsequence date={original.date} available={available} />
            <div className="flex justify-end gap-2">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={pending}
                onClick={() => setConfirmingDelete(false)}
              >
                {t(`${PREFIX}.dialog.cancel`)}
              </Button>
              <Button
                type="button"
                variant="destructive"
                size="sm"
                disabled={pending}
                onClick={() => void remove()}
              >
                {t(`${PREFIX}.dialog.deleteConfirmButton`)}
              </Button>
            </div>
          </div>
        ) : (
          <DialogFooter className="gap-2 sm:justify-between">
            {original != null ? (
              <Button
                type="button"
                variant="ghost"
                className="text-destructive"
                disabled={pending}
                onClick={() => setConfirmingDelete(true)}
              >
                {t(`${PREFIX}.dialog.delete`)}
              </Button>
            ) : (
              <span />
            )}
            <div className="flex gap-2">
              <Button type="button" variant="outline" onClick={onCancel}>
                {t(`${PREFIX}.dialog.cancel`)}
              </Button>
              <Button type="submit" disabled={!canSave}>
                {t(`${PREFIX}.dialog.save`)}
              </Button>
            </div>
          </DialogFooter>
        )}
      </form>
    </DialogContent>
  );
};
