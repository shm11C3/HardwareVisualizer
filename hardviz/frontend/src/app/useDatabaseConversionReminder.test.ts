import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const store = vi.hoisted(() => ({
  values: new Map<string, unknown>(),
  failWrites: false,
}));
vi.mock("@/lib/tauriStore", () => ({
  getStoreInstance: async () => ({
    has: async (key: string) => store.values.has(key),
    get: async (key: string) => store.values.get(key),
    set: async (key: string, value: unknown) => {
      if (store.failWrites) throw new Error("read-only profile");
      store.values.set(key, value);
    },
    save: async () => {},
  }),
}));

const mockGetVersion = vi.fn();
vi.mock("@tauri-apps/api/app", () => ({
  getVersion: () => mockGetVersion(),
}));

import {
  DATABASE_CONVERSION_REMINDER_STORE_KEY,
  REMINDER_INTERVAL_MS,
  useDatabaseConversionReminder,
} from "./useDatabaseConversionReminder";

const NOW = new Date("2027-01-10T00:00:00Z").getTime();
const answered = (appVersion: string | null, answeredAt: number) =>
  store.values.set(DATABASE_CONVERSION_REMINDER_STORE_KEY, {
    appVersion,
    answeredAt,
  });
const launch = async () => {
  const view = renderHook(() => useDatabaseConversionReminder());
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
  return view.result;
};

describe("useDatabaseConversionReminder", () => {
  beforeEach(() => {
    vi.useFakeTimers({ now: NOW });
    store.values.clear();
    store.failWrites = false;
    mockGetVersion.mockResolvedValue("1.14.0");
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("is due when never answered, even after the older one-time Later", async () => {
    store.values.set("databaseConversionPromptDismissed", true);
    expect((await launch()).current).toMatchObject({
      due: true,
      pending: false,
    });
  });

  it.each([
    ["the same version within a week", "1.14.0", NOW - 1000, false],
    [
      "the same version a week later",
      "1.14.0",
      NOW - REMINDER_INTERVAL_MS,
      true,
    ],
    ["an update since", "1.13.2", NOW - 1000, true],
    ["a clock set back since", "1.14.0", NOW + 1000, true],
  ])("after an answer with %s", async (_name, version, at, due) => {
    answered(version, at);
    expect((await launch()).current.due).toBe(due);
  });

  it("keeps the weekly schedule when the version cannot be read", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    mockGetVersion.mockRejectedValue(new Error("unavailable"));
    answered("1.14.0", NOW - 1000);
    expect((await launch()).current).toMatchObject({
      due: false,
      pending: false,
    });
  });

  it("saves the answer and returns a week later while the app stays open", async () => {
    const result = await launch();
    await act(async () => result.current.answer());
    expect(result.current.due).toBe(false);
    expect(store.values.get(DATABASE_CONVERSION_REMINDER_STORE_KEY)).toEqual({
      appVersion: "1.14.0",
      answeredAt: NOW,
    });

    await act(async () => {
      await vi.advanceTimersByTimeAsync(REMINDER_INTERVAL_MS - 1);
    });
    expect(result.current.due).toBe(false);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(result.current.due).toBe(true);
  });

  it("stays answered for this session when saving fails", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    store.failWrites = true;
    const result = await launch();
    await act(async () => result.current.answer());
    expect(result.current.due).toBe(false);
  });
});
