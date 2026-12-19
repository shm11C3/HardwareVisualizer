import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { ReactElement } from "react";
import { ComposedChart, Line, XAxis } from "recharts";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { HardwareChangeMarker } from "@/features/hardware/insights/cooling/model/hardwareChanges";
import {
  HardwareChangeLabels,
  hardwareChangeMarkerLines,
  type MarkerCopy,
} from "./HardwareChangeMarkers";

const marker = (
  date: string,
  parts: HardwareChangeMarker["change"]["parts"],
  note: string | null = null,
): HardwareChangeMarker => ({
  change: { date, parts, note },
  rowKey: date,
});

const copy: MarkerCopy = {
  partName: (part) => part,
  partCount: (count) => `${count} parts`,
  describe: (change, _date, parts) =>
    `${change.date}: ${parts}${change.note == null ? "" : ` (${change.note})`}`,
};

/** Thirty daily rows, 2026-01-01 to 2026-01-30. */
const rows = Array.from({ length: 30 }, (_, index) => ({
  key: `2026-01-${String(index + 1).padStart(2, "0")}`,
  value: 1,
}));

const renderLabels = (
  markers: HardwareChangeMarker[],
  onSelect = vi.fn(),
  onTierCountChange = vi.fn(),
) => {
  render(
    <ComposedChart
      width={600}
      height={200}
      data={rows}
      margin={{ top: 60, right: 8, bottom: 0, left: 0 }}
    >
      <XAxis dataKey="key" scale="point" hide />
      <Line dataKey="value" />
      <HardwareChangeLabels
        markers={markers}
        copy={copy}
        onSelect={onSelect}
        onTierCountChange={onTierCountChange}
      />
    </ComposedChart>,
  );
  return { onSelect, onTierCountChange };
};

/** A label's pill: its left edge, right edge and top, in chart pixels. */
const pill = (button: HTMLElement) => {
  const rect = button.querySelector("rect");
  if (rect == null) throw new Error("no pill");
  const left = Number(rect.getAttribute("x"));
  return {
    left,
    right: left + Number(rect.getAttribute("width")),
    top: Number(rect.getAttribute("y")),
  };
};

afterEach(cleanup);

describe("hardwareChangeMarkerLines", () => {
  it("draws one unlabelled line per change on its row", () => {
    const [line] = hardwareChangeMarkerLines([
      marker("2026-01-03", ["cooler"]),
    ]) as ReactElement<{ x: string; label?: unknown }>[];
    expect(line.props.x).toBe("2026-01-03");
    expect(line.props.label).toBeUndefined();
  });
});

describe("HardwareChangeLabels", () => {
  it("labels a change with a button that opens the record", () => {
    const change = marker(
      "2026-01-03",
      ["cooler", "thermalPaste", "fan"],
      "New AIO",
    );
    const { onSelect } = renderLabels([change]);

    const button = screen.getByRole("button");
    // Three parts are too many to name on the timeline; the accessible name
    // still lists all of them and the note.
    expect(button).toHaveTextContent("3 parts");
    expect(button).toHaveAccessibleName(
      /cooler, thermalPaste, fan \(New AIO\)/,
    );

    fireEvent.click(button);
    fireEvent.keyDown(button, { key: "Enter" });
    expect(onSelect).toHaveBeenCalledTimes(2);
    expect(onSelect).toHaveBeenCalledWith(change.change);
  });

  it("keeps the labels of changes on adjacent days apart (#2969)", () => {
    const { onTierCountChange } = renderLabels([
      marker("2026-01-10", ["cooler"]),
      marker("2026-01-11", ["thermalPaste"]),
      marker("2026-01-12", ["fan"]),
    ]);

    const pills = screen.getAllByRole("button").map(pill);
    for (const [index, a] of pills.entries()) {
      for (const b of pills.slice(index + 1)) {
        const overlaps =
          a.top === b.top && a.left < b.right && b.left < a.right;
        expect(overlaps).toBe(false);
      }
    }
    // Every record is still a button, in date order.
    expect(
      screen
        .getAllByRole("button")
        .map((button) => button.getAttribute("data-date")),
    ).toEqual(["2026-01-10", "2026-01-11", "2026-01-12"]);
    // The lane is told to keep room for the tiers the labels took.
    const tiers = new Set(pills.map((p) => p.top)).size;
    expect(tiers).toBeGreaterThan(1);
    expect(onTierCountChange).toHaveBeenLastCalledWith(tiers);
  });

  it("keeps isolated labels on the first tier", () => {
    const { onTierCountChange } = renderLabels([
      marker("2026-01-03", ["cooler"]),
      marker("2026-01-25", ["fan"]),
    ]);

    const tops = screen
      .getAllByRole("button")
      .map((button) => pill(button).top);
    expect(new Set(tops).size).toBe(1);
    expect(onTierCountChange).toHaveBeenLastCalledWith(1);
  });
});
