import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DatabaseConversionState } from "@/rspc/bindings";

const mockStart = vi.fn();
const mockCancel = vi.fn();
const mockAcknowledgeCompletion = vi.fn();
const mockSetHardwareArchiveRetentionDays = vi.fn();
const mockSetNoticeShown = vi.fn(async () => {});

let mockState: DatabaseConversionState = { kind: "notSupported" };
let mockSettled = true;
let mockError: string | null = null;
let mockJustCompleted = false;
let mockHardwareArchiveEnabled = true;
let mockNoticeShown = false;
let mockNoticeShownPending = false;

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) => {
      if (options && "days" in options) {
        return `${key}:${options["days"]}`;
      }
      if (options && "required" in options) {
        return `${key}:${options["required"]}:${options["available"]}`;
      }
      if (options && "step" in options) {
        return `${key}:${options["step"]}`;
      }
      return key;
    },
  }),
}));

vi.mock("@/features/settings/hooks/useDatabaseConversion", () => ({
  useDatabaseConversion: () => ({
    state: mockState,
    settled: mockSettled,
    error: mockError,
    start: mockStart,
    recover: vi.fn(async () => true),
    cancel: mockCancel,
    justCompleted: mockJustCompleted,
    acknowledgeCompletion: mockAcknowledgeCompletion,
  }),
}));

vi.mock("@/hooks/settings/useSettingsAtom", () => ({
  useSettingsAtom: () => ({
    settings: {
      hardwareArchive: {
        enabled: mockHardwareArchiveEnabled,
        retentionDays: 30,
      },
    },
    setHardwareArchiveRetentionDays: mockSetHardwareArchiveRetentionDays,
  }),
}));

vi.mock("@/features/settings/hooks/useDatabaseConversionNoticeShown", () => ({
  useDatabaseConversionNoticeShown: () => [
    mockNoticeShown,
    mockSetNoticeShown,
    mockNoticeShownPending,
  ],
}));

let mockReminderDue = true;
let mockReminderPending = false;
const mockAnswerReminder = vi.fn();
vi.mock("./useDatabaseConversionReminder", () => ({
  useDatabaseConversionReminder: () => ({
    due: mockReminderDue,
    pending: mockReminderPending,
    answer: () => {
      mockReminderDue = false;
      mockAnswerReminder();
    },
  }),
}));

const mockGetSpace = vi.fn();
vi.mock("@/rspc/bindings", () => ({
  commands: { getDatabaseConversionSpace: () => mockGetSpace() },
}));

import { DatabaseConversionPromptDialog } from "./DatabaseConversionPromptDialog";

describe("DatabaseConversionPromptDialog", () => {
  afterEach(cleanup);

  beforeEach(() => {
    vi.clearAllMocks();
    mockState = { kind: "notSupported" };
    mockError = null;
    mockJustCompleted = false;
    mockSettled = true;
    mockHardwareArchiveEnabled = true;
    mockNoticeShown = false;
    mockNoticeShownPending = false;
    mockReminderDue = true;
    mockReminderPending = false;
    // Never settles, so tests that do not look at it get no late update.
    mockGetSpace.mockReturnValue(new Promise(() => {}));
    mockSetNoticeShown.mockImplementation(async () => {});
  });

  it("stays hidden when the build does not support conversion", () => {
    mockState = { kind: "notSupported" };
    render(<DatabaseConversionPromptDialog />);

    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("stays hidden once native is already authoritative", () => {
    mockState = { kind: "nativeAuthoritative" };
    render(<DatabaseConversionPromptDialog />);

    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  // #2269: after "Continue Anyway" on the startup compatibility dialog the
  // source cannot be converted this session, so the prompt must not offer it.
  it("stays hidden when startup could not verify the SQLite source", () => {
    mockState = {
      kind: "actionRequired",
      reason: "sqliteSourceUnverified",
      diagnostic: "IncompatibleVersion",
    };
    render(<DatabaseConversionPromptDialog />);

    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("appears even while Insights recording is disabled", () => {
    mockState = { kind: "sqliteAuthoritative" };
    mockHardwareArchiveEnabled = false;
    render(<DatabaseConversionPromptDialog />);

    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
  });

  it.each([
    { kind: "sqliteAuthoritative" },
    { kind: "conversionRecoverable", resumable: true },
  ] as DatabaseConversionState[])(
    "offers Convert and Later, and closes only through a button, for %o",
    (state) => {
      mockState = state;
      render(<DatabaseConversionPromptDialog />);

      expect(screen.getByRole("alertdialog")).toBeInTheDocument();
      expect(
        screen.getByText("databaseConversionPrompt.title"),
      ).toBeInTheDocument();
      expect(
        screen.getByText("pages.settings.insights.databaseConversion.convert"),
      ).toBeInTheDocument();
      expect(
        screen.getByText("databaseConversionPrompt.later"),
      ).toBeInTheDocument();

      fireEvent.keyDown(screen.getByRole("alertdialog"), { key: "Escape" });
      expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    },
  );

  it.each(["conversionFailed", "conversionCancelled"])(
    "reminds again a week after %s was put off",
    (reason) => {
      mockState = { kind: "actionRequired", reason, diagnostic: "detail" };
      mockReminderDue = false;
      const { rerender } = render(<DatabaseConversionPromptDialog />);
      expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();

      mockReminderDue = true;
      rerender(<DatabaseConversionPromptDialog />);
      expect(screen.getByRole("alertdialog")).toBeInTheDocument();
      expect(
        screen.getByText("databaseConversionPrompt.space.loading"),
      ).toBeInTheDocument();
    },
  );

  it("stays hidden until the reminder is due, then opens", () => {
    mockState = { kind: "sqliteAuthoritative" };
    mockReminderDue = false;
    const { rerender } = render(<DatabaseConversionPromptDialog />);
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();

    mockReminderDue = true;
    rerender(<DatabaseConversionPromptDialog />);
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
  });

  it("Later closes it, records the answer and gives up the slot", () => {
    mockState = { kind: "sqliteAuthoritative" };
    const onRequestChange = vi.fn();
    render(
      <DatabaseConversionPromptDialog onRequestChange={onRequestChange} />,
    );

    fireEvent.click(screen.getByText("databaseConversionPrompt.later"));

    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(mockAnswerReminder).toHaveBeenCalledTimes(1);
    expect(mockStart).not.toHaveBeenCalled();
    expect(onRequestChange).toHaveBeenLastCalledWith(false);
  });

  it("shows the space needed, and warns when the disk has less", async () => {
    mockState = { kind: "sqliteAuthoritative" };
    mockGetSpace.mockResolvedValue({
      status: "ok",
      data: { requiredBytes: 3 * 1024 ** 3, availableBytes: 1024 ** 3 },
    });
    render(<DatabaseConversionPromptDialog />);

    expect(
      await screen.findByText(
        "databaseConversionPrompt.space.summary:3 GB:1 GB",
      ),
    ).toBeInTheDocument();
    expect(
      screen.getByText("databaseConversionPrompt.space.insufficient"),
    ).toBeInTheDocument();

    // The user frees space and returns to the window.
    mockGetSpace.mockResolvedValue({
      status: "ok",
      data: { requiredBytes: 3 * 1024 ** 3, availableBytes: 5 * 1024 ** 3 },
    });
    fireEvent.focus(window);
    expect(
      await screen.findByText(
        "databaseConversionPrompt.space.summary:3 GB:5 GB",
      ),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("databaseConversionPrompt.space.insufficient"),
    ).not.toBeInTheDocument();
  });

  it("says so when the space needed could not be read", async () => {
    mockState = { kind: "sqliteAuthoritative" };
    mockGetSpace.mockResolvedValue({ status: "error", error: "no source" });
    vi.spyOn(console, "error").mockImplementationOnce(() => {});
    render(<DatabaseConversionPromptDialog />);

    expect(
      await screen.findByText("databaseConversionPrompt.space.failed"),
    ).toBeInTheDocument();

    mockGetSpace.mockResolvedValue({
      status: "ok",
      data: { requiredBytes: 3 * 1024 ** 3, availableBytes: 5 * 1024 ** 3 },
    });
    fireEvent.click(screen.getByRole("button", { name: "shared.retry" }));
    expect(
      await screen.findByText(
        "databaseConversionPrompt.space.summary:3 GB:5 GB",
      ),
    ).toBeInTheDocument();
  });

  it("keeps the newest space figures when an older read finishes later", async () => {
    mockState = { kind: "sqliteAuthoritative" };
    const space = (available: number) => ({
      status: "ok",
      data: {
        requiredBytes: 3 * 1024 ** 3,
        availableBytes: available * 1024 ** 3,
      },
    });
    let finishFirst: (value: unknown) => void = () => {};
    mockGetSpace
      .mockReturnValueOnce(
        new Promise((resolve) => {
          finishFirst = resolve;
        }),
      )
      .mockResolvedValueOnce(space(1));
    render(<DatabaseConversionPromptDialog />);
    fireEvent.focus(window);
    await screen.findByText("databaseConversionPrompt.space.summary:3 GB:1 GB");

    await act(async () => finishFirst(space(5)));
    expect(
      screen.getByText("databaseConversionPrompt.space.summary:3 GB:1 GB"),
    ).toBeInTheDocument();
  });

  it("reports when the startup prompt opens and closes", () => {
    mockState = { kind: "sqliteAuthoritative" };
    const onOpenChange = vi.fn();

    const { rerender } = render(
      <DatabaseConversionPromptDialog onOpenChange={onOpenChange} />,
    );

    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    expect(onOpenChange).toHaveBeenLastCalledWith(true);

    mockState = { kind: "nativeAuthoritative" };
    rerender(<DatabaseConversionPromptDialog onOpenChange={onOpenChange} />);
    fireEvent.click(screen.getByText("databaseConversionPrompt.done"));
    expect(onOpenChange).toHaveBeenLastCalledWith(false);
  });

  it("reports pending until the conversion state is known", () => {
    mockSettled = false;
    const onPendingChange = vi.fn();
    const { rerender } = render(
      <DatabaseConversionPromptDialog onPendingChange={onPendingChange} />,
    );
    expect(onPendingChange).toHaveBeenLastCalledWith(true);

    mockSettled = true;
    rerender(
      <DatabaseConversionPromptDialog onPendingChange={onPendingChange} />,
    );
    expect(onPendingChange).toHaveBeenLastCalledWith(false);
  });

  it("reports pending until the last answer is known", () => {
    mockState = { kind: "sqliteAuthoritative" };
    mockReminderDue = false;
    mockReminderPending = true;
    const onPendingChange = vi.fn();
    render(
      <DatabaseConversionPromptDialog onPendingChange={onPendingChange} />,
    );
    expect(onPendingChange).toHaveBeenLastCalledWith(true);
  });

  it("stays pending while it will open but is still held back", () => {
    mockState = { kind: "sqliteAuthoritative" };
    const onPendingChange = vi.fn();
    const { rerender } = render(
      <DatabaseConversionPromptDialog
        deferred
        onPendingChange={onPendingChange}
      />,
    );
    expect(onPendingChange).toHaveBeenLastCalledWith(true);

    rerender(
      <DatabaseConversionPromptDialog
        deferred={false}
        onPendingChange={onPendingChange}
      />,
    );
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    expect(onPendingChange).toHaveBeenLastCalledWith(false);
  });

  it("waits while another startup dialog is open and shows after it closes", () => {
    mockState = { kind: "sqliteAuthoritative" };
    const { rerender } = render(<DatabaseConversionPromptDialog deferred />);

    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();

    rerender(<DatabaseConversionPromptDialog deferred={false} />);
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
  });

  it("hides while deferred and returns afterwards, still requesting its slot", () => {
    mockState = { kind: "sqliteAuthoritative" };
    const onRequestChange = vi.fn();
    const { rerender } = render(
      <DatabaseConversionPromptDialog onRequestChange={onRequestChange} />,
    );
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();

    rerender(
      <DatabaseConversionPromptDialog
        deferred
        onRequestChange={onRequestChange}
      />,
    );
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(onRequestChange).toHaveBeenLastCalledWith(true);

    rerender(
      <DatabaseConversionPromptDialog onRequestChange={onRequestChange} />,
    );
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
  });

  it("moves keyboard focus onto its title whenever it opens", () => {
    mockState = { kind: "sqliteAuthoritative" };
    const { rerender } = render(<DatabaseConversionPromptDialog />);
    expect(screen.getByText("databaseConversionPrompt.title")).toHaveFocus();

    rerender(<DatabaseConversionPromptDialog deferred />);
    rerender(<DatabaseConversionPromptDialog />);
    expect(screen.getByText("databaseConversionPrompt.title")).toHaveFocus();
  });

  it("puts Later and Try Again in the same footer row after a failure", () => {
    mockState = { kind: "sqliteAuthoritative" };
    const { rerender } = render(<DatabaseConversionPromptDialog />);

    mockState = {
      kind: "actionRequired",
      reason: "conversionFailed",
      diagnostic: "detail",
    };
    rerender(<DatabaseConversionPromptDialog />);

    const proceed = screen.getByText("databaseConversionPrompt.later");
    const retry = screen.getByText(
      "pages.settings.insights.databaseConversion.retry",
    );
    expect(proceed.closest('[data-slot="alert-dialog-footer"]')).toBe(
      retry.closest('[data-slot="alert-dialog-footer"]'),
    );
  });

  it("puts Cancel alone in a footer row while converting", () => {
    mockState = { kind: "sqliteAuthoritative" };
    const { rerender } = render(<DatabaseConversionPromptDialog />);

    mockState = { kind: "converting", step: "preflight" };
    rerender(<DatabaseConversionPromptDialog />);

    const cancel = screen.getByText(
      "pages.settings.insights.databaseConversion.cancel",
    );
    const footer = cancel.closest('[data-slot="alert-dialog-footer"]');
    expect(footer).not.toBeNull();
    expect(screen.getAllByRole("button")).toHaveLength(1);
  });

  it("Convert now calls start()", () => {
    mockState = { kind: "sqliteAuthoritative" };
    render(<DatabaseConversionPromptDialog />);

    fireEvent.click(
      screen.getByText("pages.settings.insights.databaseConversion.convert"),
    );

    expect(mockStart).toHaveBeenCalledTimes(1);
  });

  it("stays open through converting, showing progress and Cancel", () => {
    mockState = { kind: "sqliteAuthoritative" };
    const { rerender } = render(<DatabaseConversionPromptDialog />);
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();

    mockState = { kind: "converting", step: "reconciling" };
    rerender(<DatabaseConversionPromptDialog />);

    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    expect(
      screen.getByText(
        "pages.settings.insights.databaseConversion.converting:pages.settings.insights.databaseConversion.step.reconciling",
      ),
    ).toBeInTheDocument();

    fireEvent.click(
      screen.getByText("pages.settings.insights.databaseConversion.cancel"),
    );
    expect(mockCancel).toHaveBeenCalledTimes(1);
  });

  it("stays open after a failure, offering retry and a way to continue", () => {
    mockState = { kind: "sqliteAuthoritative" };
    const { rerender } = render(<DatabaseConversionPromptDialog />);

    mockState = {
      kind: "actionRequired",
      reason: "conversionFailed",
      diagnostic: "ConversionFailed { step: Reconciling }",
    };
    rerender(<DatabaseConversionPromptDialog />);

    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    expect(
      screen.getByText(
        "pages.settings.insights.databaseConversion.actionRequired.conversionFailed",
      ),
    ).toBeInTheDocument();
    expect(
      screen.getByText("pages.settings.insights.databaseConversion.retry"),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByText("databaseConversionPrompt.later"));
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("offers Later beside retry after a cancellation", () => {
    mockState = { kind: "sqliteAuthoritative" };
    const { rerender } = render(<DatabaseConversionPromptDialog />);

    mockState = {
      kind: "actionRequired",
      reason: "conversionCancelled",
      diagnostic: "detail",
    };
    rerender(<DatabaseConversionPromptDialog />);

    expect(
      screen.getByText("pages.settings.insights.databaseConversion.retry"),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByText("databaseConversionPrompt.later"));
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("lets the user continue when the conversion could not be started", () => {
    mockState = { kind: "sqliteAuthoritative" };
    mockError = "the database producer event bus is not ready yet";
    render(<DatabaseConversionPromptDialog />);

    fireEvent.click(screen.getByText("databaseConversionPrompt.later"));
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("stays open on completion, showing the one-time notice, then closes when dismissed", async () => {
    mockState = { kind: "sqliteAuthoritative" };
    const { rerender } = render(<DatabaseConversionPromptDialog />);

    mockState = { kind: "nativeAuthoritative" };
    mockJustCompleted = true;
    rerender(<DatabaseConversionPromptDialog />);

    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    expect(
      screen.getByText(
        "pages.settings.insights.databaseConversion.notice.title",
      ),
    ).toBeInTheDocument();

    await act(async () => {
      fireEvent.click(
        screen.getByText(
          "pages.settings.insights.databaseConversion.notice.keep",
        ),
      );
    });

    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it.each([
    ["with the completion notice", true],
    ["without the completion notice", false],
  ])(
    "says the update is done instead of upcoming once converted, %s",
    (_name, justCompleted) => {
      mockState = { kind: "sqliteAuthoritative" };
      const { rerender } = render(<DatabaseConversionPromptDialog />);

      mockState = { kind: "nativeAuthoritative" };
      mockJustCompleted = justCompleted;
      rerender(<DatabaseConversionPromptDialog />);

      expect(screen.getByRole("alertdialog")).toHaveAccessibleName(
        "databaseConversionPrompt.completedTitle",
      );
      expect(screen.getByRole("alertdialog")).toHaveAccessibleDescription(
        "databaseConversionPrompt.completedDescription",
      );
    },
  );

  it("closes when 'set to 1 year' is confirmed saved", async () => {
    mockState = { kind: "sqliteAuthoritative" };
    mockSetHardwareArchiveRetentionDays.mockResolvedValue(true);
    const { rerender } = render(<DatabaseConversionPromptDialog />);

    mockState = { kind: "nativeAuthoritative" };
    mockJustCompleted = true;
    rerender(<DatabaseConversionPromptDialog />);

    await act(async () => {
      fireEvent.click(
        screen.getByText(
          "pages.settings.insights.databaseConversion.notice.setToOneYear",
        ),
      );
    });

    expect(mockSetHardwareArchiveRetentionDays).toHaveBeenCalledWith(
      365,
      "hardwareArchive.conversionNotice",
    );
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("stays open when 'set to 1 year' fails to save, so the choice is not lost", async () => {
    mockState = { kind: "sqliteAuthoritative" };
    mockSetHardwareArchiveRetentionDays.mockResolvedValue(false);
    const { rerender } = render(<DatabaseConversionPromptDialog />);

    mockState = { kind: "nativeAuthoritative" };
    mockJustCompleted = true;
    rerender(<DatabaseConversionPromptDialog />);

    await act(async () => {
      fireEvent.click(
        screen.getByText(
          "pages.settings.insights.databaseConversion.notice.setToOneYear",
        ),
      );
    });

    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    expect(
      screen.getByText(
        "pages.settings.insights.databaseConversion.notice.title",
      ),
    ).toBeInTheDocument();
  });

  describe("nativeAuthoritative without a visible notice offers a Done fallback", () => {
    // CodeRabbit review finding on e0485f46: the notice is the only other
    // exit from `nativeAuthoritative`, but it does not always render -
    // without a fallback, each of these leaves the dialog with no button
    // at all.

    it("when justCompleted never observed the converting -> native transition (a fast completion this mount's own polling missed)", () => {
      mockState = { kind: "sqliteAuthoritative" };
      const { rerender } = render(<DatabaseConversionPromptDialog />);

      // justCompleted stays false: this mount's hook never saw an
      // intermediate "converting" poll before landing on
      // nativeAuthoritative.
      mockState = { kind: "nativeAuthoritative" };
      rerender(<DatabaseConversionPromptDialog />);

      expect(
        screen.queryByText(
          "pages.settings.insights.databaseConversion.notice.title",
        ),
      ).not.toBeInTheDocument();
      const done = screen.getByText("databaseConversionPrompt.done");
      expect(screen.getByRole("alertdialog")).toBeInTheDocument();

      fireEvent.click(done);
      expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    });

    it("when the notice-shown flag is already true from an earlier session", () => {
      mockState = { kind: "sqliteAuthoritative" };
      mockNoticeShown = true;
      const { rerender } = render(<DatabaseConversionPromptDialog />);

      mockState = { kind: "nativeAuthoritative" };
      mockJustCompleted = true;
      rerender(<DatabaseConversionPromptDialog />);

      expect(
        screen.queryByText(
          "pages.settings.insights.databaseConversion.notice.title",
        ),
      ).not.toBeInTheDocument();
      expect(
        screen.getByText("databaseConversionPrompt.done"),
      ).toBeInTheDocument();
    });

    it("when the notice-shown flag is still loading", () => {
      mockState = { kind: "sqliteAuthoritative" };
      mockNoticeShownPending = true;
      const { rerender } = render(<DatabaseConversionPromptDialog />);

      mockState = { kind: "nativeAuthoritative" };
      mockJustCompleted = true;
      rerender(<DatabaseConversionPromptDialog />);

      expect(
        screen.queryByText(
          "pages.settings.insights.databaseConversion.notice.title",
        ),
      ).not.toBeInTheDocument();
      expect(
        screen.getByText("databaseConversionPrompt.done"),
      ).toBeInTheDocument();
    });

    it("does not show Done once the notice itself is visible", () => {
      mockState = { kind: "sqliteAuthoritative" };
      const { rerender } = render(<DatabaseConversionPromptDialog />);

      mockState = { kind: "nativeAuthoritative" };
      mockJustCompleted = true;
      rerender(<DatabaseConversionPromptDialog />);

      expect(
        screen.getByText(
          "pages.settings.insights.databaseConversion.notice.title",
        ),
      ).toBeInTheDocument();
      expect(
        screen.queryByText("databaseConversionPrompt.done"),
      ).not.toBeInTheDocument();
    });
  });
});
