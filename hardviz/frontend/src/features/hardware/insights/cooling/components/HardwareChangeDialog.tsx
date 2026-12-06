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
  useOpenHardwareChangeDialog,
  useRefreshHardwareChanges,
} from "@/features/hardware/insights/cooling/hooks/useHardwareChangeDialog";
import {
  formatHardwareChangeDate,
  HARDWARE_CHANGE_PARTS,
  hardwareChangeDateState,
} from "@/features/hardware/insights/cooling/model/hardwareChanges";
import {
  type HardwareChangeDialogTarget,
  hardwareChangeDialogAtom,
  hardwareChangesAtom,
} from "@/features/hardware/store/hardwareChanges";
import { cn } from "@/lib/utils";
import {
  commands,
  type HardwareChange,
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
  | "saveFailed"
  | "deleteFailed"
  | "notFound"
  | "needsNativeDatabase";

const PREFIX = "pages.insights.cooling.hardwareChange";

/**
 * The record and edit dialog for a Hardware Change (#2543). Opened by the
 * toolbar button (a new record) or by a timeline marker (that record). A
 * record whose marker no timeline window shows is reached by choosing its
 * date in a new record and opening it from there. The rules are Core's; the
 * dialog only shows them before saving:
 *
 * - at least one part;
 * - a date from the oldest kept cooling day to today;
 * - a new record on a date that already has one adds its parts to that
 *   record, with the existing parts shown checked;
 * - an edit onto another record's date is a field error and Save stays
 *   disabled, because merging would delete a record nobody asked to delete.
 */
export const HardwareChangeDialog = () => {
  const target = useAtomValue(hardwareChangeDialogAtom);
  const close = useCloseHardwareChangeDialog();
  const state = useAtomValue(hardwareChangesAtom);
  const available =
    state.kind === "ready" && state.data.kind === "available"
      ? state.data
      : null;

  return (
    <Dialog
      open={target != null && available != null}
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      {target != null && available != null && (
        <HardwareChangeForm
          // A fresh form per opened record, so no field outlives its dialog.
          // A new record also restarts when the recordable dates move (the
          // re-read on open lands after local midnight), so it defaults to
          // the new today.
          key={
            target.mode === "edit"
              ? `edit:${target.change.date}`
              : `record:${available.latestDate}`
          }
          target={target}
          available={available}
          onClose={close}
        />
      )}
    </Dialog>
  );
};

const HardwareChangeForm = ({
  target,
  available,
  onClose,
}: {
  target: HardwareChangeDialogTarget;
  available: Available;
  onClose: () => void;
}) => {
  const { t } = useTranslation();
  const refresh = useRefreshHardwareChanges();
  const open = useOpenHardwareChangeDialog();
  const ids = {
    date: useId(),
    dateMessage: useId(),
    note: useId(),
  };

  const original = target.mode === "edit" ? target.change : null;
  const initialDate = original?.date ?? available.latestDate;
  const initialState = hardwareChangeDateState(
    initialDate,
    available,
    available.changes,
    original?.date ?? null,
  );

  const [date, setDate] = useState(initialDate);
  const [selected, setSelected] = useState<ReadonlySet<HardwareChangePart>>(
    () => new Set(original?.parts ?? []),
  );
  const [note, setNote] = useState(
    original?.note ??
      (initialState.kind === "adds" ? (initialState.existing.note ?? "") : ""),
  );
  const [noteEdited, setNoteEdited] = useState(false);
  const [pending, setPending] = useState(false);
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const [failure, setFailure] = useState<WriteFailure | null>(null);
  // A rejection Core answered with, shown on the date field until the date
  // changes. Covers a record another write added since the list was read.
  const [rejectedDate, setRejectedDate] = useState<{
    date: string;
    outcome: "dateTaken" | "dateOutOfRange";
  } | null>(null);

  const dateState = hardwareChangeDateState(
    date,
    available,
    available.changes,
    original?.date ?? null,
  );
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
    setDate(next);
    setFailure(null);
    const nextState = hardwareChangeDateState(
      next,
      available,
      available.changes,
      original?.date ?? null,
    );
    // Adding to an existing record keeps its note unless the user already
    // wrote one: the note the dialog saves replaces the record's note.
    if (!noteEdited && original == null) {
      setNote(nextState.kind === "adds" ? (nextState.existing.note ?? "") : "");
    }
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
        refresh();
        onClose();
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
            min={available.earliestDate}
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
          {dateState.kind === "adds" && (
            <Button
              type="button"
              variant="link"
              size="sm"
              className="h-auto justify-self-start p-0"
              onClick={() => open({ mode: "edit", change: dateState.existing })}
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
            onChange={(event) => {
              setNote(event.target.value);
              setNoteEdited(true);
            }}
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
              <Button type="button" variant="outline" onClick={onClose}>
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
