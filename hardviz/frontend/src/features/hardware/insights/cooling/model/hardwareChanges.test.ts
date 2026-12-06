import { describe, expect, it } from "vitest";
import type { HardwareChange, HardwareChangePart } from "@/rspc/bindings";
import {
  hardwareChangeDateState,
  hardwareChangeMarkerLabel,
  placeHardwareChangeMarkers,
} from "./hardwareChanges";

const change = (
  date: string,
  parts: HardwareChangePart[],
  note: string | null = null,
): HardwareChange => ({ date, parts, note });

const HOUR = 60 * 60 * 1000;

/** Local midnight of `date`, as the archive rows' bucket ends are local. */
const localMidnight = (date: string) => {
  const [year, month, day] = date.split("-").map(Number);
  return new Date(year, month - 1, day).getTime();
};

describe("hardwareChangeMarkerLabel", () => {
  const name = (part: HardwareChangePart) => part.toUpperCase();
  const count = (n: number) => `${n} parts`;

  it("names one or two parts and counts three or more", () => {
    expect(hardwareChangeMarkerLabel(["cooler"], name, count)).toBe("COOLER");
    expect(hardwareChangeMarkerLabel(["cooler", "fan"], name, count)).toBe(
      "COOLER + FAN",
    );
    expect(
      hardwareChangeMarkerLabel(["cpu", "motherboard", "cooler"], name, count),
    ).toBe("3 parts");
  });
});

describe("placeHardwareChangeMarkers", () => {
  it("puts a change on the daily row keyed by its date, and leaves out changes outside the window", () => {
    const rows = [{ key: "2026-10-23" }, { key: "2026-10-24" }];
    const inside = change("2026-10-24", ["cooler"]);

    expect(
      placeHardwareChangeMarkers(
        [change("2026-01-01", ["fan"]), inside],
        rows,
        { kind: "daily" },
      ),
    ).toEqual([{ change: inside, rowKey: "2026-10-24" }]);
  });

  it("puts a change on the first archive bucket that overlaps its local day", () => {
    const midnight = localMidnight("2026-10-24");
    // Six-hour buckets keyed by their end: the one ending at midnight
    // belongs to the day before, the next one is the change day's first.
    const rows = [-6, 0, 6, 12].map((hours) => ({
      key: String(midnight + hours * HOUR),
    }));
    const cooler = change("2026-10-24", ["cooler"]);

    expect(
      placeHardwareChangeMarkers([cooler], rows, {
        kind: "archive",
        stepMs: 6 * HOUR,
      }),
    ).toEqual([{ change: cooler, rowKey: String(midnight + 6 * HOUR) }]);
  });

  it("marks a change whose day starts inside a bucket that straddles midnight", () => {
    const midnight = localMidnight("2026-10-24");
    // A 12-hour bucket from 18:00 the day before to 06:00 on the day.
    const rows = [{ key: String(midnight + 6 * HOUR) }];
    const cooler = change("2026-10-24", ["cooler"]);

    expect(
      placeHardwareChangeMarkers([cooler], rows, {
        kind: "archive",
        stepMs: 12 * HOUR,
      }),
    ).toEqual([{ change: cooler, rowKey: rows[0].key }]);
  });

  it("leaves out a change whose day no archive bucket covers", () => {
    const midnight = localMidnight("2026-10-24");
    const rows = [{ key: String(midnight + 6 * HOUR) }];

    expect(
      placeHardwareChangeMarkers([change("2026-10-20", ["fan"])], rows, {
        kind: "archive",
        stepMs: HOUR,
      }),
    ).toEqual([]);
  });
});

describe("hardwareChangeDateState", () => {
  const range = { earliestDate: "2025-10-31", latestDate: "2026-12-06" };
  const cooler = change("2026-10-24", ["cooler"]);
  const fan = change("2026-11-20", ["fan"]);
  const changes = [cooler, fan];

  it("refuses a date outside the range Core accepts", () => {
    for (const date of ["", "2025-10-30", "2026-12-07"]) {
      expect(hardwareChangeDateState(date, range, changes, null)).toEqual({
        kind: "outOfRange",
        existing: null,
      });
    }
    expect(hardwareChangeDateState("2025-10-31", range, [], null)).toEqual({
      kind: "free",
    });
    expect(hardwareChangeDateState("2026-12-06", range, [], null)).toEqual({
      kind: "free",
    });
  });

  it("still finds a record that aged out of the range", () => {
    const old = change("2025-10-20", ["case"]);
    expect(
      hardwareChangeDateState("2025-10-20", range, [old, ...changes], null),
    ).toEqual({ kind: "outOfRange", existing: old });
    // Its own date, while it is the record being edited, is no other record.
    expect(
      hardwareChangeDateState("2025-10-20", range, [old], "2025-10-20"),
    ).toEqual({ kind: "outOfRange", existing: null });
  });

  it("turns a new record on a taken date into adding parts to that record", () => {
    expect(hardwareChangeDateState("2026-10-24", range, changes, null)).toEqual(
      { kind: "adds", existing: cooler },
    );
  });

  it("blocks an edit onto another record's date, but not onto its own", () => {
    expect(
      hardwareChangeDateState("2026-10-24", range, changes, "2026-11-20"),
    ).toEqual({ kind: "taken", existing: cooler });
    expect(
      hardwareChangeDateState("2026-11-20", range, changes, "2026-11-20"),
    ).toEqual({ kind: "free" });
    expect(
      hardwareChangeDateState("2026-11-21", range, changes, "2026-11-20"),
    ).toEqual({ kind: "free" });
  });
});
