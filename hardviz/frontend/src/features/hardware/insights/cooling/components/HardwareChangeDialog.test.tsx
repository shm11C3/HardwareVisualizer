import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { createStore, Provider } from "jotai";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { hardwareChangeDialogAtom } from "@/features/hardware/store/hardwareChanges";
import type { HardwareChange, HardwareChanges } from "@/rspc/bindings";
import { HardwareChangeButton } from "./HardwareChangeButton";
import { HardwareChangeDialog } from "./HardwareChangeDialog";

const mocks = vi.hoisted(() => ({
  getHardwareChanges: vi.fn(),
  recordHardwareChange: vi.fn(),
  updateHardwareChange: vi.fn(),
  deleteHardwareChange: vi.fn(),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    i18n: { language: "en" },
  }),
}));

vi.mock("@/rspc/bindings", () => ({
  commands: mocks,
}));

const PREFIX = "pages.insights.cooling.hardwareChange";

const ok = <T,>(data: T) => ({ status: "ok" as const, data });

const fans: HardwareChange = {
  date: "2026-01-03",
  parts: ["fan"],
  note: "Added two intake fans",
};
const cooler: HardwareChange = {
  date: "2026-01-15",
  parts: ["cooler"],
  note: null,
};

const available = (changes: HardwareChange[]): HardwareChanges => ({
  kind: "available",
  earliestDate: "2024-12-11",
  latestDate: "2026-01-15",
  changes,
});

const flush = async () => {
  await act(async () => {
    for (let i = 0; i < 6; i++) {
      await Promise.resolve();
    }
  });
};

const renderDialog = async (store = createStore()) => {
  render(
    <Provider store={store}>
      <HardwareChangeButton />
      <HardwareChangeDialog />
    </Provider>,
  );
  await flush();
  return store;
};

const dialog = () => screen.getByTestId("hardware-change-dialog");
const saveButton = () =>
  within(dialog()).getByRole("button", { name: `${PREFIX}.dialog.save` });
const changeDate = (date: string) =>
  fireEvent.change(screen.getByTestId("hardware-change-date"), {
    target: { value: date },
  });

describe("HardwareChangeDialog", () => {
  beforeEach(() => {
    // Radix Checkbox measures itself; jsdom has no ResizeObserver.
    vi.stubGlobal(
      "ResizeObserver",
      class ResizeObserver {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    mocks.getHardwareChanges.mockResolvedValue(ok(available([fans, cooler])));
    mocks.recordHardwareChange.mockResolvedValue(ok("saved"));
    mocks.updateHardwareChange.mockResolvedValue(ok("saved"));
    mocks.deleteHardwareChange.mockResolvedValue(ok("saved"));
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("records the selected parts and re-reads the records", async () => {
    await renderDialog();
    fireEvent.click(screen.getByTestId("hardware-change-record-button"));

    changeDate("2026-01-10");
    expect(saveButton()).toBeDisabled();
    fireEvent.click(screen.getByTestId("hardware-change-part-cpu"));
    fireEvent.click(saveButton());
    await flush();

    expect(mocks.recordHardwareChange).toHaveBeenCalledWith({
      date: "2026-01-10",
      parts: ["cpu"],
      note: null,
    });
    expect(screen.queryByTestId("hardware-change-dialog")).toBeNull();
    // The first read, the re-read on open, and the re-read after the save.
    expect(mocks.getHardwareChanges).toHaveBeenCalledTimes(3);
  });

  it("defaults to today's date after the day changed with the view open", async () => {
    // The view was read on the 15th; the re-read on open lands on the 16th.
    mocks.getHardwareChanges
      .mockResolvedValueOnce(ok(available([fans, cooler])))
      .mockResolvedValueOnce(
        ok({
          ...available([fans, cooler]),
          earliestDate: "2024-12-12",
          latestDate: "2026-01-16",
        }),
      );
    await renderDialog();
    fireEvent.click(screen.getByTestId("hardware-change-record-button"));
    await flush();

    expect(screen.getByTestId("hardware-change-date")).toHaveValue(
      "2026-01-16",
    );
    expect(screen.queryByTestId("hardware-change-date-error")).toBeNull();
  });

  it("adds to the record already on the chosen date", async () => {
    await renderDialog();
    fireEvent.click(screen.getByTestId("hardware-change-record-button"));

    changeDate("2026-01-03");
    expect(screen.getByTestId("hardware-change-date-info")).toHaveTextContent(
      `${PREFIX}.dialog.addsToExisting`,
    );
    const fan = screen.getByTestId("hardware-change-part-fan");
    expect(fan).toBeChecked();
    expect(fan).toBeDisabled();
    expect(screen.getByTestId("hardware-change-note")).toHaveValue(
      "Added two intake fans",
    );

    fireEvent.click(screen.getByTestId("hardware-change-part-case"));
    fireEvent.click(saveButton());
    await flush();

    expect(mocks.recordHardwareChange).toHaveBeenCalledWith({
      date: "2026-01-03",
      parts: ["fan", "case"],
      note: "Added two intake fans",
    });
  });

  it("opens the record on the chosen date for editing or deleting", async () => {
    await renderDialog();
    fireEvent.click(screen.getByTestId("hardware-change-record-button"));
    await flush();

    changeDate("2026-01-03");
    fireEvent.click(screen.getByTestId("hardware-change-edit-existing"));
    await flush();

    expect(
      within(dialog()).getByText(`${PREFIX}.dialog.editTitle`),
    ).toBeInTheDocument();
    expect(screen.getByTestId("hardware-change-date")).toHaveValue(
      "2026-01-03",
    );
    expect(screen.getByTestId("hardware-change-part-fan")).toBeEnabled();
    fireEvent.click(
      within(dialog()).getByRole("button", { name: `${PREFIX}.dialog.delete` }),
    );
    expect(
      screen.getByTestId("hardware-change-delete-confirm"),
    ).toBeInTheDocument();
  });

  it("refuses an edit onto another record's date before saving", async () => {
    const store = createStore();
    store.set(hardwareChangeDialogAtom, { mode: "edit", change: fans });
    await renderDialog(store);

    expect(screen.getByTestId("hardware-change-date")).toHaveValue(
      "2026-01-03",
    );
    changeDate("2026-01-15");

    expect(screen.getByTestId("hardware-change-date-error")).toHaveTextContent(
      `${PREFIX}.dialog.dateTaken`,
    );
    expect(screen.getByTestId("hardware-change-date")).toHaveAttribute(
      "aria-invalid",
      "true",
    );
    expect(saveButton()).toBeDisabled();

    changeDate("2026-01-04");
    fireEvent.click(saveButton());
    await flush();
    expect(mocks.updateHardwareChange).toHaveBeenCalledWith("2026-01-03", {
      date: "2026-01-04",
      parts: ["fan"],
      note: "Added two intake fans",
    });
  });

  it("keeps the dialog open on a date Core rejects", async () => {
    mocks.recordHardwareChange.mockResolvedValue(ok("dateOutOfRange"));
    await renderDialog();
    fireEvent.click(screen.getByTestId("hardware-change-record-button"));

    fireEvent.click(screen.getByTestId("hardware-change-part-other"));
    fireEvent.click(saveButton());
    await flush();

    expect(dialog()).toBeInTheDocument();
    expect(screen.getByTestId("hardware-change-date-error")).toHaveTextContent(
      `${PREFIX}.dialog.dateOutOfRange`,
    );
    expect(saveButton()).toBeDisabled();
  });

  it("shows a failed save as an action failure and keeps the input", async () => {
    mocks.recordHardwareChange.mockResolvedValue({
      status: "error",
      error: "database is locked",
    });
    vi.spyOn(console, "error").mockImplementation(() => {});
    await renderDialog();
    fireEvent.click(screen.getByTestId("hardware-change-record-button"));

    fireEvent.click(screen.getByTestId("hardware-change-part-fan"));
    fireEvent.click(saveButton());
    await flush();

    expect(screen.getByText(`${PREFIX}.dialog.saveFailed`)).toBeInTheDocument();
    expect(screen.getByTestId("hardware-change-part-fan")).toBeChecked();
  });

  it("deletes only after the confirmation", async () => {
    const store = createStore();
    store.set(hardwareChangeDialogAtom, { mode: "edit", change: fans });
    await renderDialog(store);

    fireEvent.click(
      within(dialog()).getByRole("button", { name: `${PREFIX}.dialog.delete` }),
    );
    expect(mocks.deleteHardwareChange).not.toHaveBeenCalled();
    fireEvent.click(
      within(screen.getByTestId("hardware-change-delete-confirm")).getByRole(
        "button",
        { name: `${PREFIX}.dialog.deleteConfirmButton` },
      ),
    );
    await flush();

    expect(mocks.deleteHardwareChange).toHaveBeenCalledWith("2026-01-03");
    expect(screen.queryByTestId("hardware-change-dialog")).toBeNull();
  });

  it("offers no record button without the native database", async () => {
    mocks.getHardwareChanges.mockResolvedValue(
      ok({ kind: "needsNativeDatabase" }),
    );
    await renderDialog();

    expect(screen.queryByTestId("hardware-change-record-button")).toBeNull();
  });
});
