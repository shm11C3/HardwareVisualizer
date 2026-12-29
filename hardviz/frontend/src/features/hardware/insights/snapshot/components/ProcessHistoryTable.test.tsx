import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "@/lib/i18n";
import { ProcessHistoryTable } from "@/features/hardware/insights/snapshot/components/ProcessHistoryTable";
import type { ProcessStat } from "@/features/hardware/insights/types/processStats";

vi.mock("@/hooks/settings/useSettingsAtom", () => ({
  useSettingsAtom: () => ({
    settings: {
      selectedBackgroundImg: null,
      backgroundImgOpacity: 50,
      language: "en",
    },
  }),
}));
vi.mock("@/hooks/window/useStickyObserver", () => ({
  useStickyObserver: () => ({ sentinelRef: { current: null }, isStuck: false }),
}));
afterEach(cleanup);

const stat = (
  pid: number,
  avg_cpu_usage: number,
  total_execution_sec: number | null,
): ProcessStat => ({
  pid,
  process_name: `process-${pid}`,
  avg_cpu_usage,
  avg_memory_usage: 1024,
  total_execution_sec,
  latest_timestamp: "2026-10-15T16:14:12.661Z",
});

describe("ProcessHistoryTable running time", () => {
  it("marks an unknown running time and sorts it last in both directions", () => {
    render(
      <ProcessHistoryTable
        processStats={[stat(1, 10, 60), stat(2, 30, null), stat(3, 20, 180)]}
        loading={false}
      />,
    );
    const column = (index: number) =>
      within(screen.getByRole("table"))
        .getAllByRole("row")
        .slice(1)
        .map((row) => within(row).getAllByRole("cell")[index].textContent);
    const sortTime = () =>
      fireEvent.click(
        screen.getByRole("columnheader", { name: "Total Execution Time" }),
      );

    expect(column(0)).toEqual(["2", "3", "1"]);
    sortTime();
    expect(column(4)).toEqual(["1minute 0second", "3minute 0second", "N/A"]);
    sortTime();
    expect(column(4)).toEqual(["3minute 0second", "1minute 0second", "N/A"]);
  });
});
