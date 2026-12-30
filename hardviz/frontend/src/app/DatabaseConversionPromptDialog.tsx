import { useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import {
  DatabaseConversionStateBody,
  showsDatabaseConversionNotice,
} from "@/features/settings/components/insights/DatabaseConversionStateBody";
import { useDatabaseConversion } from "@/features/settings/hooks/useDatabaseConversion";
import { useDatabaseConversionNoticeShown } from "@/features/settings/hooks/useDatabaseConversionNoticeShown";
import { DatabaseConversionSpaceNote } from "./DatabaseConversionSpaceNote";

type DatabaseConversionPromptDialogProps = {
  settingsLoaded?: boolean;
  onRequestChange?: (requested: boolean) => void;
  /** Another startup AlertDialog has the slot; stay hidden. */
  deferred?: boolean;
  onOpenChange?: (open: boolean) => void;
  /** Whether it is still unknown if this prompt will open on this launch. */
  onPendingChange?: (pending: boolean) => void;
};

/**
 * App-root, required step for the #2136 native database conversion: an
 * install still on SQLite must convert before using the app, because v2.0.0
 * can no longer read a SQLite archive (ADR 0025). It is required even while
 * Insights recording is off, since the stored history still has to move.
 *
 * The conversion still starts only from the user's click, never on its own
 * (DP-06). There is no "Later", and cancelling leads back to retry. The one
 * way past is a conversion that failed or could not start (a full disk, for
 * example): a fault the user may be unable to fix now must not lock them out
 * of the monitor. That lasts for this launch only and persists nothing, so
 * the next launch asks again. States that cannot be converted from here, such
 * as an unverified SQLite source, do not open this; Settings explains them.
 *
 * `deferred` hides this while another startup AlertDialog is open, so modals
 * never stack; App decides which ones count. Once offered it keeps requesting
 * its slot, so it returns after an interrupting close request is answered, and
 * a running conversion continues meanwhile. `onPendingChange` reports true until
 * the conversion state is known, so a dialog that yields to this one can wait
 * instead of opening first and being replaced.
 *
 * Renders the same in-place flow the Settings section does
 * (`DatabaseConversionStateBody`, driven by this component's own
 * `useDatabaseConversion` instance) - no forked state logic.
 */
export const DatabaseConversionPromptDialog = ({
  settingsLoaded = true,
  onRequestChange,
  deferred = false,
  onOpenChange,
  onPendingChange,
}: DatabaseConversionPromptDialogProps) => {
  const { t } = useTranslation();
  const titleRef = useRef<HTMLHeadingElement>(null);
  const conversion = useDatabaseConversion();
  const [noticeShown, , noticeShownPending] =
    useDatabaseConversionNoticeShown();
  const [open, setOpen] = useState(false);
  const [everOffered, setEverOffered] = useState(false);

  // Before paint, so App defers other dialogs in the same frame.
  useLayoutEffect(() => {
    onOpenChange?.(open);
  }, [open, onOpenChange]);

  const isInitialState =
    conversion.state.kind === "sqliteAuthoritative" ||
    conversion.state.kind === "conversionRecoverable";
  const isConverted = conversion.state.kind === "nativeAuthoritative";
  const isCancelled =
    conversion.state.kind === "actionRequired" &&
    conversion.state.reason === "conversionCancelled";
  const isRetryable =
    isCancelled ||
    (conversion.state.kind === "actionRequired" &&
      conversion.state.reason === "conversionFailed");
  // The app keeps a cancelled attempt until it quits, so a page that reloads
  // starts from it, and still has to ask.
  const wouldOpen = settingsLoaded && (isInitialState || isCancelled);
  const eligible = wouldOpen && !deferred;

  useLayoutEffect(() => {
    onRequestChange?.(open || (wouldOpen && !everOffered));
  }, [open, wouldOpen, everOffered, onRequestChange]);

  // Opens once, in the same render that first finds it eligible, so there is
  // no commit where a dialog that yields to this one sees it as not pending
  // and not yet open.
  if (!everOffered && eligible) {
    setOpen(true);
    setEverOffered(true);
  }

  // Pending until the state is known, and also while this prompt will open
  // once it is no longer deferred.
  const pending = !conversion.settled || (wouldOpen && !everOffered);
  useLayoutEffect(() => {
    onPendingChange?.(pending);
  }, [pending, onPendingChange]);

  const close = () => setOpen(false);

  // A cancellation is the user's own choice, not a failure, so it does not
  // open the way past the required step.
  const cannotConvertNow =
    (conversion.state.kind === "actionRequired" && !isCancelled) ||
    (isInitialState && conversion.error !== null);
  // `nativeAuthoritative`'s only other exit is the completion notice's own
  // two buttons - but the notice does not render every time this state is
  // reached: `justCompleted` may already be false (this dialog observed
  // the transition in an earlier render this session and already
  // acknowledged it, or never observed it at all - e.g. the state was
  // already `nativeAuthoritative` the first time this mount polled), or
  // the "already shown" flag may already be `true` from a previous
  // session. Without a fallback here, a user who reaches this state any
  // way other than watching the notice appear would have no button at
  // all - `useDatabaseConversion`'s own `start()` now also primes its
  // completion detection for a conversion that finishes before this
  // dialog observes an intermediate `converting` poll, but that only
  // narrows the gap, it doesn't close every path into this state without
  // `justCompleted`. `showsDatabaseConversionNotice` is the exact
  // question `DatabaseConversionStateBody` answers internally to decide
  // whether to render the notice; asking it here rather than re-deriving
  // the condition keeps the two in agreement.
  const isNativeWithoutNotice =
    isConverted &&
    !showsDatabaseConversionNotice(
      conversion.state,
      conversion.justCompleted,
      noticeShown,
      noticeShownPending,
    );

  // Paired with this state's own primary action (Convert/Retry/Cancel) in
  // one footer row by `DatabaseConversionStateBody` - see its own
  // `footerSecondaryAction` documentation. `converting` intentionally has
  // none: Cancel sits alone in its footer row. Completion normally has
  // none either - the completion notice's own two buttons are its own
  // row - except the `isNativeWithoutNotice` fallback above.
  const footerSecondaryAction = cannotConvertNow ? (
    <Button type="button" variant="outline" onClick={close}>
      {t("databaseConversionPrompt.continueForNow")}
    </Button>
  ) : isNativeWithoutNotice ? (
    <Button type="button" variant="outline" onClick={close}>
      {t("databaseConversionPrompt.done")}
    </Button>
  ) : undefined;

  return (
    <AlertDialog open={open && !deferred}>
      {/* Radix moves focus only to an AlertDialogCancel, and this required step
          has none. Without this, focus stays on the app behind the dialog. */}
      <AlertDialogContent
        className="max-h-[85vh] overflow-y-auto text-foreground"
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          titleRef.current?.focus();
        }}
      >
        <AlertDialogHeader>
          <AlertDialogTitle
            ref={titleRef}
            tabIndex={-1}
            className="outline-none"
          >
            {t(
              isConverted
                ? "databaseConversionPrompt.completedTitle"
                : "databaseConversionPrompt.title",
            )}
          </AlertDialogTitle>
          <AlertDialogDescription>
            {t(
              isConverted
                ? "databaseConversionPrompt.completedDescription"
                : "databaseConversionPrompt.description",
            )}
          </AlertDialogDescription>
        </AlertDialogHeader>

        {(isInitialState || isRetryable) && <DatabaseConversionSpaceNote />}

        <DatabaseConversionStateBody
          {...conversion}
          onCompleted={close}
          layout="footer"
          footerSecondaryAction={footerSecondaryAction}
        />
      </AlertDialogContent>
    </AlertDialog>
  );
};
