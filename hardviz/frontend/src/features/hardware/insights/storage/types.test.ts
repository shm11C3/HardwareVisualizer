import { describe, expect, it } from "vitest";
import { capacityPeriodDays, isCapacityPeriod } from "./types";

describe("capacityPeriodDays", () => {
  it("reads 24 hours and 7 days, which daily records cannot", () => {
    expect(capacityPeriodDays("24h", 1_095)).toBe(1);
    expect(capacityPeriodDays("7d", 1_095)).toBe(7);
  });

  it("reads the retention setting for all records", () => {
    expect(capacityPeriodDays("all", 1_095)).toBe(1_095);
  });

  it("rejects a stored value that is not a period", () => {
    expect(isCapacityPeriod("24h")).toBe(true);
    expect(isCapacityPeriod("2y")).toBe(false);
  });
});
