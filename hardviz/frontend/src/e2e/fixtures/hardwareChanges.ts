import type {
  HardwareChange,
  HardwareChanges,
  HardwareChangeWriteOutcome,
} from "@/rspc/bindings";

/** Same window Core keeps for Hardware Changes: the cooling daily summary's
 * retention, ending today. */
const RECORDABLE_DAYS = 400;
const DAY_MS = 24 * 60 * 60 * 1000;

/** `YYYY-MM-DD` of the local calendar day `offsetDays` before now. The E2E
 * browser runs in UTC with a pinned clock, so this is deterministic. */
const localDate = (offsetDays: number): string => {
  const day = new Date(Date.now() - offsetDays * DAY_MS);
  const month = String(day.getMonth() + 1).padStart(2, "0");
  const date = String(day.getDate()).padStart(2, "0");
  return `${day.getFullYear()}-${month}-${date}`;
};

/**
 * Records for `?hardwareChanges=recorded`: one today (inside the default
 * 24h view), one in the 30-day view and one only the 90-day view reaches.
 */
const recordedFixture = (): HardwareChange[] => [
  {
    date: localDate(40),
    parts: ["case"],
    note: null,
  },
  {
    date: localDate(12),
    parts: ["fan"],
    note: "Added two intake fans",
  },
  {
    date: localDate(0),
    parts: ["cooler", "thermalPaste"],
    note: "Swapped to a 360 mm AIO",
  },
];

/** Mutable Hardware Change records, answered by the Core rules: a record on
 * a date that already has one adds its parts and takes the new note, an edit
 * onto another record's date is refused, and dates outside the kept window
 * are refused. */
export type HardwareChangeMockState = {
  changes: HardwareChange[];
};

export const createHardwareChangeMockState = (
  scenario: "recorded" | null,
): HardwareChangeMockState => ({
  changes: scenario === "recorded" ? recordedFixture() : [],
});

const sorted = (changes: HardwareChange[]) =>
  [...changes].sort((left, right) => left.date.localeCompare(right.date));

const outOfRange = (date: string) =>
  date < localDate(RECORDABLE_DAYS) || date > localDate(0);

const normalized = (change: HardwareChange): HardwareChange => {
  const note = change.note?.trim();
  return { ...change, note: note ? note : null };
};

export const hardwareChangesAnswer = (
  state: HardwareChangeMockState,
  needsNativeDatabase: boolean,
): HardwareChanges =>
  needsNativeDatabase
    ? { kind: "needsNativeDatabase" }
    : {
        kind: "available",
        earliestDate: localDate(RECORDABLE_DAYS),
        latestDate: localDate(0),
        changes: sorted(state.changes),
      };

export const recordHardwareChange = (
  state: HardwareChangeMockState,
  change: HardwareChange,
): HardwareChangeWriteOutcome => {
  if (outOfRange(change.date)) return "dateOutOfRange";
  const incoming = normalized(change);
  const existing = state.changes.find((row) => row.date === incoming.date);
  if (existing == null) {
    state.changes.push(incoming);
    return "saved";
  }
  existing.parts = [...new Set([...existing.parts, ...incoming.parts])];
  existing.note = incoming.note;
  return "saved";
};

export const updateHardwareChange = (
  state: HardwareChangeMockState,
  originalDate: string,
  change: HardwareChange,
): HardwareChangeWriteOutcome => {
  if (outOfRange(change.date)) return "dateOutOfRange";
  const index = state.changes.findIndex((row) => row.date === originalDate);
  if (index < 0) return "notFound";
  if (
    change.date !== originalDate &&
    state.changes.some((row) => row.date === change.date)
  ) {
    return "dateTaken";
  }
  state.changes[index] = normalized(change);
  return "saved";
};

export const deleteHardwareChange = (
  state: HardwareChangeMockState,
  date: string,
): HardwareChangeWriteOutcome => {
  const index = state.changes.findIndex((row) => row.date === date);
  if (index < 0) return "notFound";
  state.changes.splice(index, 1);
  return "saved";
};
