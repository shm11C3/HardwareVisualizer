import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DataRetentionSettings } from "./DataRetentionSettings";

const mocks = vi.hoisted(() => ({
  settings: {
    hardwareArchive: { retentionDays: 30, scheduledDataDeletion: true },
    storageHealth: { retentionDays: 365 as number | null },
  },
  setHardwareArchiveRetentionDays: vi.fn(),
  setStorageHealthRetentionDays: vi.fn(),
  markRestartRequired: vi.fn(),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock("@/rspc/bindings", () => ({
  commands: { restartApp: vi.fn() },
}));

vi.mock("@/components/SettingWriteFailure", () => ({
  SettingWriteFailure: () => null,
}));

vi.mock("@/hooks/settings/useRestartRequired", () => ({
  useRestartRequired: () => ({
    isRestartRequired: false,
    markRestartRequired: mocks.markRestartRequired,
  }),
}));

vi.mock("@/hooks/settings/useSettingsAtom", () => ({
  useSettingsAtom: () => ({
    settings: mocks.settings,
    setHardwareArchiveRetentionDays: mocks.setHardwareArchiveRetentionDays,
    setScheduledDataDeletion: vi.fn(),
    setStorageHealthRetentionDays: mocks.setStorageHealthRetentionDays,
  }),
}));

describe("DataRetentionSettings", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.settings.hardwareArchive.retentionDays = 30;
    mocks.settings.storageHealth.retentionDays = 365;
    mocks.setHardwareArchiveRetentionDays.mockResolvedValue(true);
    mocks.setStorageHealthRetentionDays.mockResolvedValue(true);
  });

  afterEach(cleanup);

  it("replaces an unsaved storage health draft when the stored retention changes", () => {
    const { rerender } = render(<DataRetentionSettings />);

    const input = screen.getByPlaceholderText(
      "pages.settings.insights.storageHealth.retention.placeHolder",
    );
    fireEvent.change(input, { target: { value: "9999" } });
    expect(input).toHaveValue(9999);

    mocks.settings.storageHealth.retentionDays = 730;
    rerender(<DataRetentionSettings />);

    expect(input).toHaveValue(730);
  });

  describe.each([
    {
      field: "hardware history",
      placeholder: "pages.settings.insights.holdingPeriod.placeHolder",
      save: mocks.setHardwareArchiveRetentionDays,
      stored: 30,
    },
    {
      field: "storage health",
      placeholder:
        "pages.settings.insights.storageHealth.retention.placeHolder",
      save: mocks.setStorageHealthRetentionDays,
      stored: 365,
    },
  ])("$field retention", ({ placeholder, save, stored }) => {
    const setup = () => {
      const user = userEvent.setup();
      const { unmount } = render(<DataRetentionSettings />);
      return { user, unmount, input: screen.getByPlaceholderText(placeholder) };
    };

    it.each([
      { commit: "Enter", keys: "{Enter}" },
      { commit: "leaving the field", keys: "{Tab}" },
    ])("saves once on $commit after typing key by key", async ({ keys }) => {
      const { user, input } = setup();

      await user.clear(input);
      await user.type(input, "3650");
      expect(save).not.toHaveBeenCalled();

      await user.keyboard(keys);
      expect(save.mock.calls).toEqual([[3650]]);
      expect(mocks.markRestartRequired).toHaveBeenCalledTimes(1);
    });

    it.each(["", "0", "-5", "0.5", "36.5", "100000.5", "100001"])(
      "restores the stored value instead of saving '%s'",
      async (value) => {
        const { user, input } = setup();

        fireEvent.change(input, { target: { value } });
        await user.click(input);
        await user.tab();

        expect(input).toHaveValue(stored);
        expect(save).not.toHaveBeenCalled();
        expect(mocks.markRestartRequired).not.toHaveBeenCalled();
      },
    );

    it.each([
      { engine: "Chromium", event: { isComposing: true } },
      { engine: "WebKit", event: { keyCode: 229 } },
    ])(
      "does not save on the Enter that confirms IME text in $engine",
      async ({ event }) => {
        const { user, input } = setup();

        await user.clear(input);
        await user.type(input, "36");
        fireEvent.keyDown(input, { key: "Enter", ...event });

        expect(input).toHaveFocus();
        expect(input).toHaveValue(36);
        expect(save).not.toHaveBeenCalled();
      },
    );

    it("saves nothing when the value did not change", async () => {
      const { user, input } = setup();

      await user.clear(input);
      await user.type(input, `${stored}{Enter}`);

      expect(input).toHaveValue(stored);
      expect(save).not.toHaveBeenCalled();
      expect(mocks.markRestartRequired).not.toHaveBeenCalled();
    });

    it("restores the stored value when the save fails", async () => {
      save.mockResolvedValue(false);
      const { user, input } = setup();

      await user.clear(input);
      await user.type(input, "90{Enter}");

      expect(save).toHaveBeenCalledTimes(1);
      await waitFor(() => expect(input).toHaveValue(stored));
      expect(mocks.markRestartRequired).not.toHaveBeenCalled();
    });

    it("does not save a draft when the page is removed", async () => {
      const { user, input, unmount } = setup();

      await user.clear(input);
      await user.type(input, "36");
      unmount();

      expect(save).not.toHaveBeenCalled();
    });

    it("keeps a draft unsaved when the window loses focus", async () => {
      const { user, input } = setup();

      await user.clear(input);
      await user.type(input, "36");
      // The browser fires blur here but leaves the field as activeElement.
      fireEvent.blur(input);

      expect(input).toHaveFocus();
      expect(input).toHaveValue(36);
      expect(save).not.toHaveBeenCalled();
    });
  });

  it("types 365 key by key and saves the hardware retention once", async () => {
    const user = userEvent.setup();
    render(<DataRetentionSettings />);
    const input = screen.getByPlaceholderText(
      "pages.settings.insights.holdingPeriod.placeHolder",
    );

    await user.clear(input);
    await user.type(input, "365");
    expect(mocks.setHardwareArchiveRetentionDays).not.toHaveBeenCalled();
    await user.keyboard("{Enter}");

    expect(mocks.setHardwareArchiveRetentionDays.mock.calls).toEqual([[365]]);
  });
});
