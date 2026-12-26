import { expect, type Page, test } from "@playwright/test";
import {
  BOOTSTRAP_TIMEOUT,
  gotoApp,
  navigateTo,
  saveCapture,
  seedHardwareHistory,
} from "./helpers";

/**
 * Insights derives its archive query ranges from `Date.now()`, so the clock
 * is pinned to a fixed time. The mocked archive commands synthesize records
 * from the requested start/end range, making charts fully deterministic.
 */
const FIXED_TIME = new Date("2026-01-15T12:00:00Z");

test.describe("insights captures", () => {
  test.beforeEach(async ({ page }) => {
    await page.clock.setFixedTime(FIXED_TIME);
  });

  test("insights main chart renders archive fixtures", async ({ page }) => {
    await gotoApp(page);
    await seedHardwareHistory(page);

    await navigateTo(page, "insights");

    await expect(page.getByRole("tab", { name: "CPU / Memory" })).toBeVisible({
      timeout: BOOTSTRAP_TIMEOUT,
    });
    // Wait for the debounced archive query (250ms) + chart render.
    await page.waitForTimeout(1_000);

    await saveCapture(page, "insights-main");
  });

  test("insights tabs scroll to the last tab in a narrow window", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 520, height: 800 });
    await gotoApp(page);
    await navigateTo(page, "insights");

    const tabList = page.getByRole("tablist");
    await expect(tabList).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    // Radix renders the scrollbar only after it has measured the overflow.
    await expect(
      page.locator('[data-slot="insight-tabs-scrollbar"]'),
    ).toBeVisible();
    // The viewport's fade would hide a scrollbar rendered inside it.
    await expect(
      page.locator(
        '[data-radix-scroll-area-viewport] [data-slot="insight-tabs-scrollbar"]',
      ),
    ).toHaveCount(0);
    // Only an edge with more tabs beyond it fades.
    const fades = () =>
      page
        .locator("[data-radix-scroll-area-viewport]")
        .filter({ has: tabList })
        .evaluate((viewport) => {
          const style = getComputedStyle(viewport);
          return [
            style.getPropertyValue("--scroll-fade-left"),
            style.getPropertyValue("--scroll-fade-right"),
          ];
        });
    await expect.poll(fades).toEqual(["0px", "24px"]);
    await saveCapture(page, "insights-tabs-narrow");
    await tabList.hover();
    await page.mouse.wheel(2_000, 0);
    const lastTab = page.getByRole("tab", { name: "Snapshot" });
    await expect(lastTab).toBeInViewport({ ratio: 1 });
    await expect.poll(fades).toEqual(["24px", "0px"]);
    await saveCapture(page, "insights-tabs-narrow-scrolled");

    await lastTab.click();
    await expect(lastTab).toHaveAttribute("data-state", "active");

    // Coming back to Insights scrolls to the stored tab.
    await navigateTo(page, "performance");
    await expect(page.getByTestId("performance-screen")).toBeVisible();
    await navigateTo(page, "insights");
    await expect(lastTab).toHaveAttribute("data-state", "active");
    await expect(lastTab).toBeInViewport({ ratio: 1 });
    await saveCapture(page, "insights-tabs-narrow-restored");
  });

  for (const width of [1280, 520]) {
    test(`Help explains the selected tab at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 800 });
      await gotoApp(page);
      await navigateTo(page, "insights");
      const workloadTab = page.getByRole("tab", { name: "Workload" });
      await expect(workloadTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
      await workloadTab.click();

      const help = page.getByRole("button", { name: "Help" });
      await expect(help).toBeInViewport({ ratio: 1 });
      await saveCapture(page, `insights-help-button-${width}`);
      await help.click();

      const dialog = page.getByRole("dialog", { name: "Help: Workload" });
      await expect(dialog).toBeInViewport({ ratio: 1 });
      await saveCapture(page, `insights-help-workload-${width}`);
      await page.keyboard.press("Escape");
      await expect(dialog).toBeHidden();
    });
  }

  test("insights main tab offers 1 year and names the Retention Period", async ({
    page,
  }) => {
    await gotoApp(page);
    await navigateTo(page, "insights");

    await expect(page.getByRole("tab", { name: "CPU / Memory" })).toBeVisible({
      timeout: BOOTSTRAP_TIMEOUT,
    });
    // The settings fixture keeps 30 days, so the default 1-hour charts need
    // no explanation.
    await expect(page.getByTestId("insight-retention-note")).toHaveCount(0);

    // The first period select is the tab-wide one that sets every chart.
    await page.getByRole("combobox").first().click();
    await page.getByRole("option", { name: "1 year" }).click();

    await expect(page.getByTestId("insight-retention-note")).toHaveText(
      /History older than 30 days is deleted/,
    );
    await expect(page.getByRole("combobox").nth(1)).toHaveText("1 year");
    // Charts remount on a period change and start empty, so wait for the
    // 1-year data itself: axis labels only exist once a series arrived, and
    // with the clock pinned to 2026-01-15 only a year-long window reaches 2025.
    await expect(
      page
        .locator(".recharts-cartesian-axis-tick-value")
        .filter({ hasText: "2025" })
        .first(),
    ).toBeVisible();

    await saveCapture(page, "insights-main-1y");
  });

  test("GPU tab charts core and memory clock history", async ({ page }) => {
    await gotoApp(page);
    await navigateTo(page, "insights");

    const gpuTab = page.getByRole("tab", { name: "HV Fixture GPU 8GB" });
    await expect(gpuTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await gpuTab.click();

    await expect(
      page.getByRole("heading", { name: /^Core Clock/ }),
    ).toHaveCount(3);
    const memoryClocks = page.getByRole("heading", { name: /^Memory Clock/ });
    await expect(memoryClocks).toHaveCount(3);
    await memoryClocks.first().scrollIntoViewIfNeeded();
    // The axis scales past the 7,000 MHz fixture instead of stopping at 100.
    await expect(
      page
        .locator(".recharts-cartesian-axis-tick-value")
        .filter({ hasText: "7800" })
        .first(),
    ).toBeVisible();

    await saveCapture(page, "insights-gpu-clocks");
  });

  test("process insight keeps its periods at 30 days or shorter", async ({
    page,
  }) => {
    await gotoApp(page);
    await navigateTo(page, "insights");

    const processTab = page.getByRole("tab", { name: "Process" });
    await expect(processTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await processTab.click();

    await page.getByRole("combobox").first().click();
    await expect(page.getByRole("option", { name: "30 days" })).toBeVisible();
    await expect(page.getByRole("option", { name: "1 year" })).toHaveCount(0);
    await expect(page.getByRole("option", { name: "90 days" })).toHaveCount(0);
  });

  test("activity tab shows the history, compares apps and opens Snapshot", async ({
    page,
  }) => {
    await gotoApp(page);
    await navigateTo(page, "insights");

    const activityTab = page.getByRole("tab", { name: "Activity" });
    await expect(activityTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await activityTab.click();

    await expect(page.getByTestId("activity-day").first()).toBeVisible();
    await expect(page.getByTestId("activity-timeline")).toHaveCount(1);
    await saveCapture(page, "insights-activity-history");

    await page.getByRole("button", { name: "Compare apps" }).click();
    const rows = page.getByTestId("workload-application-row");
    await expect(rows).toHaveCount(4);
    await expect(rows.nth(3)).toContainText("javaw.exe");
    await expect(rows.nth(3)).toContainText("Generic runtime");

    // The compile is the hottest application by CPU temperature.
    await page.getByRole("button", { name: "Max" }).last().click();
    await expect(rows.first()).toContainText("rustc");
    await expect(rows.first()).toContainText("95.0 °C");
    await rows.first().getByRole("button", { name: /rustc/ }).click();
    await saveCapture(page, "insights-activity-compare");

    await page
      .getByTestId("workload-period-row")
      .getByRole("button", { name: "See graphs for this time" })
      .click();
    await expect(page.getByRole("tab", { name: "Snapshot" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    // The fixture compile ran 26.3 to 26 hours before the pinned clock.
    await expect(
      page.locator('input[type="datetime-local"]').first(),
    ).toHaveValue("2026-01-14T09:41");
  });

  test("activity tab says the native database is needed on SQLite", async ({
    page,
  }) => {
    await gotoApp(page, {
      path: "/?databaseConversion=actionRequired",
    });
    await navigateTo(page, "insights");

    await page.getByRole("tab", { name: "Activity" }).click();
    await expect(
      page.getByTestId("workload-needs-native-database"),
    ).toBeVisible();
    await expect(page.getByTestId("activity-day")).toHaveCount(0);
  });

  test("insights cooling tab renders the new layout with default period", async ({
    page,
  }) => {
    await gotoApp(page);
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    await expect(
      page.getByTestId("cooling-thermal-timeline-lane"),
    ).toBeVisible();
    await expect(page.getByTestId("cooling-temperature-lane")).toBeVisible();
    await expect(page.getByTestId("cooling-load-lane")).toBeVisible();
    await expect(page.getByTestId("cooling-power-lane")).toBeVisible();
    await expect(page.getByTestId("cooling-fan-lane")).toBeVisible();
    // Both lanes render now, so there is no pending sensor left to name and
    // the note disappears entirely rather than claiming one that arrived.
    await expect(page.getByTestId("cooling-sensor-status-note")).toHaveCount(0);
    await expect(page.getByTestId("cooling-load-band-panel")).toBeVisible();
    // Default period (24h) routes to the archive query, so no coverage strip.
    await expect(page.getByTestId("cooling-coverage-strip")).toHaveCount(0);

    // Wait for the debounced archive query (250ms) + chart render.
    await page.waitForTimeout(1_000);

    await expect(
      page
        .getByTestId("cooling-load-band-panel")
        .getByText(/Baseline: \d+ min \/ recent: \d+ min/)
        .first(),
    ).toBeVisible();
    // A band whose baseline side extended past the pinned window (#2333)
    // names its own range beside its counts.
    await expect(
      page
        .getByTestId("cooling-load-band-panel")
        .getByText("Baseline: 800 min (2025-11-01–2025-11-23) / recent: 0 min"),
    ).toBeVisible();

    // No environmental sensor: the co-variate panel (#2068) has no Thermal
    // Delta to read the factors against and stays out of the layout.
    await expect(page.getByTestId("cooling-covariate-panel")).toHaveCount(0);

    await saveCapture(page, "insights-cooling");
  });

  test("insights cooling tab hides the power lane without a power source", async ({
    page,
  }) => {
    await gotoApp(page, { path: "/?coolingPower=none" });
    await seedHardwareHistory(page);
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    // The temperature and load lanes are unaffected: power is a separate
    // capability, so its absence must not degrade what does work.
    await expect(page.getByTestId("cooling-temperature-lane")).toBeVisible();
    await expect(page.getByTestId("cooling-load-lane")).toBeVisible();
    // No lane at all rather than one pinned at 0 W.
    await expect(page.getByTestId("cooling-power-lane")).toHaveCount(0);
    // The fan lane is unaffected, so the note names power alone.
    await expect(page.getByTestId("cooling-fan-lane")).toBeVisible();
    await expect(page.getByTestId("cooling-sensor-status-note")).toHaveText(
      /current hardware does not support power collection\./,
    );

    await page.waitForTimeout(1_000);

    await saveCapture(page, "insights-cooling-no-power");
  });

  test("insights cooling tab distinguishes supported power that is not collected", async ({
    page,
  }) => {
    await gotoApp(page, { path: "/?coolingPower=uncollected" });
    await seedHardwareHistory(page);
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    await expect(page.getByTestId("cooling-power-lane")).toHaveCount(0);
    await expect(page.getByTestId("cooling-sensor-status-note")).toHaveText(
      /Power data has not been collected for this period yet\./,
    );
  });

  test("insights cooling tab hides the fan lane without a readable fan", async ({
    page,
  }) => {
    await gotoApp(page, { path: "/?coolingFan=none" });
    await seedHardwareHistory(page);
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    // Fans are a separate capability: the lanes above keep working.
    await expect(page.getByTestId("cooling-temperature-lane")).toBeVisible();
    await expect(page.getByTestId("cooling-load-lane")).toBeVisible();
    await expect(page.getByTestId("cooling-power-lane")).toBeVisible();
    // No lane at all rather than one pinned at a fabricated 0 rpm, which
    // is a real Inactive Fan Reading.
    await expect(page.getByTestId("cooling-fan-lane")).toHaveCount(0);
    await expect(page.getByTestId("cooling-sensor-status-note")).toHaveText(
      /current hardware does not support fan speed collection\./,
    );

    await page.waitForTimeout(1_000);

    await saveCapture(page, "insights-cooling-no-fan");
  });

  test("insights cooling tab stays unchanged without an environmental sensor", async ({
    page,
  }) => {
    // The pixel-identical requirement of #2046, asserted structurally: the
    // default fixture machine has no ambient sensor, so nothing ambient may
    // mount anywhere in the view. The capture that proves the pixels is
    // "insights-cooling" above, which this guards against silent drift.
    await gotoApp(page);
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    await expect(page.getByTestId("cooling-temperature-lane")).toBeVisible();
    await expect(page.getByTestId("cooling-fan-lane")).toBeVisible();

    await expect(page.getByTestId("cooling-ambient-lane")).toHaveCount(0);
    await expect(
      page.getByTestId("cooling-ambient-adjusted-observation"),
    ).toHaveCount(0);
    await expect(
      page.getByTestId("cooling-load-band-dumbbell-ambient"),
    ).toHaveCount(0);
    await expect(
      page.getByTestId("cooling-data-state-ambient-source"),
    ).toHaveCount(0);
    await expect(
      page.getByTestId("cooling-data-state-ambient-coverage"),
    ).toHaveCount(0);
    // The single unlabeled comparison keeps its original shape too: the
    // window line only appears once a second, differently-windowed chart
    // sits beside it.
    await expect(page.getByTestId("cooling-load-band-dumbbell")).toBeVisible();
    await expect(
      page.getByTestId("cooling-load-band-panel").getByText(/vs\. recent/),
    ).toHaveCount(0);
  });

  test("insights cooling tab renders the ambient lane and adjusted comparison", async ({
    page,
  }) => {
    await gotoApp(page, { path: "/?coolingAmbient=present" });
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    // The fifth lane, below the fan lane, on the same shared axis.
    await expect(page.getByTestId("cooling-ambient-lane")).toBeVisible();
    await expect(page.getByTestId("cooling-power-lane")).toBeVisible();
    await expect(page.getByTestId("cooling-fan-lane")).toBeVisible();

    // The absolute observation still reports its +6.2 degC rise; the
    // ambient-adjusted line beside it reports the +0.3 degC that survives
    // normalization, which is the whole point of the analysis.
    const strip = page.getByTestId("cooling-observation-strip");
    await expect(strip.getByText(/\+6\.2°C/)).toBeVisible();
    const adjusted = page.getByTestId("cooling-ambient-adjusted-observation");
    await expect(adjusted.getByText(/\+0\.3°C/)).toBeVisible();
    // Its own window, not the absolute baseline's 2025-11-01–2025-11-14.
    await expect(adjusted.getByText(/2025-12-01/)).toBeVisible();

    // Both comparisons render, each labeled with the window it used.
    const panel = page.getByTestId("cooling-load-band-panel");
    await expect(page.getByTestId("cooling-load-band-dumbbell")).toBeVisible();
    await expect(
      page.getByTestId("cooling-load-band-dumbbell-ambient"),
    ).toBeVisible();
    await expect(panel.getByText(/2025-11-01.+2025-11-14/)).toBeVisible();
    await expect(panel.getByText(/2025-12-01.+2025-12-14/)).toBeVisible();
    // The mid band's ΔT baseline side ran past that window (#2333), so it
    // names its own range rather than borrowing the header's.
    await expect(
      panel.getByTestId("cooling-load-band-ambient-extended-window"),
    ).toHaveText("Mid: baseline read over 2025-12-01–2025-12-19");
    // The mid band has ambient data but too thin a window, and the high
    // band never paired at all: both stay honestly not comparable, each
    // for its own stated reason, and the thin one says how far short the
    // recent window is (22 of Core's 30 paired minutes).
    const ambientDumbbell = page.getByTestId(
      "cooling-load-band-dumbbell-ambient",
    );
    await expect(
      ambientDumbbell.getByText("Not enough samples to compare"),
    ).toHaveCount(1);
    await expect(
      ambientDumbbell.getByTestId("cooling-load-band-shortfall"),
    ).toHaveText("(recent needs 8 more min)");
    await expect(
      ambientDumbbell.getByText("No minutes paired with ambient"),
    ).toHaveCount(1);

    await expect(
      page.getByTestId("cooling-data-state-ambient-source"),
    ).toContainText("Desk sensor");
    await expect(
      page.getByTestId("cooling-data-state-ambient-coverage"),
    ).toBeVisible();

    // The co-variate panel (#2068) below: the lead reads the ΔT change at
    // the baseline's median power, the fan that moved is tagged as such,
    // the fan neither window archived reads as a dash rather than 0 rpm,
    // and the fitted lines carry their slopes.
    const covariate = page.getByTestId("cooling-covariate-panel");
    await expect(covariate.getByTestId("cooling-covariate-lead")).toContainText(
      "+0.8°C",
    );
    await expect(
      covariate.getByTestId("cooling-covariate-row-fan").first(),
    ).toContainText("moved");
    await expect(
      covariate.getByTestId("cooling-covariate-row-fan").nth(1),
    ).toContainText("not archived");
    await expect(
      covariate.getByTestId("cooling-covariate-row-fan").nth(1),
    ).not.toContainText("0 rpm");
    await expect(
      covariate.getByTestId("cooling-covariate-chart"),
    ).toContainText("1.52 K/W");

    // Wait for the debounced archive query (250ms) + chart render.
    await page.waitForTimeout(1_000);

    await saveCapture(page, "insights-cooling-ambient");
  });

  test("insights cooling tab keeps an ambient-only window out of the empty state", async ({
    page,
  }) => {
    // The ambient archive is written independently of the hardware one, so
    // a window can hold room readings for minutes the machine recorded
    // nothing in. That is partial data, not an empty period (DP-02).
    //
    // Paired with an establishing baseline on purpose: an established one
    // supplies the temperature lane's reference band, and the domain that
    // band produces would keep the lane mounted whatever the archive said.
    // Without it the temperature domain is genuinely null, which is the
    // state that used to reach the empty message.
    await gotoApp(page, {
      path: "/?coolingAmbient=only&coolingBaseline=establishing",
    });
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    const lane = page.getByTestId("cooling-thermal-timeline-lane");
    await expect(
      lane.getByText("No data found for the selected period"),
    ).toHaveCount(0);
    // The temperature lane degrades to its notice, as it already does for a
    // window with CPU load and no temperature.
    await expect(
      page.getByTestId("cooling-temperature-lane-unavailable"),
    ).toBeVisible();
    await expect(page.getByTestId("cooling-temperature-lane")).toHaveCount(0);
    await expect(page.getByTestId("cooling-power-lane")).toHaveCount(0);
    await expect(page.getByTestId("cooling-fan-lane")).toHaveCount(0);
    // The reading that did arrive still renders.
    await expect(page.getByTestId("cooling-ambient-lane")).toBeVisible();
    // The co-variate panel has a sensor with a qualified baseline but not
    // one minute that paired a Thermal Delta with package power: it says
    // so, and claims no fit and no lead.
    const covariate = page.getByTestId("cooling-covariate-panel");
    await expect(
      covariate.getByTestId("cooling-covariate-not-comparable"),
    ).toBeVisible();
    await expect(covariate.getByTestId("cooling-covariate-lead")).toHaveCount(
      0,
    );
    await expect(covariate.getByTestId("cooling-covariate-chart")).toHaveCount(
      0,
    );

    await page.waitForTimeout(1_000);

    await saveCapture(page, "insights-cooling-ambient-only");
  });

  test("insights cooling tab drops the ambient lane on the long-range routes", async ({
    page,
  }) => {
    // The daily rollup carries the per-band thermal delta but no ambient
    // temperature series, so 90d has nothing to draw - and must not
    // inherit the short window's lane.
    await gotoApp(page, { path: "/?coolingAmbient=present" });
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();
    await expect(page.getByTestId("cooling-ambient-lane")).toBeVisible();

    await page.getByTestId("cooling-period-select").click();
    await page.getByRole("option", { name: "90 Days" }).click();

    await expect(page.getByTestId("cooling-coverage-strip")).toBeVisible();
    await expect(page.getByTestId("cooling-ambient-lane")).toHaveCount(0);
    // The comparison is not routed, so its ambient variant stays.
    await expect(
      page.getByTestId("cooling-load-band-dumbbell-ambient"),
    ).toBeVisible();
    // But no source may be named for a window that carries none.
    await expect(
      page.getByTestId("cooling-data-state-ambient-source"),
    ).toHaveCount(0);
  });

  test("insights cooling tab merges avg/max/min into one lane at 30 days", async ({
    page,
  }) => {
    await gotoApp(page);
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    await page.getByTestId("cooling-period-select").click();
    await page.getByRole("option", { name: "30 Days" }).click();

    const lane = page.getByTestId("cooling-thermal-timeline-lane");
    await expect(lane).toBeVisible();
    // The three separate CPU-temperature cards are gone: one lane now holds
    // the band and both lines.
    await expect(page.getByTestId("cooling-temperature-lane")).toHaveCount(1);
    await expect(page.getByTestId("cooling-load-lane")).toHaveCount(1);
    await expect(lane.getByText("Average").first()).toBeVisible();
    await expect(lane.getByText("Min-max").first()).toBeVisible();
    // The separate power charts are gone: package power is now a lane on
    // the same synchronized axis (#2021).
    await expect(page.getByTestId("cooling-power-lane")).toHaveCount(1);
    await expect(lane.getByText("CPU package power (W)")).toBeVisible();
    // And the fan lane joins the same axis below it (#2022).
    await expect(page.getByTestId("cooling-fan-lane")).toHaveCount(1);
    await expect(lane.getByText("Fan speed (rpm)")).toBeVisible();

    await page.waitForTimeout(1_000);

    await saveCapture(page, "insights-cooling-timeline-30d");
  });

  test("insights cooling tab shows the establishing baseline empty state", async ({
    page,
  }) => {
    await gotoApp(page, { path: "/?coolingBaseline=establishing" });
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    await expect(
      page.getByTestId("cooling-observation-strip").getByText("4 / 7"),
    ).toBeVisible();

    await page.waitForTimeout(600);

    await saveCapture(page, "insights-cooling-establishing");
  });

  test("insights cooling tab shows a sustained mild rise observation", async ({
    page,
  }) => {
    await gotoApp(page, { path: "/?coolingObservation=sustainedMildRise" });
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    const strip = page.getByTestId("cooling-observation-strip");
    await expect(strip.getByText(/above baseline for 3 days/)).toBeVisible();
    await expect(page.getByTestId("cooling-load-band-dumbbell")).toBeVisible();

    // The confirmation checklist starts collapsed and expands on click,
    // revealing the observation-not-diagnosis footnote.
    const checklistTrigger = strip.getByText("Things worth checking");
    await expect(checklistTrigger).toBeVisible();
    await expect(strip.getByText("Case airflow")).not.toBeVisible();
    await checklistTrigger.click();
    await expect(strip.getByText("Case airflow")).toBeVisible();
    await expect(
      strip.getByText(
        "These are observation-based points to check, not a fault diagnosis.",
      ),
    ).toBeVisible();

    await page.waitForTimeout(600);

    await saveCapture(page, "insights-cooling-observation-mild");
  });

  test("insights cooling tab shows a not-comparable observation", async ({
    page,
  }) => {
    await gotoApp(page, { path: "/?coolingObservation=notComparable" });
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    const strip = page.getByTestId("cooling-observation-strip");
    await expect(
      strip.getByText("Not comparable — recent idle samples are insufficient."),
    ).toBeVisible();
    await expect(page.getByTestId("cooling-load-band-dumbbell")).toBeVisible();

    await page.waitForTimeout(600);

    await saveCapture(page, "insights-cooling-observation-not-comparable");
  });

  test("insights cooling tab renders the coverage strip at 90 days", async ({
    page,
  }) => {
    await gotoApp(page);
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    await page.getByTestId("cooling-period-select").click();
    await page.getByRole("option", { name: "90 Days" }).click();

    await expect(page.getByTestId("cooling-coverage-strip")).toBeVisible();
    await page.waitForTimeout(600);

    await saveCapture(page, "insights-cooling-coverage-90d");
  });

  test("insights cooling tab renders both daily lanes with the same gaps at 90 days", async ({
    page,
  }) => {
    await gotoApp(page);
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    await page.getByTestId("cooling-period-select").click();
    await page.getByRole("option", { name: "90 Days" }).click();

    const lane = page.getByTestId("cooling-thermal-timeline-lane");
    await expect(page.getByTestId("cooling-temperature-lane")).toBeVisible();
    await expect(page.getByTestId("cooling-load-lane")).toBeVisible();
    // The daily lane adds the idle series and the load-band composition the
    // archive buckets cannot produce.
    await expect(lane.getByText("Idle").first()).toBeVisible();
    await expect(lane.getByText("High")).toBeVisible();
    // The fixture skips every 13th day. Without `connectNulls` the average
    // line breaks at each skipped day, so its path has one move-to command
    // per recorded run instead of a single stroke across the gaps.
    const averageLine = lane.locator(".recharts-line-curve").first();
    const path = await averageLine.getAttribute("d");
    expect((path?.match(/M/g) ?? []).length).toBeGreaterThan(1);
    // The daily rollup now carries power too, so the lane is present on
    // the long-range routes as well as the archive-backed ones.
    await expect(page.getByTestId("cooling-power-lane")).toBeVisible();

    await page.waitForTimeout(600);

    await saveCapture(page, "insights-cooling-timeline-90d");
  });

  test("insights cooling tab paints every timeline legend sample", async ({
    page,
  }) => {
    // Each sample's color must resolve where the legend renders, beside the
    // chart rather than inside it. An unresolved background computes to
    // transparent, leaving a bare label the text assertions still pass
    // (#2310).
    const expectSamplesPainted = async () => {
      const swatches = page
        .getByTestId("cooling-timeline-lanes")
        .getByTestId("cooling-legend-swatch");
      await expect(swatches.first()).toBeVisible();
      const paints = await swatches.evaluateAll((elements) =>
        elements.map((element) => {
          const style = getComputedStyle(element);
          return element.getAttribute("data-variant") === "dashed"
            ? style.borderTopColor
            : style.backgroundColor;
        }),
      );
      for (const paint of paints) {
        expect(paint).not.toBe("rgba(0, 0, 0, 0)");
      }
    };

    // Archive-backed: average/range on temperature and power, the fans,
    // and ambient.
    await gotoApp(page, { path: "/?coolingAmbient=present" });
    await navigateTo(page, "insights");
    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();
    await expect(page.getByTestId("cooling-ambient-lane")).toBeVisible();
    await expectSamplesPainted();

    // Daily: adds the idle line and the four load-band bars.
    await page.getByTestId("cooling-period-select").click();
    await page.getByRole("option", { name: "90 Days" }).click();
    const lane = page.getByTestId("cooling-thermal-timeline-lane");
    await expect(lane.getByText("High")).toBeVisible();
    await expectSamplesPainted();
  });

  test("insights cooling tab keeps the load-temperature explorer collapsed until opened", async ({
    page,
  }) => {
    await gotoApp(page);
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    const panel = page.getByTestId("cooling-explorer-panel");
    await expect(panel).toBeVisible();
    // Collapsed by default: the scatter is not rendered, and - the point
    // of collapsing a secondary analysis - no query has been issued.
    await expect(page.getByTestId("cooling-explorer-scatter")).toHaveCount(0);
    expect(
      await page.evaluate(() =>
        window.__E2E__?.getInvokeCount("get_cooling_load_temperature_explorer"),
      ),
    ).toBe(0);

    await page.getByTestId("cooling-explorer-trigger").click();

    await expect(page.getByTestId("cooling-explorer-scatter")).toBeVisible();
    await expect(page.getByTestId("cooling-explorer-minimap")).toBeVisible();
    // Both windows scatter, plus one median trend line each.
    await expect(panel.locator(".recharts-scatter").first()).toBeVisible();
    // Core reported the high band as not comparable; the row says so
    // instead of showing a delta.
    const deltas = page.getByTestId("cooling-explorer-deltas");
    await expect(deltas.getByText(/Not comparable/)).toBeVisible();
    expect(
      await page.evaluate(() =>
        window.__E2E__?.getInvokeCount("get_cooling_load_temperature_explorer"),
      ),
    ).toBe(1);

    await page.waitForTimeout(600);

    await saveCapture(page, "insights-cooling-explorer");
  });

  test("insights cooling tab refetches the explorer when the recent window changes", async ({
    page,
  }) => {
    await gotoApp(page);
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    // Switch to a daily period first, matching the 90d capture above; the
    // Explorer's window selector then sits well inside the viewport.
    await page.getByTestId("cooling-period-select").click();
    await page.getByRole("option", { name: "90 Days" }).click();
    await expect(page.getByTestId("cooling-coverage-strip")).toBeVisible();

    await page.getByTestId("cooling-explorer-trigger").click();
    await expect(page.getByTestId("cooling-explorer-scatter")).toBeVisible();

    const windowSelect = page.getByTestId("cooling-explorer-window-select");
    await expect(windowSelect).toHaveText("Last 28 days");
    await windowSelect.scrollIntoViewIfNeeded();
    await windowSelect.click();
    await page.getByRole("option", { name: "Last 90 days" }).click();

    await expect(windowSelect).toHaveText("Last 90 days");
    await expect(page.getByTestId("cooling-explorer-scatter")).toBeVisible();
    expect(
      await page.evaluate(() =>
        window.__E2E__?.getInvokeCount("get_cooling_load_temperature_explorer"),
      ),
    ).toBe(2);
  });

  test("insights process tab lists fixture process stats", async ({ page }) => {
    await gotoApp(page);
    await navigateTo(page, "insights");

    const processTab = page.getByRole("tab", { name: "Process" });
    await expect(processTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await processTab.click();

    await expect(page.getByText("hv-fixture-app").first()).toBeVisible();
    await page.waitForTimeout(600);

    await saveCapture(page, "insights-process");
  });

  /**
   * Open Process Insight. The Insights tab strip is wider than a compact
   * window, so selecting the tab scrolls the app sideways; scroll back to its
   * start so a capture shows the panel from its left edge.
   */
  const openProcessInsight = async (page: Page, path?: string) => {
    await gotoApp(page, path === undefined ? {} : { path });
    await navigateTo(page, "insights");
    const processTab = page.getByRole("tab", { name: "Process" });
    await expect(processTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await processTab.click();
    await page
      .getByRole("tab", { name: "CPU / Memory" })
      .scrollIntoViewIfNeeded();
  };

  for (const [suffix, viewport] of [
    ["", { width: 1280, height: 800 }],
    ["-compact", { width: 520, height: 800 }],
  ] as const) {
    test(`process insight shows archived GPU usage per process${suffix}`, async ({
      page,
    }) => {
      await page.setViewportSize(viewport);
      await openProcessInsight(page);

      const table = page.getByRole("table");
      await expect(
        table.getByRole("columnheader", { name: "Avg GPU Usage" }),
      ).toBeVisible();
      const gpuCell = (name: string) =>
        table
          .getByRole("row")
          .filter({ hasText: name })
          .getByRole("cell")
          .nth(3);
      await expect(gpuCell("hv-fixture-app")).toHaveText("3.4%");
      await expect(gpuCell("fixture-browser")).toHaveText("112.5%");
      await expect(gpuCell("fixture-editor")).toHaveText("0.0%");
      await expect(gpuCell("fixture-daemon")).toHaveText("—");
      const gpuHeader = table.getByRole("columnheader", {
        name: "Avg GPU Usage",
      });
      const gpuSort = gpuHeader.getByRole("button");
      await gpuSort.focus();
      await page.keyboard.press("Enter");
      await expect(gpuHeader).toHaveAttribute("aria-sort", "ascending");
      await page.keyboard.press("Space");
      await expect(gpuHeader).toHaveAttribute("aria-sort", "descending");
      await saveCapture(page, `insights-process-gpu-sorted${suffix}`);
      await expect(page.getByText("fixture-gpu-helper")).toHaveCount(0);
      await expect(page.getByTestId("process-gpu-coverage-note")).toHaveCount(
        0,
      );
      await page.waitForTimeout(600);
      await saveCapture(page, `insights-process-gpu${suffix}`);

      // GPU usage was first recorded two days before the pinned clock.
      await page.getByRole("combobox").first().click();
      await page.getByRole("option", { name: "7 days" }).click();
      await expect(page.getByTestId("process-gpu-coverage-note")).toContainText(
        "GPU usage has been recorded since",
      );
      await page.waitForTimeout(600);
      await saveCapture(page, `insights-process-gpu-coverage${suffix}`);
    });

    test(`process insight points to the database conversion on the SQLite archive${suffix}`, async ({
      page,
    }) => {
      await page.setViewportSize(viewport);
      await openProcessInsight(page, "/?databaseConversion=actionRequired");

      await expect(page.getByText("hv-fixture-app").first()).toBeVisible();
      await expect(
        page.getByRole("columnheader", { name: "Avg GPU Usage" }),
      ).toHaveCount(0);
      const notice = page.getByTestId("process-gpu-needs-native-database");
      await expect(notice).toContainText(
        "GPU usage history is recorded only in the native database.",
      );
      await page.waitForTimeout(600);
      await saveCapture(page, `insights-process-gpu-needs-native${suffix}`);

      await notice.getByRole("button", { name: "Convert in Settings" }).click();
      // The section takes focus once its own state read settles.
      const section = page
        .getByRole("heading", { name: "Native Database" })
        .locator("..");
      await expect(section).toBeFocused();
      await expect(
        page.getByRole("button", { name: "Try Again" }),
      ).toBeVisible();
    });

    test(`process insight offers no conversion link in a build that cannot convert${suffix}`, async ({
      page,
    }) => {
      await page.setViewportSize(viewport);
      await openProcessInsight(page, "/?databaseConversion=notSupported");

      const notice = page.getByTestId("process-gpu-needs-native-database");
      await expect(notice).toContainText(
        "GPU usage history is recorded only in the native database.",
      );
      await page.waitForTimeout(600);
      await expect(notice.getByRole("button")).toHaveCount(0);
      await saveCapture(page, `insights-process-gpu-unsupported${suffix}`);
    });
  }
});

/**
 * Failure Reporting (#2311): a failed panel read renders where the data would
 * appear, with a retry, and never interrupts with a native dialog. The
 * `?archiveReadFailure=1` override rejects the Insights read commands while
 * the rest of the app keeps working.
 */
const READ_FAILURE_PATH = "/?archiveReadFailure=1";
const COMPACT_VIEWPORT = { width: 520, height: 800 };
const DESKTOP_VIEWPORT = { width: 1280, height: 800 };
const DIALOG_COMMANDS = [
  "plugin:dialog|message",
  "plugin:dialog|ask",
  "plugin:dialog|confirm",
] as const;

const dialogInvokeCount = (page: Page) =>
  page.evaluate(
    (commands) =>
      commands.reduce(
        (total, command) =>
          total + (window.__E2E__?.getInvokeCount(command) ?? 0),
        0,
      ),
    DIALOG_COMMANDS,
  );

test.describe("insights read failure captures", () => {
  test.beforeEach(async ({ page }) => {
    await page.clock.setFixedTime(FIXED_TIME);
  });

  test("insights main charts render a failure state with retry and no dialog", async ({
    page,
  }) => {
    await gotoApp(page, { path: READ_FAILURE_PATH });
    await navigateTo(page, "insights");

    await expect(page.getByRole("tab", { name: "CPU / Memory" })).toBeVisible({
      timeout: BOOTSTRAP_TIMEOUT,
    });
    const failures = page.getByTestId("load-failure");
    await expect(failures.first()).toBeVisible();
    await expect(failures.first()).toContainText("Could not load the data.");
    // The Rust error text is for the console, never for the panel.
    await expect(failures.first()).not.toContainText("e2e-mock");
    await expect(
      failures.first().getByRole("button", { name: "Try again" }),
    ).toBeVisible();
    await page.waitForTimeout(600);
    expect(await dialogInvokeCount(page)).toBe(0);

    await saveCapture(page, "insights-main-read-failure");
    await page.setViewportSize(COMPACT_VIEWPORT);
    await expect(failures.first()).toBeVisible();
    await saveCapture(page, "insights-main-read-failure-compact-window");
    await page.setViewportSize(DESKTOP_VIEWPORT);

    // The GPU names read failed too: no GPU tabs, and the failure sits with
    // the tab list instead of the tabs silently disappearing.
    await expect(page.getByRole("tab", { name: /HV Fixture GPU/ })).toHaveCount(
      0,
    );

    // Retry after the read recovers: the pressed failure is replaced.
    const failedBefore = await failures.count();
    await page.evaluate(() => window.__E2E__?.setArchiveReadFailure(false));
    await failures.first().getByRole("button", { name: "Try again" }).click();
    await expect(failures).toHaveCount(failedBefore - 1);
    await expect(
      page.getByRole("tab", { name: /HV Fixture GPU 8GB/ }),
    ).toBeVisible();
    expect(await dialogInvokeCount(page)).toBe(0);
  });

  test("insights cooling tab renders per-panel failure states with retry and no dialog", async ({
    page,
  }) => {
    await gotoApp(page, { path: READ_FAILURE_PATH });
    await navigateTo(page, "insights");

    const coolingTab = page.getByRole("tab", { name: "Cooling" });
    await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
    await coolingTab.click();

    const timeline = page.getByTestId("cooling-thermal-timeline-lane");
    const bandPanel = page.getByTestId("cooling-load-band-panel");
    const observation = page.getByTestId("cooling-observation-strip");
    await expect(timeline.getByTestId("load-failure")).toBeVisible();
    await expect(timeline).toContainText(
      "Failed to load the thermal timeline.",
    );
    await expect(bandPanel.getByTestId("load-failure").first()).toBeVisible();
    await expect(observation.getByTestId("load-failure")).toBeVisible();
    // A failed read is not a domain state: nothing claims the baseline is
    // still establishing or that the period has no data.
    await expect(page.getByText(/Establishing baseline/)).toHaveCount(0);
    await expect(
      timeline.getByText("No data found for the selected period"),
    ).toHaveCount(0);
    await page.waitForTimeout(600);
    expect(await dialogInvokeCount(page)).toBe(0);

    await saveCapture(page, "insights-cooling-read-failure");
    await page.setViewportSize(COMPACT_VIEWPORT);
    await expect(timeline.getByTestId("load-failure")).toBeVisible();
    await saveCapture(page, "insights-cooling-read-failure-compact-window");
    await page.setViewportSize(DESKTOP_VIEWPORT);

    // Retry after the read recovers: only the retried panels recover.
    await page.evaluate(() => window.__E2E__?.setArchiveReadFailure(false));
    await timeline.getByRole("button", { name: "Try again" }).click();
    await expect(timeline.getByTestId("load-failure")).toHaveCount(0);
    await expect(page.getByTestId("cooling-temperature-lane")).toBeVisible();
    await bandPanel.getByRole("button", { name: "Try again" }).first().click();
    await expect(bandPanel.getByTestId("load-failure")).toHaveCount(0);
    expect(await dialogInvokeCount(page)).toBe(0);
  });
});
